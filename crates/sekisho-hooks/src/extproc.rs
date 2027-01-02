//! The Envoy external processor, used to end running streams and to tally
//! what they relayed.
//!
//! agentgateway sends the request headers, then each response chunk
//! (`responseBodyMode: fullDuplexStreamed`). The guard checks the credential
//! on the request headers, then echoes every chunk unchanged. Once the key is
//! revoked, suspended, expired or its owner loses access, or the session
//! ends or its user is disabled or may no longer use the environment, it
//! answers the next message with a 403 `ImmediateResponse` and ends the
//! stream; the client keeps its 200 but gets no more data, and the upstream
//! connection closes. A session token that merely expires mid-stream doesn't
//! end it. When Sekisho stops, a stream
//! still running after the shutdown grace is ended the same way, with a
//! 503 (see [`crate::drain`]).
//!
//! On an MCP route it does more (see [`crate::mcp_guard`]): the stream is
//! also watched for the servers it needs, and sessions, refusals and
//! elicitation are handled.
//!
//! It also gives each request a [`Tallies`] ID, answered as dynamic metadata
//! (`extproc.sekisho_request` in agentgateway's CEL), and counts the answer
//! text of every chunk it relays, for the spend estimate when an answer ends
//! without the provider's usage.
//!
//! An MCP request gets an ID the same way, and each `tools/call` is recorded
//! under it when its stream ends (D373). An A2A call already has one, from
//! `extAuthz`: the guard repeats it and records how the call ended (D372).

use std::sync::Arc;
use std::time::Duration;

use axum::http::{HeaderMap, HeaderValue};
use prost_types::value::Kind;
use sekisho_a2a::rules::A2aVersion;
use sekisho_core::TOOL_HEADER;
use sekisho_core::audit::{EnvRef, Target};
use sekisho_core::keys::EnvKeyId;
use sekisho_core::names::EnvName;
use sekisho_core::routes::{RouteKind, mcp_resource};
use sekisho_proto::common::{HeaderValue as ProtoHeaderValue, HeaderValueOption, HttpStatus};
use sekisho_proto::ext_proc::body_mutation::Mutation;
use sekisho_proto::ext_proc::external_processor_server::ExternalProcessor;
use sekisho_proto::ext_proc::processing_request::Request as Message;
use sekisho_proto::ext_proc::processing_response::Response as Answer;
use sekisho_proto::ext_proc::{
    BodyMutation, BodyResponse, CommonResponse, HeaderMutation, HeadersResponse, HttpHeaders,
    ImmediateResponse, ProcessingRequest, ProcessingResponse, StreamedBodyResponse,
    TrailersResponse,
};
use sekisho_store::audit::AuditWriter;
use sekisho_store::{EnvAgent, Store};
use time::OffsetDateTime;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status, Streaming};
use uuid::Uuid;

use crate::a2a_guard::A2aStream;
use crate::authz::{QUARANTINED, Who, record_stream_refusal};
use crate::cache::AuthCache;
use crate::calls::{AgentCallEnd, agent_target};
use crate::context::{RequestContext, request_context};
use crate::credential::{Accept, Authenticated, Delegation, Refusal, authenticate, refusal};
use crate::drain::Drain;
use crate::mcp_guard::{CallLog, Caller, McpGuard, McpStream};
use crate::ratelimit::Charger;
use crate::tally::{self, AnswerText, Tallies};

/// The dynamic-metadata field holding the request's tally ID.
const REQUEST_FIELD: &str = "sekisho_request";
/// How often an MCP stream with nothing to say is checked: a stream waiting
/// for the server's messages hears of its end no other way.
const IDLE_CHECK: Duration = Duration::from_millis(500);

