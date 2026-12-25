//! An A2A route's checks beyond who the caller is: what the request says,
//! whose task and context IDs it names, and the token that tells the agent
//! who is calling.
//!
//! `extAuthz` gets the request's body (the gateway asks for up to
//! [`MAX_BODY`] bytes and refuses a larger one), so everything here is
//! decided before the agent hears of the request. The route's `ext_proc`
//! reads each answer and records the IDs it names ([`remember_ids`]).

use std::fmt;
use std::sync::Arc;

use sekisho_a2a::rules::{A2aRefusal, TaskIds, answer_ids, inspect, named_ids, request_id};
use sekisho_core::audit::Outcome;
use sekisho_core::caller_token::{self, CallerClaims, CallerKind};
use sekisho_core::keys::EnvKeyId;
use sekisho_core::names::EnvName;
use sekisho_core::secret_box::SecretBox;
use sekisho_core::session_token::SigningKey;
use sekisho_store::audit::{CallKind, ToolCall};
use sekisho_store::{EnvAgent, IdsAdmitted, Store, StoreError};
use serde_json::Value;
use time::{Duration, OffsetDateTime};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::calls::{CallOrigin, agent_target};
use crate::mcp_guard::Caller;
use crate::tally;

/// The most `extAuthz` is asked for of a request's body. The gateway answers
/// a larger one with 413 itself; the hook refuses one it is handed anyway.
pub use sekisho_a2a::rules::MAX_BODY;

/// How long the signing key is kept before it is asked for again (D266).
const KEY_KEPT: Duration = Duration::seconds(30);

/// Why a call to an agent doesn't go on.
#[derive(Clone, Debug, PartialEq)]
pub enum A2aDenied {
    /// No such agent here, one without an interface, or the wrong verb:
    /// every one of them looks the same.
    NotFound,
    Refused(A2aRefusal),
    /// The body is over [`MAX_BODY`].
    TooLarge,
    /// A task or context that is not the caller's, or a task nobody has:
    /// answered as the agent would answer an unknown task, with this id.
    UnknownTask(Value),
    Unavailable,
}

/// A request that may go to the agent.
#[derive(Clone, Debug)]
pub struct Admitted {
    pub entry: EnvAgent,
    /// What tells the agent who is calling, when its entry says to.
    pub caller_token: Option<String>,
    /// The ID the call is recorded under. Whoever makes the call records how
    /// it ends under the same one (D372).
    pub request_id: String,
}

/// The signing key in force and when it was read.
type Kept = Option<(OffsetDateTime, Arc<SigningKey>)>;

/// Signs caller tokens with the key in force, which it asks the store for at
/// most every 30 seconds.
#[derive(Clone)]
pub struct CallerSigner {
    secret_box: SecretBox,
    kept: Arc<Mutex<Kept>>,
}

impl CallerSigner {
    pub fn new(secret_box: SecretBox) -> Self {
        Self {
            secret_box,
            kept: Arc::default(),
        }
    }

    async fn key(&self, store: &Store, now: OffsetDateTime) -> Option<Arc<SigningKey>> {
        let mut kept = self.kept.lock().await;
        if let Some((at, key)) = &*kept
            && *at <= now
            && now < *at + KEY_KEPT
        {
            return Some(Arc::clone(key));
        }
        *kept = None;
        match store.active_signing_key(&self.secret_box, now).await {
            Ok(Some(key)) => {
                let key = Arc::new(key);
                *kept = Some((now, Arc::clone(&key)));
                Some(key)
            }
            Ok(None) => None,
            Err(error) => {
                tracing::warn!(%error, "reading the signing key failed");
                None
            }
        }
    }

    /// A token for `audience`, the agent's URL. `None` when there is no key.
    #[allow(clippy::too_many_arguments)]
    pub async fn sign(
        &self,
        store: &Store,
        issuer: &str,
        caller: &Caller,
        kind: CallerKind,
        env: &EnvName,
        audience: &str,
        now: OffsetDateTime,
    ) -> Option<String> {
        let key = self.key(store, now).await?;
        let claims = CallerClaims::new(
            issuer,
            &caller.user.to_string(),
            kind,
            env.as_str(),
            caller.key.as_ref().map(EnvKeyId::as_str),
            audience,
            now,
        );
        Some(caller_token::issue(&key, &claims))
    }
}

