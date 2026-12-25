//! The tools of Sekisho's own MCP server (D316).
//!
//! - `ask_<agent>` sends the person's message to one of the environment's A2A
//!   agents and brings the answer back. A call may take minutes: it reports
//!   progress, ends after [`Settings::total`], and the task goes on.
//! - `agent_result` fetches the answer of a task a call stopped waiting for.
//! - `connect` lists the servers that need the person's sign-in and gives a
//!   link to connect one. Only a session gets it: a key can't sign in.
//!
//! Every message goes through the same checks as a call on the A2A route
//! ([`sekisho_hooks::a2a::admit`], on the exact bytes sent), so a request the
//! route refuses is refused here too and nothing reaches the agent. The IDs
//! the agent uses are never shown: the model gets Sekisho's own
//! `conversation_id`, which belongs to one person, one agent and one
//! environment.
//!
//! The tools are plain functions of [`Tools`]; [`crate::services`] puts them
//! behind rmcp.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http::Method;
use http::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use rmcp::model::{
    CallToolResult, ContentBlock, JsonObject, Resource, ResourceContents, Tool, ToolAnnotations,
};
use sekisho_a2a::client::{
    self, Answer, Client, ClientError, Failure, FileContent, Observer, Outcome, Part, Question,
    Reply, Settings, State, Transport,
};
use sekisho_core::access::can_use;
use sekisho_core::audit::{self, Actor, AuditEvent, Credential, CredentialKind, EnvRef};
use sekisho_core::names::EnvName;
use sekisho_core::subject_token::{Subject, SubjectCredential};
use sekisho_hooks::a2a::{A2aDenied, admit, remember_ids};
use sekisho_hooks::authz::{HooksState, QUARANTINED, actor};
use sekisho_hooks::cache::AuthCache;
use sekisho_hooks::calls::{AgentCallEnd, CallOrigin, agent_target};
use sekisho_hooks::context::{RequestContext, request_context};
use sekisho_hooks::mcp_guard::Caller;
use sekisho_store::{EnvAgent, ServerSignIn, StoreError};
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::sync::{mpsc, watch};
use tracing::warn;
use url::Url;
use uuid::Uuid;

use crate::check::may_connect;
#[path = "tasks.rs"]
mod tasks;
use crate::{McpState, connect_link};
pub use tasks::{Called, TASK_AFTER};

/// The most characters a tool's description has.
pub const DESCRIPTION_LIMIT: usize = 2000;
/// The largest file Sekisho puts in an answer; a larger one is left out.
pub const FILE_LIMIT: usize = 256 * 1024;
/// How often a running call looks again at what its caller may use.
pub const WATCH_EVERY: Duration = Duration::from_secs(1);

/// The same for every conversation that isn't the caller's, never made, or
/// gone: nothing says which.
const UNKNOWN_CONVERSATION: &str =
    "There is no such conversation. Start one by calling an ask tool without a conversation_id.";
const NO_AGENT: &str = "There is no such agent in this environment.";
const UNAVAILABLE: &str = "Sekisho couldn't do this just now. Try again.";
/// The route these calls come by, in the audit.
const ROUTE: &str = "mcp";
const LOST_AGENT: &str = "The agent is no longer available in this environment.";

/// Sekisho's tools for one server.
#[derive(Clone)]
pub struct Tools {
    mcp: McpState,
    hooks: HooksState,
    settings: Settings,
    /// How often a running call checks that its caller may go on.
    pub watch_every: Duration,
    /// How long a call waits before it becomes a task for a client that
    /// declared tasks.
    pub task_after: Duration,
    shutdown: watch::Receiver<bool>,
}

/// One call of a tool: who makes it, where its progress goes, and when the
/// client gives up on it.
pub struct Call {
    pub subject: Subject,
    /// Where notes for the person waiting go; `None` when the client didn't
    /// ask for progress.
    pub progress: Option<mpsc::UnboundedSender<String>>,
    /// Ready when the client cancels the call.
    pub cancelled: Pin<Box<dyn Future<Output = ()> + Send>>,
    /// The client declared `io.modelcontextprotocol/tasks` on this request.
    pub tasks: bool,
    /// The call's own request ID, which the public route's guard made: the
    /// records of the agent requests it leads to name it (D373). `None` when
    /// the gateway didn't say.
    pub parent: Option<String>,
    /// What the request says about its client, for the same records.
    pub client: RequestContext,
}

impl Call {
    pub fn new(subject: Subject) -> Self {
        Self {
            subject,
            progress: None,
            cancelled: Box::pin(std::future::pending()),
            tasks: false,
            parent: None,
            client: unknown_client(),
        }
    }
}

