//! The Envoy external processor, used to end running streams and to tally
//! what they relayed.
//!
//! agentgateway sends the request headers, then each response chunk
//! (`responseBodyMode: fullDuplexStreamed`). The guard checks the credential
//! on the request headers, then echoes every chunk unchanged. Once the key is
//! revoked, suspended, expired or its owner loses access, or the session
//! ends or its user is disabled, it answers the next message with a 403
//! `ImmediateResponse` and ends the stream; the client keeps its 200 but gets
//! no more data, and the upstream connection closes. A session token that
//! merely expires mid-stream doesn't end it. When Sekisho stops, a stream
//! still running after the shutdown grace is ended the same way, with a
//! 503 (see [`crate::drain`]).
//!
//! On an MCP route it does more (see [`crate::mcp_guard`]): the stream is
//! also watched for the servers it needs, and sessions, refusals and
//! elicitation are handled.
//!
//! It also gives each request a [`Tallies`] ID, answered as dynamic metadata
//! (`extproc.sekisho_request` in agentgateway's CEL), and counts the answer
//! text of every chunk it relays, for the spend estimate when a stream ends
//! before the provider reports its usage.

use std::sync::Arc;
use std::time::Duration;

use prost_types::value::Kind;
use sekisho_core::access::can_use;
use sekisho_core::keys::EnvKeyId;
use sekisho_core::names::EnvName;
use sekisho_core::routes::{RouteKind, mcp_resource};
use sekisho_proto::common::{HeaderValue, HeaderValueOption, HttpStatus};
use sekisho_proto::ext_proc::body_mutation::Mutation;
use sekisho_proto::ext_proc::external_processor_server::ExternalProcessor;
use sekisho_proto::ext_proc::processing_request::Request as Message;
use sekisho_proto::ext_proc::processing_response::Response as Answer;
use sekisho_proto::ext_proc::{
    BodyMutation, BodyResponse, CommonResponse, HeaderMutation, HeadersResponse, HttpBody,
    HttpHeaders, ImmediateResponse, ProcessingRequest, ProcessingResponse, StreamedBodyResponse,
    TrailersResponse,
};
use sekisho_store::Store;
use time::OffsetDateTime;
use tokio::sync::mpsc;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status, Streaming};
use uuid::Uuid;

use crate::cache::AuthCache;
use crate::credential::{Accept, Authenticated, Refusal, authenticate, refusal};
use crate::drain::Drain;
use crate::mcp_guard::{Caller, McpGuard, McpStream, Step};
use crate::tally::{AnswerText, Tallies};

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
    /// Shared with the rate-limit service, which reads each finished tally.
    pub tallies: Tallies,
    /// Running streams, for a shutdown.
    pub drain: Drain,
    /// What the MCP routes need.
    pub mcp: McpGuard,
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
            tallies: self.tallies.clone(),
            mcp: self.mcp.clone(),
        };
        self.drain
            .spawn_stream(guard(inbound, tx, shared, self.drain.streams_ending()));
        Ok(Response::new(ReceiverStream::new(rx)))
    }
}

/// What the stream was let in with, once its headers were checked.
enum Credential {
    Key(EnvKeyId),
    Session { user: Uuid, session: Uuid },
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
            let owner_can_use = match (cache.user(&key.owner), cache.environment(&key.environment))
            {
                (Some(owner), Some(env)) => can_use(&owner.access, &env.access_groups),
                _ => false,
            };
            (!owner_can_use).then_some("invalid")
        }
        // The token's own expiry isn't checked again: a stream outlives it.
        Credential::Session { user, session } => {
            let ended =
                cache.session_ended(session) || cache.user(user).is_none_or(|u| u.access.disabled);
            ended.then_some("session_ended")
        }
    }
}

/// What a stream's task takes from the service.
struct Shared {
    cache: Arc<AuthCache>,
    store: Store,
    clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync>,
    tallies: Tallies,
    mcp: McpGuard,
}