pub struct StreamGuard {
    pub cache: Arc<AuthCache>,
    /// For a user who signed in since the cache's last reload.
    pub store: Store,
    pub clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync>,
    /// The rate-limit service, which charges what the guard tallies.
    pub charger: Charger,
    /// Running streams, for a shutdown.
    pub drain: Drain,
    /// What the MCP routes need.
    pub mcp: McpGuard,
    /// Where refusals are recorded.
    pub audit: AuditWriter,
}

#[tonic::async_trait]
impl ExternalProcessor for StreamGuard {
    type ProcessStream = ReceiverStream<Result<ProcessingResponse, Status>>;

    async fn process(
        &self,
        request: Request<Streaming<ProcessingRequest>>,
    ) -> Result<Response<Self::ProcessStream>, Status> {
        let inbound = request.into_inner();
        let (tx, rx) = mpsc::channel(16);
        let shared = Shared {
            cache: Arc::clone(&self.cache),
            store: self.store.clone(),
            clock: Arc::clone(&self.clock),
            charger: self.charger.clone(),
            mcp: self.mcp.clone(),
            audit: self.audit.clone(),
        };
        self.drain
            .spawn_stream(guard(inbound, tx, shared, self.drain.streams_ending()));
        Ok(Response::new(ReceiverStream::new(rx)))
    }
}

/// What the stream was let in with, once its headers were checked.
enum Credential {
    Key(EnvKeyId),
    Session {
        user: Uuid,
        session: Uuid,
        /// The one the request's path names, as a key's is its own. `None`
        /// where it names none, which no one may use.
        environment: Option<EnvName>,
    },
    /// A person acting as an agent (D342).
    Delegated {
        agent: Uuid,
        person: Uuid,
        session: Uuid,
        environment: EnvName,
    },
}

/// Why a stream is cut for a server or an agent it needs.
pub(crate) struct Cut {
    pub(crate) reason: &'static str,
    /// Quarantine is why that server or agent is gone.
    pub(crate) quarantined: bool,
}

/// Why the stream may not go on, if it may not, and what the record of that
/// says: the caller's refusal, or that quarantine took away the server or
/// agent the stream was asked for. A server or agent that went any other way
/// isn't a refusal. A record is made only of a stream that is cut.
fn cut(
    cache: &AuthCache,
    stop: Option<&'static str>,
    mcp: Option<&McpStream>,
    a2a: Option<&A2aStream>,
) -> Option<(&'static str, Option<&'static str>)> {
    if let Some(reason) = stop {
        return Some((reason, Some(reason)));
    }
    let cut = mcp
        .and_then(|m| m.ended(cache))
        .or_else(|| a2a.and_then(|a| a.ended(cache)))?;
    Some((cut.reason, cut.quarantined.then_some(QUARANTINED)))
}

/// Why the stream may not go on, if it may not.
fn stopped(
    cache: &AuthCache,
    credential: &Credential,
    now: OffsetDateTime,
) -> Option<&'static str> {
    match credential {
        Credential::Key(id) => {
            // Deleted with its environment.
            let Some(key) = cache.key(id) else {
                return Some("unknown_key");
            };
            if let Some(reason) = refusal(&key, now) {
                return Some(reason);
            }
            match (cache.user(&key.owner), cache.environment(&key.environment)) {
                (Some(owner), Some(env)) => cache.key_refusal(&key, &owner, &env, now),
                _ => Some("invalid"),
            }
        }
        // The token's own expiry isn't checked again: a stream outlives it.
        // Whether the person may use the environment is, by the judgment a
        // new request gets.
        Credential::Session {
            user,
            session,
            environment,
        } => {
            let user = cache.user(user).filter(|user| !user.access.disabled);
            let Some(user) = user.filter(|_| !cache.session_ended(session)) else {
                return Some("session_ended");
            };
            let usable = environment
                .as_ref()
                .is_some_and(|env| cache.may_use(&user, env));
            (!usable).then_some("no_access")
        }
        // Each part is asked again as a new request asks it: the session,
        // the person's Run and both parties' use of the environment.
        Credential::Delegated {
            agent,
            person,
            session,
            environment,
        } => {
            let person = cache.user(person);
            if cache.session_ended(session) || person.as_ref().is_none_or(|p| p.access.disabled) {
                return Some("session_ended");
            }
            match (person, cache.user(agent), cache.environment(environment)) {
                (Some(person), Some(agent), Some(env)) => {
                    cache.delegation_refusal(&person, &agent, &env)
                }
                _ => Some("delegation_refused"),
            }
        }
    }
}