/// A request that says nothing about its client.
pub fn unknown_client() -> RequestContext {
    request_context(&HeaderMap::new(), &[], ROUTE)
}

/// The caller, as the tools need them.
struct Who {
    subject: Subject,
    caller: Caller,
    env_id: Uuid,
    /// A session, which can sign in. A key can't.
    session: bool,
}

impl Who {
    fn env(&self) -> &EnvName {
        &self.subject.env
    }

    /// Who a record says is calling, and with what.
    fn named(&self, cache: &AuthCache) -> (Actor, Credential) {
        let (kind, id, behind) = match &self.subject.credential {
            SubjectCredential::Session(id) => (CredentialKind::Session, id.to_string(), None),
            // The token's `jti` isn't known here; the person's session is.
            SubjectCredential::Delegated { session, person } => {
                (CredentialKind::Session, session.to_string(), Some(*person))
            }
            SubjectCredential::Key { id, .. } => (
                CredentialKind::Key,
                id.to_string(),
                cache.key(id).and_then(|key| key.creator),
            ),
        };
        let actor = cache
            .user(&self.caller.user)
            .map_or_else(Actor::anonymous, |user| actor(cache, &user, behind));
        (actor, Credential { kind, id })
    }

    /// The same, with the client's `context`, for the records of the agent
    /// requests made for them.
    fn origin(&self, cache: &AuthCache, context: &RequestContext) -> CallOrigin {
        let (actor, credential) = self.named(cache);
        CallOrigin::new(actor, Some(credential), context)
    }
}

fn failure(text: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(text.into())])
}

fn fail(text: impl Into<String>) -> Called {
    Called::Result(failure(text))
}

fn schema(value: Value) -> std::sync::Arc<JsonObject> {
    std::sync::Arc::new(value.as_object().cloned().unwrap_or_default())
}

fn cut(text: String, limit: usize) -> String {
    if text.chars().count() <= limit {
        text
    } else {
        text.chars().take(limit).collect()
    }
}