async fn guard(
    mut inbound: Streaming<ProcessingRequest>,
    tx: mpsc::Sender<Result<ProcessingResponse, Status>>,
    shared: Shared,
    ending: impl Future<Output = ()>,
) {
    let Shared {
        cache,
        store,
        clock,
        tallies,
        mcp: mcp_guard,
    } = shared;
    let mut credential: Option<Credential> = None;
    // Set for an MCP route.
    let mut mcp: Option<McpStream> = None;
    let mut idle = tokio::time::interval(IDLE_CHECK);
    idle.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Finished when this function ends, however it ends.
    let mut tally: Option<OpenTally> = None;
    let mut text = AnswerText::default();
    tokio::pin!(ending);
    loop {
        let next = tokio::select! {
            biased;
            // Sekisho is stopping and the grace is over (D189): end the
            // stream as a revocation does, or refuse a new one. Never
            // waits, so a client that stopped reading can't hold it.
            () = &mut ending => {
                let _ = tx.try_send(Ok(immediate(503, "unavailable", "shutting_down")));
                return;
            }
            // An MCP stream may be idle for hours: look for its end.
            _ = idle.tick(), if mcp.is_some() => {
                let reason = credential
                    .as_ref()
                    .and_then(|c| stopped(&cache, c, clock()))
                    .or_else(|| mcp.as_ref().and_then(|m| m.ended(&cache)));
                if let Some(reason) = reason {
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
        let Some(message) = message.request else {
            continue;
        };
        if let (None, Message::RequestHeaders(headers)) = (&credential, &message) {
            let authorization = authorization(headers);
            let endpoint = mcp_endpoint(&cache, headers);
            let accept = endpoint
                .as_ref()
                .map_or(Accept::Sekisho, |(_, resource)| Accept::Resource(resource));
            let authorization = authorization.as_deref();
            match authenticate(&cache, &store, authorization, clock(), accept).await {
                Authenticated::Key { key, owner } => {
                    if let Some((env, _)) = endpoint {
                        let caller = Caller {
                            user: owner.id,
                            key: Some(key.id.clone()),
                        };
                        mcp = Some(McpStream::new(env, caller, key.personal_connections));
                    }
                    credential = Some(Credential::Key(key.id));
                }
                Authenticated::Session { user, session } => {
                    if let Some((env, _)) = endpoint {
                        let caller = Caller {
                            user: user.id,
                            key: None,
                        };
                        mcp = Some(McpStream::new(env, caller, true));
                    }
                    credential = Some(Credential::Session {
                        user: user.id,
                        session,
                    });
                }
                Authenticated::Refused(refused) => {
                    let reason = match refused {
                        // As plan 1 answered anything that wasn't a known key.
                        Refusal::Malformed => "unknown_key",
                        other => other.reason(),
                    };
                    let _ = tx.send(Ok(refuse(reason))).await;
                    return;
                }
            }
        }
        // Checked before every answer, so a revocation lands on the next chunk.
        let refused = match &credential {
            None => Some("unknown_key"),
            Some(credential) => stopped(&cache, credential, clock()),
        }
        .or_else(|| mcp.as_ref().and_then(|stream| stream.ended(&cache)));
        if let Some(reason) = refused {
            let _ = tx.send(Ok(refuse(reason))).await;
            return; // ending the stream tells agentgateway nothing more comes
        }
        if let Some(stream) = &mut mcp {
            // An MCP route has no spend to tally.
            match stream.handle(&mcp_guard, &cache, message).await {
                Step::Send(response) => {
                    if tx.send(Ok(response)).await.is_err() {
                        return;
                    }
                }
                Step::Last(response) => {
                    let _ = tx.send(Ok(response)).await;
                    return;
                }
            }
            continue;
        }
        // Only what is relayed counts: a refused chunk never reaches the client.
        let mut metadata = None;
        match (&message, &tally) {
            (Message::RequestHeaders(_), None) => {
                let opened = OpenTally {
                    id: tallies.open(),
                    tallies: tallies.clone(),
                };
                metadata = Some(request_metadata(&opened.id));
                tally = Some(opened);
            }
            (Message::ResponseHeaders(headers), Some(t)) => {
                if let Some(status) = header(headers, ":status").and_then(|s| s.parse().ok()) {
                    tallies.set_status(&t.id, status);
                }
            }
            (Message::ResponseBody(body), Some(t)) => {
                let before = text.usage();
                tallies.add(&t.id, text.push(&body.body));
                if text.usage() != before {
                    tallies.set_usage(&t.id, text.usage());
                }
            }
            _ => {}
        }
        let mut response = answer(message);
        response.dynamic_metadata = metadata;
        if tx.send(Ok(response)).await.is_err() {
            return;
        }
    }
}

/// A request's tally, finished when dropped: the stream ended, was refused,
/// or the guard's task was cancelled.
struct OpenTally {
    id: String,
    tallies: Tallies,
}

impl Drop for OpenTally {
    fn drop(&mut self) {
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

/// The `authorization` request header.
fn authorization(headers: &HttpHeaders) -> Option<String> {
    header(headers, "authorization")
}

/// The one header called `name`. Ordinary headers arrive as `raw_value`
/// bytes; `value` is accepted too.
fn header(headers: &HttpHeaders, name: &str) -> Option<String> {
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

fn echo(body: HttpBody) -> BodyResponse {
    BodyResponse {
        response: Some(CommonResponse {
            body_mutation: Some(BodyMutation {
                mutation: Some(Mutation::StreamedResponse(StreamedBodyResponse {
                    body: body.body,
                    end_of_stream: body.end_of_stream,
                })),
            }),
            ..Default::default()
        }),
    }
}

/// Lets each phase continue; body chunks are echoed as streamed responses,
/// as `fullDuplexStreamed` requires.
fn answer(message: Message) -> ProcessingResponse {
    let response = match message {
        Message::RequestHeaders(_) => Answer::RequestHeaders(HeadersResponse::default()),
        Message::ResponseHeaders(_) => Answer::ResponseHeaders(HeadersResponse::default()),
        Message::RequestBody(body) => Answer::RequestBody(echo(body)),
        Message::ResponseBody(body) => Answer::ResponseBody(echo(body)),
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
fn immediate(code: i32, error: &str, reason: &'static str) -> ProcessingResponse {
    let body = serde_json::json!({ "error": error, "reason": reason }).to_string();
    ProcessingResponse {
        response: Some(Answer::ImmediateResponse(ImmediateResponse {
            status: Some(HttpStatus { code }),
            headers: Some(HeaderMutation {
                set_headers: vec![HeaderValueOption {
                    header: Some(HeaderValue {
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