/// What a stream showed of its request and sender when it opened, for the
/// record of a refusal.
struct Seen {
    context: RequestContext,
    environment: Option<EnvRef>,
    who: Who,
}

impl Seen {
    /// `request` is the request's ID, where the guard has given it one.
    fn record(
        &self,
        audit: &AuditWriter,
        reason: &'static str,
        request: Option<&str>,
        now: OffsetDateTime,
    ) {
        record_stream_refusal(
            audit,
            reason,
            &self.context,
            self.who.clone(),
            self.environment.clone(),
            request.map(str::to_owned),
            now,
        );
    }
}

/// The request's client, from the headers the audit reads. `ext_proc` is told
/// no peer address, so whatever the request says about one is left out.
fn stream_context(headers: &HttpHeaders, route: &'static str) -> RequestContext {
    let mut map = HeaderMap::new();
    for name in [
        "user-agent",
        TOOL_HEADER,
        "x-claude-code-session-id",
        "session-id",
        "traceparent",
    ] {
        if let Some(value) =
            header(headers, name).and_then(|v| HeaderValue::from_bytes(v.as_bytes()).ok())
        {
            map.insert(name, value);
        }
    }
    request_context(&map, &[], route)
}

/// The environment the request's path names, whether or not there is one by
/// that name. The path is the client's own: the gateway rewrites it after
/// this hook.
fn path_environment(headers: &HttpHeaders) -> Option<EnvName> {
    let path = header(headers, ":path")?;
    let name = path.strip_prefix("/env/")?.split(['/', '?']).next()?;
    EnvName::parse(name).ok()
}

/// The environment the request's path names, if there is one by that name.
fn stream_environment(cache: &AuthCache, headers: &HttpHeaders) -> Option<EnvRef> {
    let env = cache.environment(&path_environment(headers)?)?;
    Some(EnvRef {
        id: env.id,
        name: env.name.to_string(),
    })
}

/// What a stream's task takes from the service.
struct Shared {
    cache: Arc<AuthCache>,
    store: Store,
    clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync>,
    charger: Charger,
    mcp: McpGuard,
    audit: AuditWriter,
}