/// What the tool tells the model about the agent: the card's own words.
fn describe(agent: &EnvAgent) -> String {
    let card = agent.card.as_ref().map(|c| &c.json);
    let description = card
        .and_then(|c| c["description"].as_str())
        .unwrap_or_default();
    let mut text = format!("Agent: {description}");
    let skills: Vec<String> = card
        .and_then(|c| c["skills"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|skill| {
            let name = skill["name"].as_str()?;
            Some(match skill["description"].as_str() {
                Some(about) if !about.is_empty() => format!("{name} ({about})"),
                _ => name.to_owned(),
            })
        })
        .collect();
    if !skills.is_empty() {
        text.push_str(" Skills: ");
        text.push_str(&skills.join("; "));
    }
    cut(text, DESCRIPTION_LIMIT)
}

fn denied(why: A2aDenied) -> String {
    match why {
        A2aDenied::NotFound => NO_AGENT.to_owned(),
        A2aDenied::Refused(refusal) => refusal.message().to_owned(),
        A2aDenied::TooLarge => "The message is too large for Sekisho to pass on.".to_owned(),
        A2aDenied::UnknownTask(_) => UNKNOWN_CONVERSATION.to_owned(),
        A2aDenied::Unavailable => UNAVAILABLE.to_owned(),
    }
}

impl Tools {
    pub fn new(
        mcp: McpState,
        hooks: HooksState,
        settings: Settings,
        shutdown: watch::Receiver<bool>,
    ) -> Self {
        Self {
            mcp,
            hooks,
            settings,
            watch_every: WATCH_EVERY,
            task_after: TASK_AFTER,
            shutdown,
        }
    }

    fn now(&self) -> OffsetDateTime {
        (self.hooks.clock)()
    }

    async fn who(&self, subject: &Subject) -> Result<Who, StoreError> {
        let environment = self.mcp.store.get_environment(&subject.env).await?;
        let (key, session) = match &subject.credential {
            SubjectCredential::Session(_) => (None, true),
            // An agent has no accounts to connect, whoever acts as it.
            SubjectCredential::Delegated { .. } => (None, false),
            SubjectCredential::Key { id, .. } => (Some(id.clone()), false),
        };
        Ok(Who {
            subject: subject.clone(),
            caller: Caller {
                user: subject.user,
                key,
            },
            env_id: environment.id,
            session,
        })
    }

    /// The environment's agents the caller can call, by name.
    async fn agents(&self, who: &Who) -> Result<Vec<EnvAgent>, StoreError> {
        let mut agents = self
            .mcp
            .store
            .env_agents(&[who.env_id], true)
            .await?
            .remove(&who.env_id)
            .and_then(Result::ok)
            .unwrap_or_default();
        // Only agents the caller may call (D341): for any other, the answer
        // is the one for an agent that isn't there.
        let cache = &self.hooks.cache;
        agents.retain(|agent| {
            agent.callable().is_some()
                && cache.may_call(&who.caller, agent)
                && cache
                    .a2a_agent(who.env(), &agent.target)
                    .is_some_and(|live| {
                        live.callable().is_some() && cache.may_call(&who.caller, &live)
                    })
        });
        agents.sort_by(|a, b| a.target.cmp(&b.target));
        Ok(agents)
    }

    /// The servers that need the person's sign-in, and whether they have it.
    async fn sign_ins(&self, who: &Who) -> Result<Vec<(String, bool)>, StoreError> {
        let servers = self
            .mcp
            .store
            .env_servers(&[who.env_id])
            .await?
            .remove(&who.env_id)
            .and_then(Result::ok)
            .unwrap_or_default();
        let connections = self.mcp.store.connections(who.caller.user).await?;
        Ok(servers
            .into_iter()
            .filter(|s| {
                matches!(
                    s.sign_in,
                    ServerSignIn::OAuth | ServerSignIn::PersonalHeader { .. }
                )
            })
            .map(|s| {
                let connected = crate::is_connected(&connections, &s);
                (s.target, connected)
            })
            .collect())
    }

    /// The tools this caller is offered.
    pub async fn list(&self, subject: &Subject) -> Result<Vec<Tool>, StoreError> {
        let who = self.who(subject).await?;
        let agents = self.agents(&who).await?;
        let mut tools = Vec::new();
        for agent in &agents {
            tools.push(Tool::new(
                format!("ask_{}", agent.target),
                describe(agent),
                schema(json!({
                    "type": "object",
                    "properties": {
                        "message": {
                            "type": "string",
                            "description": "What to say to the agent."
                        },
                        "conversation_id": {
                            "type": "string",
                            "description": "The conversation_id of an earlier answer, to go on \
                                            with that conversation."
                        }
                    },
                    "required": ["message"]
                })),
            ));
        }
        if !agents.is_empty() {
            tools.push(Tool::new(
                "agent_result",
                "Gets the answer of an agent's task that was still working when an ask tool \
                 stopped waiting. Give the conversation_id that tool returned.",
                schema(json!({
                    "type": "object",
                    "properties": {
                        "conversation_id": {
                            "type": "string",
                            "description": "The conversation_id the ask tool returned."
                        }
                    },
                    "required": ["conversation_id"]
                })),
            ));
        }
        if who.session
            && self
                .sign_ins(&who)
                .await?
                .iter()
                .any(|(_, connected)| !connected)
        {
            tools.push(Tool::new(
                "connect",
                "Lists the servers that need your sign-in and gives a link to connect one. \
                 Open the link in a browser.",
                schema(json!({
                    "type": "object",
                    "properties": {
                        "server": {
                            "type": "string",
                            "description": "The server to connect. Leave out to list them."
                        }
                    }
                })),
            ));
        }
        // What each tool does, for clients that gate calls on it (D338): the
        // results and sign-in links only read; asking an agent can change
        // things out in the world.
        for tool in &mut tools {
            let asks = tool.name.starts_with("ask_");
            tool.annotations = Some(ToolAnnotations::from_raw(
                None,
                Some(!asks),
                None,
                None,
                asks.then_some(true),
            ));
        }
        Ok(tools)
    }

    /// Runs one tool. An error is a result with `is_error`, which the model
    /// reads; nothing here is a protocol error.
    pub async fn call(&self, mut call: Call, name: &str, args: JsonObject) -> CallToolResult {
        // Only a call that may become a task can be answered with one.
        call.tasks = false;
        match self.dispatch(call, name, args).await {
            Called::Result(result) => result,
            Called::Task(_) => failure(UNAVAILABLE),
        }
    }

    async fn dispatch(&self, mut call: Call, name: &str, args: JsonObject) -> Called {
        let who = match self.who(&call.subject).await {
            Ok(who) => who,
            Err(error) => {
                warn!(%error, "a tool call couldn't read the environment");
                return fail(UNAVAILABLE);
            }
        };
        if let Some(target) = name.strip_prefix("ask_") {
            return self.ask(&mut call, &who, target, &args).await;
        }
        Called::Result(match name {
            "agent_result" => return self.result(&mut call, &who, &args).await,
            "connect" => self.connect(&who, &args).await,
            _ => failure(format!("There is no tool called {name}.")),
        })
    }

    async fn ask(&self, call: &mut Call, who: &Who, target: &str, args: &JsonObject) -> Called {
        let Some(message) = args
            .get("message")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty())
        else {
            return fail("Say what to ask in message.");
        };
        let agent = match self.agents(who).await {
            Ok(agents) => agents.into_iter().find(|a| a.target == target),
            Err(error) => {
                warn!(%error, "a tool call couldn't read the agents");
                return fail(UNAVAILABLE);
            }
        };
        let Some(agent) = agent else {
            self.record_quarantine(who, target);
            return fail(NO_AGENT);
        };
        let previous = match args.get("conversation_id") {
            None | Some(Value::Null) => None,
            Some(id) => {
                let Some(id) = id.as_str().and_then(|id| Uuid::parse_str(id).ok()) else {
                    return fail(UNKNOWN_CONVERSATION);
                };
                match self
                    .mcp
                    .store
                    .conversation(id, who.caller.user, agent.entry_id, who.env_id, self.now())
                    .await
                {
                    Ok(Some(conversation)) => Some(conversation),
                    Ok(None) => return fail(UNKNOWN_CONVERSATION),
                    Err(error) => {
                        warn!(%error, "a tool call couldn't read the conversation");
                        return fail(UNAVAILABLE);
                    }
                }
            }
        };
        let streaming = agent
            .card
            .as_ref()
            .is_some_and(|card| card.json["capabilities"]["streaming"].as_bool() == Some(true));
        let message_id = Uuid::new_v4().to_string();
        let question = Question {
            text: message,
            message_id: &message_id,
            context_id: previous.as_ref().and_then(|c| c.context_id.as_deref()),
            // A task goes on only when it asked for the person's answer.
            task_id: previous
                .as_ref()
                .filter(|c| c.awaiting_input)
                .and_then(|c| c.task_id.as_deref()),
            streaming,
        };
        let conversation = previous.as_ref().map(|c| c.id);
        self.run(call, who, &agent, conversation, Job::Ask(question))
            .await
    }

    /// Records a call to `target` that wasn't answered, if quarantine is why
    /// (D359). The answer says nothing of it: it is that for an agent that
    /// isn't there.
    fn record_quarantine(&self, who: &Who, target: &str) {
        let cache = &self.hooks.cache;
        if !cache.a2a_quarantined(who.env(), target) {
            return;
        }
        let (named, credential) = who.named(cache);
        let mut record =
            AuditEvent::new("access.refused", audit::Outcome::Failure, named, self.now())
                .with_reason(QUARANTINED)
                .with_route(ROUTE)
                .with_credential(credential);
        if let Some(environment) = cache.environment(who.env()) {
            record = record.with_environment(EnvRef {
                id: environment.id,
                name: environment.name.to_string(),
            });
        }
        self.hooks.audit.refused(record);
    }

    async fn result(&self, call: &mut Call, who: &Who, args: &JsonObject) -> Called {
        let Some(id) = args
            .get("conversation_id")
            .and_then(Value::as_str)
            .and_then(|id| Uuid::parse_str(id).ok())
        else {
            return fail(UNKNOWN_CONVERSATION);
        };
        let now = self.now();
        let entry = match self
            .mcp
            .store
            .conversation_entry(id, who.caller.user, who.env_id, now)
            .await
        {
            Ok(Some(entry)) => entry,
            Ok(None) => return fail(UNKNOWN_CONVERSATION),
            Err(error) => {
                warn!(%error, "a tool call couldn't read the conversation");
                return fail(UNAVAILABLE);
            }
        };
        let agent = match self.agents(who).await {
            Ok(agents) => agents.into_iter().find(|a| a.entry_id == entry),
            Err(error) => {
                warn!(%error, "a tool call couldn't read the agents");
                return fail(UNAVAILABLE);
            }
        };
        let Some(agent) = agent else {
            return fail(NO_AGENT);
        };
        let conversation = match self
            .mcp
            .store
            .conversation(id, who.caller.user, entry, who.env_id, now)
            .await
        {
            Ok(Some(conversation)) => conversation,
            Ok(None) => return fail(UNKNOWN_CONVERSATION),
            Err(error) => {
                warn!(%error, "a tool call couldn't read the conversation");
                return fail(UNAVAILABLE);
            }
        };
        let Some(task) = conversation.task_id else {
            return fail("This conversation has no task whose answer can be fetched.");
        };
        let job = Job::Fetch {
            task,
            context: conversation.context_id,
        };
        self.run(call, who, &agent, Some(id), job).await
    }

    async fn connect(&self, who: &Who, args: &JsonObject) -> CallToolResult {
        if !who.session {
            return failure(
                "Connecting an account needs a person signed in, which a key can't do. \
                 Connect it from a coding tool you are signed in to.",
            );
        }
        let states = match self.sign_ins(who).await {
            Ok(states) => states,
            Err(error) => {
                warn!(%error, "a tool call couldn't read the servers");
                return failure(UNAVAILABLE);
            }
        };
        let Some(server) = args.get("server").and_then(Value::as_str) else {
            if states.is_empty() {
                return CallToolResult::success(vec![ContentBlock::text(
                    "No server of this environment needs your sign-in.",
                )]);
            }
            let lines: Vec<String> = states
                .iter()
                .map(|(target, connected)| {
                    let state = if *connected {
                        "connected"
                    } else {
                        "needs sign-in"
                    };
                    format!("- {target}: {state}")
                })
                .collect();
            return CallToolResult::success(vec![ContentBlock::text(format!(
                "{}\nTo connect one, call connect with its name as server.",
                lines.join("\n")
            ))]);
        };
        if !states.iter().any(|(target, _)| target == server) {
            return failure(format!("No server called {server} needs your sign-in."));
        }
        match connect_link(&self.mcp, who.caller.user, who.env(), server, None).await {
            Ok((url, expires)) => {
                let minutes = (expires - self.now()).whole_minutes().max(1);
                CallToolResult::success(vec![ContentBlock::text(format!(
                    "Open this link in a browser to connect {server}: {url}\n\
                     It works once and expires in {minutes} minutes."
                ))])
            }
            Err(error) => failure(error.to_string()),
        }
    }

    /// Why a running call must stop, once its caller may no longer make it.
    fn lost(&self, who: &Who, target: &str) -> Option<String> {
        let cache = &self.hooks.cache;
        if cache
            .a2a_agent(who.env(), target)
            .is_none_or(|agent| agent.callable().is_none() || !cache.may_call(&who.caller, &agent))
        {
            return Some(LOST_AGENT.to_owned());
        }
        let access = "You no longer have access to this environment.";
        let environment = cache.environment(who.env());
        let user = cache.user(&who.caller.user);
        let (Some(environment), Some(agent)) = (environment, user) else {
            return Some(access.to_owned());
        };
        if !can_use(&agent.access, &environment.access_groups) {
            return Some(access.to_owned());
        }
        match &who.subject.credential {
            SubjectCredential::Session(id) if cache.session_ended(id) => {
                Some("Your sign-in has ended.".to_owned())
            }
            // The same judgment as a new call's, creator included (D336).
            SubjectCredential::Key { id, .. } => {
                let usable = cache.key(id).is_some_and(|key| {
                    match (cache.user(&key.owner), cache.environment(who.env())) {
                        (Some(owner), Some(env)) => {
                            cache.key_refusal(&key, &owner, &env, self.now()).is_none()
                        }
                        _ => false,
                    }
                });
                (!usable).then(|| "The key can no longer be used.".to_owned())
            }
            SubjectCredential::Session(_) => None,
            // The session still lives and the person still holds Run (D342).
            SubjectCredential::Delegated { session, person } => {
                if cache.session_ended(session) {
                    return Some("Your sign-in has ended.".to_owned());
                }
                let allowed = cache.user(person).is_some_and(|person| {
                    cache
                        .delegation_refusal(&person, &agent, &environment)
                        .is_none()
                });
                (!allowed).then(|| "You may no longer act as this agent here.".to_owned())
            }
        }
    }

    async fn watch(&self, who: &Who, target: &str) -> String {
        loop {
            tokio::time::sleep(self.watch_every).await;
            if let Some(reason) = self.lost(who, target) {
                return reason;
            }
        }
    }

    async fn run(
        &self,
        call: &mut Call,
        who: &Who,
        agent: &EnvAgent,
        conversation: Option<Uuid>,
        job: Job<'_>,
    ) -> Called {
        let Some(interface) = agent.callable().cloned() else {
            return fail(NO_AGENT);
        };
        let transport = Via {
            tools: self,
            who,
            target: &agent.target,
            origin: CallOrigin {
                parent: call.parent.clone(),
                ..who.origin(&self.hooks.cache, &call.client)
            },
        };
        let client = Client {
            version: interface.version,
            transport: &transport,
            settings: self.settings,
        };
        // A fetch already has its task; a question has one when the agent
        // names it.
        let (named, named_rx) = watch::channel(matches!(job, Job::Fetch { .. }));
        let mut saw = Saw {
            tools: self,
            who,
            agent,
            conversation,
            progress: call.progress.clone(),
            task: None,
            named,
        };
        let tasks = call.tasks;
        let ended = {
            let work = async {
                match &job {
                    Job::Ask(question) => client.ask(question, &mut saw).await,
                    Job::Fetch { task, context } => {
                        client.fetch(task, context.as_deref(), &mut saw).await
                    }
                }
            };
            tokio::select! {
                result = work => Ended::Finished(result),
                () = &mut call.cancelled => Ended::Cancelled,
                reason = self.watch(who, &agent.target) => Ended::Lost(reason),
                () = self.becomes_task(tasks, named_rx) => Ended::Task,
                () = stopped(self.shutdown.clone()) => Ended::Shutdown,
            }
        };
        // A call a quarantine ended: the watch saw it, or the next post was
        // refused.
        if matches!(ended, Ended::Lost(_) | Ended::Finished(Err(_))) {
            self.record_quarantine(who, &agent.target);
        }
        match ended {
            Ended::Finished(Ok(Outcome::Done(answer))) => {
                Called::Result(self.answered(who, agent, &saw, answer).await)
            }
            Ended::Finished(Ok(Outcome::StillWorking { .. })) => Called::Result(waiting(&saw)),
            Ended::Finished(Err(error)) => fail(describe_error(&error)),
            // The client has gone; what is said is not read.
            Ended::Cancelled => fail("The call was cancelled."),
            Ended::Lost(reason) => fail(reason),
            // The call goes on as a task, which the client polls.
            Ended::Task => self.task_for(who, agent, &saw).await,
            // As after the time limit: the task goes on.
            Ended::Shutdown => {
                if saw.task.is_some() && saw.conversation.is_some() {
                    Called::Result(waiting(&saw))
                } else {
                    fail(
                        "Sekisho is restarting and the agent hadn't named its task, so the \
                         answer can't be fetched later. Ask again.",
                    )
                }
            }
        }
    }

    /// The tool's result for an answer the agent gave.
    async fn answered(
        &self,
        who: &Who,
        agent: &EnvAgent,
        saw: &Saw<'_>,
        answer: Answer,
    ) -> CallToolResult {
        let awaiting = answer.state == State::InputRequired;
        let conversation = if saw.conversation.is_some()
            || answer.context_id.is_some()
            || answer.task_id.is_some()
        {
            match self
                .mcp
                .store
                .save_conversation(
                    saw.conversation,
                    who.caller.user,
                    agent.entry_id,
                    who.env_id,
                    answer.context_id.as_deref(),
                    answer.task_id.as_deref().map(|task| (task, awaiting)),
                    self.now(),
                )
                .await
            {
                Ok(id) => id,
                Err(error) => {
                    warn!(%error, "keeping a conversation failed");
                    return failure(UNAVAILABLE);
                }
            }
        } else {
            None
        };
        present(&agent.target, &answer, conversation)
    }
}