/// Checks a request to the agent `target` of `env` for `caller`: the agent
/// is there and can be called, the request is one Sekisho passes on, and the
/// IDs it names are the caller's. Contexts nobody holds become the caller's
/// here, so two first sends for one context leave it with one person.
///
/// This is the one place a call to an agent is recorded (D106), by its route
/// or by an agent tool: `origin` says who makes it.
pub async fn admit(
    state: &crate::authz::HooksState,
    env: &EnvName,
    target: &str,
    caller: &Caller,
    origin: &CallOrigin,
    body: &[u8],
    now: OffsetDateTime,
) -> Result<Admitted, A2aDenied> {
    let Some(agent) = state.cache.a2a_agent(env, target) else {
        return Err(A2aDenied::NotFound);
    };
    let Some(interface) = agent.callable().cloned() else {
        return Err(A2aDenied::NotFound);
    };
    // Before anything else about the request is looked at, so nothing in
    // the answer tells a caller without Call from a caller of an agent that
    // isn't there (D341).
    if !state.cache.may_call(caller, &agent) {
        return Err(A2aDenied::NotFound);
    }
    let Some(kind) = state.cache.user(&caller.user).map(|user| user.kind()) else {
        return Err(A2aDenied::Unavailable);
    };
    if body.len() > MAX_BODY {
        return Err(A2aDenied::TooLarge);
    }
    let (call, value) = inspect(body, agent.caller_identity()).map_err(A2aDenied::Refused)?;
    if call.version != interface.version {
        return Err(A2aDenied::Refused(A2aRefusal::MethodNotAllowed));
    }
    let ids = named_ids(&call, &value);
    match state
        .store
        .admit_a2a_ids(agent.entry_id, env.as_str(), caller.user, &ids, now)
        .await
    {
        Ok(IdsAdmitted::Yes) => {}
        Ok(IdsAdmitted::UnknownTask | IdsAdmitted::ForeignContext) => {
            return Err(A2aDenied::UnknownTask(request_id(&value)));
        }
        Err(error) => {
            tracing::warn!(%error, "checking task IDs failed; refusing the request");
            return Err(A2aDenied::Unavailable);
        }
    }
    let caller_token = if agent.caller_identity() {
        let token = state
            .a2a
            .signer
            .sign(
                &state.store,
                state.cache.issuer(),
                caller,
                kind,
                env,
                &agent.url,
                now,
            )
            .await;
        match token {
            Some(token) => Some(token),
            None => return Err(A2aDenied::Unavailable),
        }
    } else {
        None
    };
    // One line per admitted call, at `debug`: who, of what kind, with which
    // key, and the agent. Never a token or a secret. The record is the call's
    // own, below.
    tracing::debug!(
        target: "audit",
        action = "a2a.call",
        caller = %caller.user,
        kind = kind.as_str(),
        key = caller.key.as_ref().map_or("none", EnvKeyId::as_str),
        environment = env.as_str(),
        agent = target,
        sekisho_agent = state.cache.linked_agent_name(&agent).unwrap_or_default(),
        "a2a call"
    );
    let request_id = tally::request_id();
    let grant = state.cache.a2a_grant(caller.user, agent.entry_id);
    state.audit.call(ToolCall {
        kind: CallKind::Agent,
        request_id: Some(request_id.clone()),
        parent_request_id: origin.parent.clone(),
        trace_id: origin.trace_id.clone(),
        occurred_at: now,
        actor: origin.actor.clone(),
        credential: origin.credential.clone(),
        environment: state.cache.environment_ref(env),
        entry: agent_target(&agent),
        method: call.method.to_owned(),
        tool_name: None,
        client_status: None,
        upstream_status: None,
        jsonrpc_code: None,
        tool_error: false,
        // How it goes is known when it ends (`agent.call_ended`).
        outcome: Outcome::Unknown,
        error_type: None,
        duration_ms: None,
        a2a_task_id: ids.tasks.first().cloned(),
        grant_id: grant.map(|grant| grant.id),
        definition_sha256: grant.map(|grant| grant.digest),
        tool: origin.tool.clone(),
        user_agent: origin.user_agent.clone(),
    });
    Ok(Admitted {
        entry: agent,
        caller_token,
        request_id,
    })
}

/// Why an answer's IDs weren't recorded, so that it must not go on.
#[derive(Debug)]
pub enum NotRemembered {
    TooMany,
    /// An ID is someone else's, or the store can't be written.
    Store(StoreError),
}

impl fmt::Display for NotRemembered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotRemembered::TooMany => f.write_str("the answer names more IDs than Sekisho records"),
            NotRemembered::Store(error) => error.fmt(f),
        }
    }
}

/// Records the IDs one answer (or one event of a stream) names as the
/// caller's, before the answer is released.
pub async fn remember_ids(
    store: &Store,
    agent: &EnvAgent,
    env: &EnvName,
    user: Uuid,
    answer: &Value,
    now: OffsetDateTime,
) -> Result<TaskIds, NotRemembered> {
    let ids = answer_ids(answer).map_err(|_| NotRemembered::TooMany)?;
    store
        .remember_a2a_ids(agent.entry_id, env.as_str(), user, &ids, now)
        .await
        .map_err(NotRemembered::Store)?;
    Ok(ids)
}