async fn guard(
    mut inbound: Streaming<ProcessingRequest>,
    tx: mpsc::Sender<Result<ProcessingResponse, Status>>,
    shared: Shared,
    ending: impl Future<Output = Instant>,
) {
    let Shared {
        cache,
        store,
        clock,
        charger,
        mcp: mcp_guard,
        audit,
    } = shared;
    let tallies = &charger.tallies;
    let mut credential: Option<Credential> = None;
    // The key the stream came in with, for an agent call's limits (D337).
    let mut caller_key: Option<EnvKeyId> = None;
    // Set for an MCP route.
    let mut mcp: Option<McpStream> = None;
    // Set for an A2A route.
    let mut a2a: Option<A2aStream> = None;
    // Set once the request headers are read.
    let mut seen: Option<Seen> = None;
    let mut idle = tokio::time::interval(IDLE_CHECK);
    idle.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Finished when this function ends, however it ends.
    let mut tally: Option<OpenTally> = None;
    // The request's ID, whichever route it is on.
    let mut request: Option<String> = None;
    // Set for an A2A call that came with its ID. Recorded when this function
    // ends, however it ends.
    let mut call_end: Option<AgentCallEnd> = None;
    tokio::pin!(ending);
    loop {
        let next = tokio::select! {
            biased;
            // Sekisho is stopping and the grace is over (D189): end the
            // stream as a revocation does, or refuse a new one. Never
            // waits, so a client that stopped reading can't hold it.
            _ = &mut ending => {
                if let Some(stream) = &mut mcp {
                    stream.told(503);
                }
                let _ = tx.try_send(Ok(immediate(503, "unavailable", "shutting_down")));
                return;
            }
            // An MCP stream may be idle for hours: look for its end.
            _ = idle.tick(), if mcp.is_some() || a2a.is_some() => {
                let now = clock();
                let stop = credential
                    .as_ref()
                    .and_then(|c| stopped(&cache, c, now));
                if let Some((reason, recorded)) = cut(&cache, stop, mcp.as_ref(), a2a.as_ref()) {
                    if let (Some(recorded), Some(seen)) = (recorded, &seen) {
                        seen.record(&audit, recorded, request.as_deref(), now);
                    }
                    if let Some(stream) = &mut mcp {
                        stream.told(403);
                    }
                    let _ = tx.try_send(Ok(refuse(reason)));
                    return;
                }
                continue;
            }
            next = inbound.next() => next,
        };
        let Some(Ok(message)) = next else {
            return;
        };
        // What the rendered config has agentgateway tell the hook, for charges.
        let attributes = message.attributes;
        let Some(message) = message.request else {
            continue;
        };
        if let (None, Message::RequestHeaders(headers)) = (&credential, &message) {
            let authorization = authorization(headers);
            let endpoint = mcp_endpoint(&cache, headers);
            let a2a_target = a2a_endpoint(&cache, headers);
            let accept = endpoint
                .as_ref()
                .map_or(Accept::Sekisho, |(_, resource)| Accept::Resource(resource));
            let authorization = authorization.as_deref();
            // A delegated token is for the model and MCP routes alone (D342).
            let delegation = if a2a_target.is_some() {
                Delegation::Refused
            } else {
                Delegation::Accepted
            };
            let now = clock();
            let authenticated =
                authenticate(&cache, &store, authorization, now, accept, delegation).await;
            let shown = Seen {
                context: stream_context(
                    headers,
                    match (&endpoint, &a2a_target) {
                        (Some(_), _) => "mcp",
                        (None, Some(_)) => "a2a",
                        (None, None) => "model",
                    },
                ),
                environment: stream_environment(&cache, headers),
                who: Who::of(&cache, &authenticated, authorization, now, accept),
            };
            // Before the guard may refuse the call: it was let through, so
            // its record is there and gets its end.
            if let Some(target) = &a2a_target {
                request = charger.call_id(&attributes);
                call_end = request.clone().map(|id| {
                    AgentCallEnd::new(
                        (audit.clone(), Arc::clone(&clock)),
                        shown.who.origin(&shown.context),
                        shown.environment.clone(),
                        target.entry(),
                        id,
                    )
                });
            }
            // The log of an MCP request, should it be a tool call.
            let log = endpoint.as_ref().map(|(env, _)| {
                let id = tally::request_id();
                request = Some(id.clone());
                CallLog {
                    audit: audit.clone(),
                    clock: Arc::clone(&clock),
                    origin: shown.who.origin(&shown.context),
                    environment: cache.environment_ref(env),
                    request_id: id,
                    started: std::time::Instant::now(),
                }
            });
            let mcp_stream =
                |env, caller, personal| log.map(|log| McpStream::new(env, caller, personal, log));
            seen = Some(shown);
            let user = match authenticated {
                Authenticated::Key { key, owner } => {
                    caller_key = Some(key.id.clone());
                    if let Some((env, _)) = endpoint {
                        let caller = Caller {
                            user: owner.id,
                            key: Some(key.id.clone()),
                        };
                        mcp = mcp_stream(env, caller, key.personal_connections);
                    }
                    credential = Some(Credential::Key(key.id));
                    owner.id
                }
                Authenticated::Session { user, session } => {
                    if let Some((env, _)) = endpoint {
                        let caller = Caller {
                            user: user.id,
                            key: None,
                        };
                        mcp = mcp_stream(env, caller, true);
                    }
                    credential = Some(Credential::Session {
                        user: user.id,
                        session,
                        environment: path_environment(headers),
                    });
                    user.id
                }
                Authenticated::Delegated {
                    agent,
                    person,
                    session,
                    environment,
                    ..
                } => {
                    if let Some((env, _)) = endpoint {
                        let caller = Caller {
                            user: agent.id,
                            key: None,
                        };
                        mcp = mcp_stream(env, caller, false);
                    }
                    credential = Some(Credential::Delegated {
                        agent: agent.id,
                        person: person.id,
                        session,
                        environment,
                    });
                    agent.id
                }
                Authenticated::Refused(refused) => {
                    let reason = match refused {
                        // As plan 1 answered anything that wasn't a known key.
                        Refusal::Malformed => "unknown_key",
                        other => other.reason(),
                    };
                    if let Some(seen) = &seen {
                        seen.record(&audit, reason, request.as_deref(), now);
                    }
                    let _ = tx.send(Ok(refuse(reason))).await;
                    return;
                }
            };
            match a2a_target {
                Some(A2aEndpoint::Agent(env, agent, version)) => {
                    a2a = Some(A2aStream::new(
                        env,
                        *agent,
                        version,
                        user,
                        caller_key.clone(),
                    ));
                }
                // The agent was removed since the hook let the call in.
                Some(A2aEndpoint::Missing { quarantined, .. }) => {
                    if let Some(seen) = &seen {
                        let reason = if quarantined {
                            QUARANTINED
                        } else {
                            "not_found"
                        };
                        seen.record(&audit, reason, request.as_deref(), now);
                    }
                    let _ = tx
                        .send(Ok(immediate(404, "not_found", "no_such_agent")))
                        .await;
                    return;
                }
                None => {}
            }
        }
        // Checked before every answer, so a revocation lands on the next chunk.
        let now = clock();
        let stop = match &credential {
            None => Some("unknown_key"),
            Some(credential) => stopped(&cache, credential, now),
        };
        if let Some((reason, recorded)) = cut(&cache, stop, mcp.as_ref(), a2a.as_ref()) {
            if let (Some(recorded), Some(seen)) = (recorded, &seen) {
                seen.record(&audit, recorded, request.as_deref(), now);
            }
            if let Some(stream) = &mut mcp {
                stream.told(403);
            }
            let _ = tx.send(Ok(refuse(reason))).await;
            return; // ending the stream tells agentgateway nothing more comes
        }
        // A route's first answer tells agentgateway the request's ID.
        let opens = matches!(message, Message::RequestHeaders(_));
        let metadata = request.as_deref().filter(|_| opens).map(request_metadata);
        if let Some(stream) = &mut a2a {
            // An A2A route has no spend to tally.
            let step = stream
                .handle(&store, clock(), message, call_end.as_mut())
                .await
                .with_metadata(metadata);
            if !step.take(&tx).await {
                return;
            }
            continue;
        }
        if let Some(stream) = &mut mcp {
            // An MCP route has no spend to tally.
            let step = stream
                .handle(&mcp_guard, &cache, message)
                .await
                .with_metadata(metadata);
            if let (Some(reason), Some(seen)) = (stream.take_refused(), &seen) {
                seen.record(&audit, reason, request.as_deref(), clock());
            }
            if !step.take(&tx).await {
                return;
            }
            continue;
        }
        // Only what is relayed counts: a refused chunk never reaches the client.
        let mut metadata = None;
        match (&message, &mut tally) {
            (Message::RequestHeaders(headers), None) => {
                let opened = OpenTally {
                    id: tallies.open(),
                    tallies: tallies.clone(),
                    text: Some(AnswerText::default()),
                };
                if !counts_tokens(headers) {
                    charger.begin(&opened.id, &attributes);
                }
                metadata = Some(request_metadata(&opened.id));
                request = Some(opened.id.clone());
                tally = Some(opened);
            }
            (Message::ResponseHeaders(headers), Some(t)) => {
                if let Some(status) = header(headers, ":status").and_then(|s| s.parse().ok()) {
                    tallies.set_status(&t.id, status);
                }
                charger.answered(&t.id, &attributes);
                if !tallies.wants_text(&t.id) {
                    t.text = None;
                }
            }
            (Message::ResponseBody(body), Some(t)) => t.read(|text| text.push(&body.body)),
            _ => {}
        }
        let mut response = answer(message);
        response.dynamic_metadata = metadata;
        if tx.send(Ok(response)).await.is_err() {
            return;
        }
    }
}