enum Job<'a> {
    Ask(Question<'a>),
    Fetch {
        task: String,
        context: Option<String>,
    },
}

enum Ended {
    Finished(Result<Outcome, ClientError>),
    Cancelled,
    Lost(String),
    /// The time came to hand a client that declared tasks one.
    Task,
    Shutdown,
}

/// Ready when the server is shutting down. A server that is gone without
/// saying so is not shutting down.
async fn stopped(mut shutdown: watch::Receiver<bool>) {
    loop {
        if *shutdown.borrow_and_update() {
            return;
        }
        if shutdown.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

fn describe_error(error: &ClientError) -> String {
    error.to_string()
}

/// A call that stopped waiting: the answer is fetched with `agent_result`.
fn waiting(saw: &Saw<'_>) -> CallToolResult {
    let Some(id) = saw.conversation else {
        return failure(
            "The agent is still working, but didn't name its task, so the answer can't be \
             fetched later. Ask again.",
        );
    };
    CallToolResult::success(vec![ContentBlock::text(format!(
        "The agent is still working on it. Call agent_result with this conversation_id to \
         get the answer.\nconversation_id: {id}"
    ))])
}

/// An answer as the model reads it.
fn present(target: &str, answer: &Answer, conversation: Option<Uuid>) -> CallToolResult {
    let parts = answer.parts();
    let words: Vec<&str> = parts
        .iter()
        .filter_map(|part| match part {
            Part::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let head = match answer.state {
        State::Failed => Some("The agent's task failed"),
        State::Canceled => Some("The agent's task was canceled"),
        State::Rejected => Some("The agent rejected the task"),
        State::AuthRequired => Some("The agent needs a sign-in that Sekisho can't give it"),
        _ => None,
    };
    if let Some(head) = head {
        return failure(if words.is_empty() {
            format!("{head}.")
        } else {
            format!("{head}: {}", words.join("\n"))
        });
    }
    let mut blocks = Vec::new();
    let mut data = Vec::new();
    for part in parts {
        match part {
            Part::Text(text) => blocks.push(ContentBlock::text(text.clone())),
            Part::Data(value) => {
                blocks.push(ContentBlock::text(value.to_string()));
                data.push(value.clone());
            }
            Part::File(file) => blocks.push(file_block(file)),
        }
    }
    if blocks.is_empty() {
        blocks.push(ContentBlock::text("The agent answered with nothing."));
    }
    if answer.truncated {
        blocks.push(ContentBlock::text(
            "[Sekisho cut the agent's answer off at 1 MiB.]",
        ));
    }
    if answer.state == State::InputRequired {
        blocks.push(ContentBlock::text(format!(
            "The agent is waiting for your reply. Call ask_{target} again with your reply as \
             message and this conversation_id."
        )));
    }
    if let Some(id) = conversation {
        blocks.push(ContentBlock::text(format!("conversation_id: {id}")));
    }
    let mut result = CallToolResult::success(blocks);
    result.structured_content = match data.len() {
        0 => None,
        1 if data[0].is_object() => data.pop(),
        _ => Some(json!({ "data": data })),
    };
    result
}

/// A file the agent sent: inside the answer when small, a link when it is
/// at an `https` address, else only said to be there. Other addresses
/// (`http`, `file:`, `javascript:`, `data:`) are never passed on.
fn file_block(file: &client::File) -> ContentBlock {
    let name = file.name.as_deref().filter(|n| !n.is_empty());
    let called = name.unwrap_or("a file");
    match &file.content {
        FileContent::Bytes(bytes) if bytes.len() <= FILE_LIMIT => {
            let safe: String = called
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || "._-".contains(c) {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let mut contents =
                ResourceContents::blob(STANDARD.encode(bytes), format!("sekisho-file:///{safe}"));
            if let Some(media_type) = &file.media_type {
                contents = contents.with_mime_type(media_type.clone());
            }
            ContentBlock::resource(contents)
        }
        FileContent::Bytes(bytes) => ContentBlock::text(format!(
            "[The agent sent {called}, {} KiB. Sekisho passes on files up to {} KiB only.]",
            bytes.len().div_ceil(1024),
            FILE_LIMIT / 1024
        )),
        FileContent::Uri(uri) if is_https(uri) => {
            let mut link = Resource::new(uri.clone(), name.unwrap_or(uri));
            if let Some(media_type) = &file.media_type {
                link = link.with_mime_type(media_type.clone());
            }
            ContentBlock::resource_link(link)
        }
        FileContent::Uri(_) => ContentBlock::text(format!(
            "[The agent sent {called} at an address Sekisho doesn't pass on.]"
        )),
    }
}

fn is_https(uri: &str) -> bool {
    Url::parse(uri).is_ok_and(|url| url.scheme() == "https" && url.host_str().is_some())
}

/// What the call has learned as the agent answers: its IDs are recorded as
/// the caller's before an answer goes on, and kept as the conversation.
struct Saw<'a> {
    tools: &'a Tools,
    who: &'a Who,
    agent: &'a EnvAgent,
    conversation: Option<Uuid>,
    progress: Option<mpsc::UnboundedSender<String>>,
    task: Option<String>,
    /// True once the call has a conversation and the agent has named its task.
    named: watch::Sender<bool>,
}

#[async_trait]
impl Observer for Saw<'_> {
    async fn answer(&mut self, value: &Value) -> Result<(), String> {
        let store = &self.tools.mcp.store;
        let now = self.tools.now();
        let ids = remember_ids(
            store,
            self.agent,
            self.who.env(),
            self.who.caller.user,
            value,
            now,
        )
        .await
        .map_err(|error| {
            warn!(%error, "recording the agent's IDs failed");
            UNAVAILABLE.to_owned()
        })?;
        if let Some(task) = ids.tasks.first() {
            self.task = Some(task.clone());
        }
        let context = ids.contexts.first();
        if context.is_some() || self.task.is_some() {
            let saved = store
                .save_conversation(
                    self.conversation,
                    self.who.caller.user,
                    self.agent.entry_id,
                    self.who.env_id,
                    context.map(String::as_str),
                    self.task.as_deref().map(|task| (task, false)),
                    now,
                )
                .await
                .map_err(|error| {
                    warn!(%error, "keeping a conversation failed");
                    UNAVAILABLE.to_owned()
                })?;
            if saved.is_some() {
                self.conversation = saved;
            }
        }
        if self.task.is_some() && self.conversation.is_some() {
            let _ = self.named.send(true);
        }
        Ok(())
    }

    async fn progress(&mut self, note: &str) {
        if let Some(progress) = &self.progress {
            let _ = progress.send(note.to_owned());
        }
    }
}

/// Posts to the agent as the A2A route would: after the same checks, with
/// the agent's credential and, when its entry says so, who is calling.
struct Via<'a> {
    tools: &'a Tools,
    who: &'a Who,
    target: &'a str,
    /// Who the records of its requests name.
    origin: CallOrigin,
}

#[async_trait]
impl Transport for Via<'_> {
    async fn post(&self, body: Vec<u8>) -> Result<Reply, Failure> {
        let tools = self.tools;
        let admitted = admit(
            &tools.hooks,
            self.who.env(),
            self.target,
            &self.who.caller,
            &self.origin,
            &body,
            tools.now(),
        )
        .await
        .map_err(|why| Failure::Refused(denied(why)))?;
        let entry = admitted.entry;
        // The call is recorded, so its end is too, however it ends: dropped
        // on the way out of here, with the answer, or with a cancelled call.
        let mut end = AgentCallEnd::new(
            (tools.hooks.audit.clone(), tools.hooks.clock.clone()),
            self.origin.clone(),
            Some(tools.hooks.cache.environment_ref(self.who.env())),
            agent_target(&entry),
            admitted.request_id,
        );
        let unavailable = |error: StoreError| {
            warn!(%error, "preparing a call to an agent failed");
            Failure::Refused(UNAVAILABLE.to_owned())
        };
        let interface = entry
            .callable()
            .cloned()
            .ok_or_else(|| Failure::Refused(NO_AGENT.to_owned()))?;
        let url = Url::parse(&interface.url)
            .map_err(|_| Failure::Refused("The agent's address isn't usable.".to_owned()))?;
        let allow_private = tools
            .mcp
            .store
            .entry_allows_private(entry.entry_id)
            .await
            .map_err(unavailable)?;
        if !may_connect(&tools.mcp, &url, allow_private).await {
            return Err(Failure::Refused(
                "Sekisho may not call the agent at its address.".to_owned(),
            ));
        }
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/event-stream"),
        );
        let credentials = tools
            .mcp
            .store
            .agent_credentials(&tools.mcp.secret_box, &[entry.entry_id])
            .await
            .map_err(unavailable)?;
        if let Some(credential) = credentials.get(&entry.entry_id) {
            let name = HeaderName::from_bytes(credential.header.as_bytes())
                .map_err(|_| Failure::Refused(UNAVAILABLE.to_owned()))?;
            let mut value = HeaderValue::from_str(credential.value.expose())
                .map_err(|_| Failure::Refused(UNAVAILABLE.to_owned()))?;
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        if let Some(token) = &admitted.caller_token {
            let mut value = HeaderValue::from_str(token)
                .map_err(|_| Failure::Refused(UNAVAILABLE.to_owned()))?;
            value.set_sensitive(true);
            headers.insert(HeaderName::from_static("x-sekisho-caller"), value);
        }
        let streamed = tools
            .mcp
            .outbound
            .open(Method::POST, &url, allow_private, headers, Some(body))
            .await
            .map_err(Failure::Unreachable)?;
        end.answered(streamed.status);
        let events = streamed
            .headers
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("text/event-stream"));
        Ok(Reply {
            status: streamed.status,
            events,
            body: Box::new(Opened { streamed, end }),
        })
    }
}

/// An agent's answer, being read.
struct Opened {
    streamed: sekisho_outbound::Streamed,
    end: AgentCallEnd,
}

#[async_trait]
impl client::Body for Opened {
    async fn chunk(&mut self) -> Result<Option<Vec<u8>>, String> {
        let chunk = self.streamed.chunk().await?;
        if chunk.is_none() {
            self.end.whole();
        }
        Ok(chunk)
    }
}