/// What a guard answers to one message, and whether that is the last.
pub struct Step {
    responses: Vec<ProcessingResponse>,
    last: bool,
}

impl Step {
    pub(crate) fn send(response: ProcessingResponse) -> Self {
        Self {
            responses: vec![response],
            last: false,
        }
    }

    /// Send it and end the stream.
    pub(crate) fn last(response: ProcessingResponse) -> Self {
        Self {
            responses: vec![response],
            last: true,
        }
    }

    /// Send `body` before the rest, if there is any of it.
    pub(crate) fn after(mut self, body: Vec<u8>) -> Self {
        if !body.is_empty() {
            self.responses.insert(0, streamed(body, false));
        }
        self
    }

    /// The first response also carries `metadata`, if there is any.
    fn with_metadata(mut self, metadata: Option<prost_types::Struct>) -> Self {
        if let (Some(first), Some(metadata)) = (self.responses.first_mut(), metadata) {
            first.dynamic_metadata = Some(metadata);
        }
        self
    }

    pub(crate) fn responses(&self) -> &[ProcessingResponse] {
        &self.responses
    }

    pub(crate) fn is_last(&self) -> bool {
        self.last
    }

    /// Sends it all. Whether the stream goes on.
    async fn take(self, tx: &mpsc::Sender<Result<ProcessingResponse, Status>>) -> bool {
        for response in self.responses {
            if tx.send(Ok(response)).await.is_err() {
                return false;
            }
        }
        !self.last
    }
}

/// A request's tally, finished when dropped: the stream ended, was refused,
/// or the guard's task was cancelled.
struct OpenTally {
    id: String,
    tallies: Tallies,
    /// `None` once it is known that the answer's text decides nothing.
    text: Option<AnswerText>,
}

impl OpenTally {
    /// Adds the tokens that `count` finds, and the usage it comes by.
    fn read(&mut self, count: impl FnOnce(&mut AnswerText) -> u64) {
        let Some(text) = &mut self.text else {
            return;
        };
        let before = text.usage();
        self.tallies.add(&self.id, count(text));
        if text.usage() != before {
            self.tallies.set_usage(&self.id, text.usage());
        }
    }
}

impl Drop for OpenTally {
    fn drop(&mut self) {
        self.read(AnswerText::end);
        self.tallies.finish(&self.id);
    }
}

/// `{"sekisho_request": id}`, which agentgateway exposes to the spend
/// descriptors as `extproc.sekisho_request`.
fn request_metadata(id: &str) -> prost_types::Struct {
    let value = prost_types::Value {
        kind: Some(Kind::StringValue(id.to_owned())),
    };
    prost_types::Struct {
        fields: [(REQUEST_FIELD.to_owned(), value)].into(),
    }
}

/// Whether a model route's request only counts tokens, which nobody is billed
/// for and agentgateway makes no rate-limit call for.
fn counts_tokens(headers: &HttpHeaders) -> bool {
    let path = header(headers, ":path").unwrap_or_default();
    let path = path.split('?').next().unwrap_or_default();
    path.ends_with("/count_tokens") || path.ends_with(":countTokens")
}

/// The environment and the URL of the MCP endpoint the request is for, if it
/// is for one.
fn mcp_endpoint(cache: &AuthCache, headers: &HttpHeaders) -> Option<(EnvName, String)> {
    let path = header(headers, ":path")?;
    let path = path.split_once('?').map_or(path.as_str(), |(path, _)| path);
    match RouteKind::of(path)? {
        RouteKind::Mcp(env) => {
            let resource = mcp_resource(cache.gateway_url(), &env);
            Some((env, resource))
        }
        RouteKind::Model | RouteKind::A2a { .. } => None,
    }
}

/// What an A2A route's request is for.
enum A2aEndpoint {
    Agent(EnvName, Box<EnvAgent>, A2aVersion),
    /// The agent `name` isn't listed, or has no interface, now.
    Missing {
        name: String,
        quarantined: bool,
    },
}

impl A2aEndpoint {
    /// What the records of a call to it name.
    fn entry(&self) -> Target {
        match self {
            A2aEndpoint::Agent(_, agent, _) => agent_target(agent),
            // It was there when `extAuthz` let the call through.
            A2aEndpoint::Missing { name, .. } => Target {
                kind: "a2a_agent",
                id: None,
                name: Some(name.clone()),
            },
        }
    }
}

/// The agent the request is for, if it is for an A2A route (not a card).
fn a2a_endpoint(cache: &AuthCache, headers: &HttpHeaders) -> Option<A2aEndpoint> {
    let path = header(headers, ":path")?;
    let path = path.split_once('?').map_or(path.as_str(), |(path, _)| path);
    let RouteKind::A2a {
        env,
        agent,
        card: false,
    } = RouteKind::of(path)?
    else {
        return None;
    };
    let found = cache
        .a2a_agent(&env, agent.as_str())
        .and_then(|a| a.callable().map(|i| i.version).map(|v| (a, v)));
    Some(match found {
        Some((agent, version)) => A2aEndpoint::Agent(env, Box::new(agent), version),
        None => A2aEndpoint::Missing {
            name: agent.as_str().to_owned(),
            quarantined: cache.a2a_quarantined(&env, agent.as_str()),
        },
    })
}

/// The `authorization` request header.
fn authorization(headers: &HttpHeaders) -> Option<String> {
    header(headers, "authorization")
}

/// The one header called `name`. Ordinary headers arrive as `raw_value`
/// bytes; `value` is accepted too.
pub(crate) fn header(headers: &HttpHeaders, name: &str) -> Option<String> {
    let mut found = headers
        .headers
        .as_ref()?
        .headers
        .iter()
        .filter(|h| h.key.eq_ignore_ascii_case(name));
    let header = found.next()?;
    if found.next().is_some() {
        return None; // two of them: refuse rather than guess
    }
    if header.raw_value.is_empty() {
        Some(header.value.clone())
    } else {
        String::from_utf8(header.raw_value.clone()).ok()
    }
}

/// Every header called `name`, as sent.
fn sent<'a>(headers: &'a HttpHeaders, name: &'a str) -> impl Iterator<Item = &'a [u8]> {
    headers
        .headers
        .iter()
        .flat_map(|map| &map.headers)
        .filter(move |h| h.key.eq_ignore_ascii_case(name))
        .map(|h| match h.raw_value.as_slice() {
            [] => h.value.as_bytes(),
            raw => raw,
        })
}

/// Whether a response says it is compressed or otherwise encoded, in any of
/// its headers. One that isn't text counts: a client may make something of it.
pub(crate) fn is_encoded(headers: &HttpHeaders) -> bool {
    sent(headers, "content-encoding").any(|value| {
        std::str::from_utf8(value).map_or(true, |value| {
            value
                .split(',')
                .map(str::trim)
                .any(|coding| !coding.is_empty() && !coding.eq_ignore_ascii_case("identity"))
        })
    })
}

/// A response's content type in lower case, empty where it has none. `None`
/// where a client may read another than the guard would: there are two, or it
/// isn't text.
pub(crate) fn content_type(headers: &HttpHeaders) -> Option<String> {
    let mut found = sent(headers, "content-type");
    let value = found.next().unwrap_or_default();
    if found.next().is_some() {
        return None;
    }
    std::str::from_utf8(value).ok().map(str::to_ascii_lowercase)
}

/// Whether a response's status is a redirect's.
pub(crate) fn is_redirect(headers: &HttpHeaders) -> bool {
    header(headers, ":status")
        .and_then(|s| s.parse::<u16>().ok())
        .is_some_and(|status| (300..400).contains(&status))
}

fn echo(body: Vec<u8>, end_of_stream: bool) -> BodyResponse {
    BodyResponse {
        response: Some(CommonResponse {
            body_mutation: Some(BodyMutation {
                mutation: Some(Mutation::StreamedResponse(StreamedBodyResponse {
                    body,
                    end_of_stream,
                })),
            }),
            ..Default::default()
        }),
    }
}

/// A chunk of a response for `fullDuplexStreamed`, which drops one not sent
/// back.
pub(crate) fn streamed(body: Vec<u8>, end_of_stream: bool) -> ProcessingResponse {
    ProcessingResponse {
        response: Some(Answer::ResponseBody(echo(body, end_of_stream))),
        ..Default::default()
    }
}

/// Lets each phase continue; body chunks are echoed as streamed responses,
/// as `fullDuplexStreamed` requires.
pub(crate) fn answer(message: Message) -> ProcessingResponse {
    let response = match message {
        Message::RequestHeaders(_) => Answer::RequestHeaders(HeadersResponse::default()),
        Message::ResponseHeaders(_) => Answer::ResponseHeaders(HeadersResponse::default()),
        Message::RequestBody(body) => Answer::RequestBody(echo(body.body, body.end_of_stream)),
        Message::ResponseBody(body) => Answer::ResponseBody(echo(body.body, body.end_of_stream)),
        Message::RequestTrailers(_) => Answer::RequestTrailers(TrailersResponse::default()),
        Message::ResponseTrailers(_) => Answer::ResponseTrailers(TrailersResponse::default()),
    };
    ProcessingResponse {
        response: Some(response),
        ..Default::default()
    }
}

fn refuse(reason: &'static str) -> ProcessingResponse {
    immediate(403, "forbidden", reason)
}

/// Ends the request or stream with `code` and a JSON error.
pub(crate) fn immediate(code: i32, error: &str, reason: &'static str) -> ProcessingResponse {
    let body = serde_json::json!({ "error": error, "reason": reason }).to_string();
    ProcessingResponse {
        response: Some(Answer::ImmediateResponse(ImmediateResponse {
            status: Some(HttpStatus { code }),
            headers: Some(HeaderMutation {
                set_headers: vec![HeaderValueOption {
                    header: Some(ProtoHeaderValue {
                        key: "content-type".into(),
                        value: "application/json".into(),
                        raw_value: Vec::new(),
                    }),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            body,
            grpc_status: None,
            details: reason.into(),
        })),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use sekisho_proto::ext_proc::HeaderMap as HeaderMapProto;

    use super::*;

    #[test]
    fn a_stream_keeps_a_user_agent_that_is_more_than_ascii() {
        let headers = HttpHeaders {
            headers: Some(HeaderMapProto {
                headers: vec![ProtoHeaderValue {
                    key: "user-agent".to_owned(),
                    raw_value: "tool/1.0 é".into(),
                    ..Default::default()
                }],
            }),
            ..Default::default()
        };
        let context = stream_context(&headers, "mcp");
        assert_eq!(context.user_agent.as_deref(), Some("tool/1.0 "));
    }
}
