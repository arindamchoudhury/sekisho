//! The `extAuthz` hook (HTTP): agentgateway forwards each request's method,
//! path and `Authorization` header; a 2xx answer lets the request through and
//! any other answer goes back to the client as is.
//!
//! agentgateway's `llm:` block adds three headers to the hook request from its
//! config (`addRequestHeaders`), overwriting any copy the client sent:
//! `x-sekisho-env`, the environment segment of the client's path
//! (`/env/<env>/…`), `x-sekisho-model`, the model the request names
//! (`llm.requestModel`, from the body, or from the path for Gemini), and
//! `x-sekisho-fields`, what the body says of other models
//! ([`crate::fields`]).
//!
//! Checks, in order: a well-formed `Bearer` credential (else 401). For an
//! environment key: known, with the right secret (else 403 `unknown_key`),
//! for the calling route's environment (`x-sekisho-env`), active, and owned
//! by someone who may use the environment (else 403 with a reason). For a
//! session token: valid and unexpired, its session not ended and its user
//! enabled (else 401 with a reason), and its user may use the environment
//! (else 403 `no_access`, which an environment that doesn't exist gets too). Then the model: a POST to a model endpoint (else
//! 404 `not_found`), naming a model the environment lists (else 404
//! `model_not_found`, the same answer whether or not Sekisho has the model
//! elsewhere), which the client's API reaches (else 400 `api_not_served`,
//! naming the APIs that do). Then the body's other fields (D393): readable,
//! no guarded key in another spelling, and every other model named, listed by
//! the environment from the same provider and allowed by the key (else 400
//! `unreadable_fields`, `respelled_key`, `second_model_hidden` or
//! `second_model_not_allowed`). Then no used-up budget (else 402, D234). So a caller
//! learns nothing about an environment's models before its access is
//! checked. The model refusals carry no `reason`.
//!
//! An MCP route (`/env/<env>/mcp`) takes its environment from the path. In
//! order: an `Origin`, if sent, must be the gateway's (else 403
//! `bad_origin`, D282); the credential, where a session token must be for
//! this endpoint (D252) and every 401 says where the endpoint's metadata is;
//! the key's environment and state; access; the method (POST, GET or
//! DELETE, else 404). No model or budget check. An allowed request gets a
//! subject token and the servers the caller can use now.
//!
//! An A2A route (`/env/<env>/a2a/<agent>`, and its card) takes the same
//! credentials as the model routes, never an MCP endpoint's token. The
//! credential and access are checked before the agent is looked up, so
//! nothing about agents shows to someone who may not use the environment; an
//! agent that isn't there, isn't called, or has no interface is one 404 (see
//! [`crate::a2a`]). The route is a POST whose body is checked here; the card
//! is a GET.
//!
//! The hook also reads what the request says about its client
//! ([`crate::context`]): every allowed answer names the coding tool, and its
//! version and session when the request gives them, for the gateway's
//! metadata (D228). No check reads them.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, ORIGIN, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use ipnet::IpNet;
use sekisho_core::access::can_use;
use sekisho_core::audit::{Actor, AuditEvent, Credential, CredentialKind, EnvRef, Outcome};
use sekisho_core::formats::{ClientApi, ProviderKind, reaches};
use sekisho_core::key_limits::{KeyLimits, MAX_TOOLS_HEADER, tools_header};
use sekisho_core::names::{EntryName, EnvName};
use sekisho_core::routes::{RouteKind, mcp_resource, resource_metadata_url};
use sekisho_core::subject_token::{self, Subject, SubjectCredential, SubjectKey};
use sekisho_core::{
    ON_BEHALF_OF_HEADER, REQUEST_HEADER, SESSION_HEADER, TOOL_HEADER, TOOL_VERSION_HEADER,
    TRACE_HEADER, USER_AGENT_HEADER,
};
use sekisho_store::audit::AuditWriter;
use sekisho_store::{BudgetStatus, Store, StoreError};
use serde_json::json;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use url::Url;
use uuid::Uuid;

use crate::a2a::{A2aDenied, CallerSigner, MAX_BODY, admit};
use crate::cache::{AuthCache, CachedEnvironment, CachedUser};
use crate::calls::CallOrigin;
use crate::context::{LOG_TARGET, RequestContext, request_context};
use crate::credential::{Accept, Authenticated, Delegation, Refusal, authenticate, presented};
use crate::fields::{FieldsRefusal, Place, SecondModel, second_models};
use crate::mcp_guard::Caller;
use crate::ratelimit::Payer;

/// The header each route adds to the hook request, naming its environment.
pub const ROUTE_ENV_HEADER: &str = "x-sekisho-env";

/// The header agentgateway adds to the hook request, naming the model the
/// request asks for (`llm.requestModel`).
pub const ROUTE_MODEL_HEADER: &str = "x-sekisho-model";

/// What every hook needs.
#[derive(Clone)]
pub struct HooksState {
    pub cache: Arc<AuthCache>,
    pub store: Store,
    /// The current time; tests fix it.
    pub clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync>,
    pub mcp: McpAuthz,
    pub a2a: A2aAuthz,
    /// Where the hooks' audit records go (D358): a queue that never waits.
    pub audit: AuditWriter,
    /// The proxies whose `X-Forwarded-For` names a client's address
    /// (`SEKISHO_TRUSTED_PROXIES`, D277).
    pub trusted_proxies: Arc<[IpNet]>,
}

/// What checking an A2A route needs beyond the rest.
#[derive(Clone)]
pub struct A2aAuthz {
    /// Signs the token that tells an agent who is calling.
    pub signer: CallerSigner,
}

/// What checking an MCP route needs beyond the rest.
#[derive(Clone)]
pub struct McpAuthz {
    /// Signs the subject token the gateway passes on.
    pub subject_key: SubjectKey,
    /// Where clients reach the gateway.
    pub gateway_url: String,
}

/// Answers any method on any path.
pub fn router(state: HooksState) -> Router {
    Router::new().fallback(check).with_state(state)
}

enum Decision {
    Allow {
        payer: Payer,
        env: EnvName,
    },
    /// With a reason for a session token.
    Unauthorized(Option<&'static str>),
    Forbidden(&'static str),
    /// Not a POST to a model endpoint.
    NotFound,
    /// The environment doesn't list the model; `None` when the request
    /// names none.
    ModelNotFound(Option<String>),
    /// The environment lists the model, but the key's list doesn't (D337).
    ModelNotAllowed(String),
    /// The client's API doesn't reach the model.
    ApiNotServed {
        model: String,
        api: ClientApi,
        kind: ProviderKind,
    },
    /// The request's other fields can't be checked (D393).
    Fields(FieldsRefusal),
    /// The request names another model that the environment doesn't list from
    /// this provider, or the key may not use.
    SecondModel {
        model: String,
        second: SecondModel,
    },
    BudgetExhausted(BudgetStatus),
    Unavailable,
    AllowMcp {
        payer: Payer,
        env: EnvName,
        subject: String,
        targets: Vec<String>,
        /// What the caller's tools are, as the inner route's rule reads them.
        tools: String,
        /// What the kept servers' instructions come to, for `initialize`.
        instructions: Option<String>,
    },
    /// An MCP route's 401, with its `WWW-Authenticate` value.
    McpUnauthorized {
        reason: Option<&'static str>,
        challenge: String,
    },
    BadOrigin,
    /// An A2A call that may go on, with the token for the agent when its
    /// entry asks for one.
    AllowA2a {
        payer: Payer,
        env: EnvName,
        caller_token: Option<String>,
        /// The ID the call is recorded under, for the guard's record of how
        /// it ends.
        request_id: String,
    },
    A2a(A2aDenied),
}

/// The request's body, read only for an A2A or MCP route's POST.
enum Body {
    None,
    Bytes(Bytes),
    TooLarge,
}

async fn check(State(state): State<HooksState>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let route = RouteKind::of(parts.uri.path());
    let context = request_context(
        &parts.headers,
        &state.trusted_proxies,
        match route {
            Some(RouteKind::Mcp(_)) => "mcp",
            Some(RouteKind::A2a { card: false, .. }) => "a2a",
            Some(RouteKind::A2a { card: true, .. }) => "a2a_card",
            Some(RouteKind::Model) | None => "model",
        },
    );
    tracing::debug!(
        target: LOG_TARGET,
        tool = context.tool.name.as_str(),
        version = context.tool.version.as_deref(),
        client = context.client_address.map(tracing::field::display),
        route = context.route,
        "request context"
    );
    let wants_body = parts.method == Method::POST
        && matches!(
            route,
            Some(RouteKind::A2a { card: false, .. } | RouteKind::Mcp(_))
        );
    let body = if wants_body {
        match axum::body::to_bytes(body, MAX_BODY).await {
            Ok(bytes) => Body::Bytes(bytes),
            Err(_) => Body::TooLarge,
        }
    } else {
        Body::None
    };
    let mut acting = None;
    let mut who = Who::default();
    let decision = decide(
        &state,
        &parts.method,
        parts.uri.path(),
        (&parts.headers, &context),
        &body,
        &mut acting,
        &mut who,
    )
    .await;
    let behind = who.behind();
    if decision.status().is_success() {
        audit_use(&state, &decision);
        if let Some(acting) = acting {
            audit_acting(&acting);
        }
    } else {
        tracing::debug!(path = parts.uri.path(), status = ?decision.status(), "request refused");
        record_refusal(&state, (route, &parts.headers), &context, &decision, who);
    }
    let mut response = decision.into_response();
    if response.status().is_success() {
        record_headers(response.headers_mut(), &context, behind);
    }
    response
}

/// What a request showed of who sent it, for the record of its refusal.
#[derive(Clone, Default)]
pub(crate) struct Who {
    actor: Option<Actor>,
    credential: Option<Credential>,
    /// Of a token that failed verification: its `kid`, which names nobody.
    kid: Option<String>,
}

impl Who {
    /// The person an agent's request is made for: its key's creator, or
    /// whoever acts as it.
    fn behind(&self) -> Option<Uuid> {
        let (person, _) = self.actor.as_ref()?.on_behalf_of.as_ref()?;
        Some(*person)
    }

    /// Who makes the call in `context`, for its records.
    pub(crate) fn origin(&self, context: &RequestContext) -> CallOrigin {
        let actor = self.actor.clone().unwrap_or_else(Actor::anonymous);
        CallOrigin::new(actor, self.credential.clone(), context)
    }

    /// Who `authenticated` came from: `authorization` is the header it was
    /// read from, with the same `now` and `accept`.
    pub(crate) fn of(
        cache: &AuthCache,
        authenticated: &Authenticated,
        authorization: Option<&str>,
        now: OffsetDateTime,
        accept: Accept<'_>,
    ) -> Self {
        let (actor, kind, id) = match authenticated {
            Authenticated::Key { key, owner } => (
                actor(cache, owner, key.creator),
                CredentialKind::Key,
                key.id.to_string(),
            ),
            Authenticated::Session { user, session } => (
                actor(cache, user, None),
                CredentialKind::Session,
                session.to_string(),
            ),
            Authenticated::Delegated {
                agent, person, jti, ..
            } => (
                actor(cache, agent, Some(person.id)),
                CredentialKind::Delegated,
                jti.clone(),
            ),
            // What a credential that didn't authenticate still shows.
            Authenticated::Refused(refused) => {
                let shown = presented(cache, authorization, *refused, now, accept);
                return Self {
                    actor: shown
                        .user
                        .and_then(|id| cache.user(&id))
                        .map(|user| self::actor(cache, &user, shown.on_behalf_of)),
                    credential: shown.credential,
                    kid: shown.kid,
                };
            }
        };
        Self {
            actor: Some(actor),
            credential: Some(Credential { kind, id }),
            kid: None,
        }
    }
}

/// `user` as a record names them: an agent with the person behind it, its
/// key's creator or whoever acts as it, where there is one.
pub fn actor(cache: &AuthCache, user: &CachedUser, behind: Option<Uuid>) -> Actor {
    if user.agent.is_none() {
        return Actor::person(user.id, user.name.clone());
    }
    let behind = behind
        .and_then(|id| cache.user(&id))
        .map(|person| (person.id, person.name));
    Actor::agent(user.id, user.name.clone(), behind)
}

/// The record of a refusal (D354, D359): the event and why, with what the
/// request said of itself. It has no request ID, since `extAuthz` answers
/// before anything gives the request one.
pub fn refusal(
    event: &'static str,
    reason: &'static str,
    ctx: &RequestContext,
    credential: Option<Credential>,
    actor: Actor,
    environment: Option<EnvRef>,
    now: OffsetDateTime,
) -> AuditEvent {
    let mut record = AuditEvent::new(event, Outcome::Failure, actor, now)
        .with_reason(reason)
        .with_tool(ctx.tool.clone())
        .with_route(ctx.route);
    if let Some(address) = ctx.client_address {
        record = record.with_client_address(address);
    }
    if let Some(user_agent) = &ctx.user_agent {
        record = record.with_user_agent(user_agent);
    }
    if let Some(trace_id) = &ctx.trace_id {
        record = record.with_trace_id(trace_id.clone());
    }
    if let Some(credential) = credential {
        record = record.with_credential(credential);
    }
    if let Some(environment) = environment {
        record = record.with_environment(environment);
    }
    record
}

/// The reason recorded where quarantine is why a server or an agent isn't
/// there for the caller.
pub const QUARANTINED: &str = "server_quarantined";

/// Records why `decision` refused the request. The environment is the one the
/// request asked for, and only if there is one by that name: any other name
/// is the client's own words, as is a model's, which is never recorded.
fn record_refusal(
    state: &HooksState,
    (route, headers): (Option<RouteKind>, &HeaderMap),
    context: &RequestContext,
    decision: &Decision,
    who: Who,
) {
    let sent = headers.contains_key(AUTHORIZATION);
    let Some((event, mut reason)) = decision.audit(sent, who.actor.is_some()) else {
        return;
    };
    // Answered as an agent that isn't there, and listed as none; the record
    // alone says it is quarantine that keeps it out.
    if let (Decision::A2a(A2aDenied::NotFound), Some(RouteKind::A2a { env, agent, .. })) =
        (decision, &route)
        && state.cache.a2a_quarantined(env, agent.as_str())
    {
        reason = QUARANTINED;
    }
    let environment = match route {
        Some(RouteKind::Mcp(env) | RouteKind::A2a { env, .. }) => Some(env),
        Some(RouteKind::Model) | None => route_environment(headers),
    }
    .and_then(|env| state.cache.environment(&env))
    .map(|env| EnvRef {
        id: env.id,
        name: env.name.to_string(),
    });
    let mut record = refusal(
        event,
        reason,
        context,
        who.credential,
        who.actor.unwrap_or_else(Actor::anonymous),
        environment,
        (state.clock)(),
    );
    if let Some(kid) = who.kid {
        record = record.with_details(json!({ "kid": kid }));
    }
    if let Decision::BudgetExhausted(status) = decision {
        record = record.with_details(json!({ "budget": status.budget.name }));
    }
    state.audit.refused(record);
}

/// Records that the stream guard refused a request, or cut off its answer,
/// after `extAuthz` had let it in: `headers` are the request's and `route`
/// its kind. `ext_proc` is told no peer address, so none is recorded.
pub(crate) fn record_stream_refusal(
    audit: &AuditWriter,
    reason: &'static str,
    context: &RequestContext,
    who: Who,
    environment: Option<EnvRef>,
    request: Option<String>,
    now: OffsetDateTime,
) {
    let event = match reason {
        "unknown_key" | "revoked" | "expired" | "suspended" | "invalid" | "invalid_token"
        | "token_expired" | "session_ended" | "unavailable" => "auth.refused",
        _ => "access.refused",
    };
    let mut record = refusal(
        event,
        reason,
        context,
        who.credential,
        who.actor.unwrap_or_else(Actor::anonymous),
        environment,
        now,
    );
    if let Some(request) = request {
        record = record.with_request_id(request);
    }
    if let Some(kid) = who.kid {
        record = record.with_details(json!({ "kid": kid }));
    }
    audit.refused(record);
}

impl Decision {
    /// The event and reason a refusal is recorded as (D354); `None` for an
    /// allowed request. `sent` is whether the request had an `Authorization`
    /// header, `identified` whether it proved who sent it.
    fn audit(&self, sent: bool, identified: bool) -> Option<(&'static str, &'static str)> {
        const AUTH: &str = "auth.refused";
        const ACCESS: &str = "access.refused";
        Some(match self {
            Decision::Allow { .. } | Decision::AllowMcp { .. } | Decision::AllowA2a { .. } => {
                return None;
            }
            Decision::Unauthorized(reason) | Decision::McpUnauthorized { reason, .. } => (
                AUTH,
                match reason {
                    Some(reason) => reason,
                    None if sent => "malformed_credential",
                    None => "no_credential",
                },
            ),
            // The credential itself doesn't authenticate.
            Decision::Forbidden(
                reason @ ("unknown_key" | "revoked" | "expired" | "suspended" | "invalid"),
            ) => (AUTH, reason),
            Decision::Forbidden(reason) => (ACCESS, reason),
            Decision::BadOrigin => (ACCESS, "bad_origin"),
            Decision::NotFound => (ACCESS, "not_found"),
            Decision::ModelNotFound(_) => (ACCESS, "model_not_found"),
            Decision::ModelNotAllowed(_) => (ACCESS, "model_not_allowed"),
            Decision::ApiNotServed { .. } => (ACCESS, "api_not_served"),
            Decision::Fields(refused) => (ACCESS, fields_reason(refused)),
            Decision::SecondModel { .. } => (ACCESS, "second_model_not_allowed"),
            Decision::BudgetExhausted(_) => (ACCESS, "budget_exhausted"),
            // Before anyone is known, it is the credential that couldn't be
            // checked.
            Decision::Unavailable if identified => (ACCESS, "unavailable"),
            Decision::Unavailable => (AUTH, "unavailable"),
            Decision::A2a(denied) => match denied {
                A2aDenied::NotFound | A2aDenied::UnknownTask(_) => (ACCESS, "not_found"),
                A2aDenied::Refused(refused) => match refused.reason() {
                    // A key spelled another way (D332).
                    "respelled_key" => (AUTH, "respelled_key"),
                    reason => (ACCESS, reason),
                },
                A2aDenied::TooLarge => (ACCESS, "too_large"),
                A2aDenied::Unavailable => (ACCESS, "unavailable"),
            },
        })
    }
}

/// What the hook read about an allowed request, for the gateway's metadata
/// and from there the record of the call (D228, D364): the coding tool
/// always, the rest when there is any. All of it is cleaned here, so nothing
/// the client wrote reaches a spend descriptor as it was.
fn record_headers(headers: &mut HeaderMap, context: &RequestContext, behind: Option<Uuid>) {
    let tool = &context.tool;
    set(headers, TOOL_HEADER, tool.name.as_str());
    if let Some(version) = &tool.version {
        set(headers, TOOL_VERSION_HEADER, version);
    }
    if let Some(session) = &tool.session {
        set(headers, SESSION_HEADER, session);
    }
    if let Some(user_agent) = &context.user_agent {
        set(headers, USER_AGENT_HEADER, user_agent);
    }
    if let Some(trace_id) = &context.trace_id {
        set(headers, TRACE_HEADER, trace_id);
    }
    if let Some(person) = behind {
        set(headers, ON_BEHALF_OF_HEADER, &person.to_string());
    }
}

/// Logs each use of an agent's key (D336), at `debug`: which agent, which
/// key, who made it and in which environment. Never the secret, and nothing
/// for anyone else's key. The records are the calls' own, which name the key
/// too.
fn audit_use(state: &HooksState, decision: &Decision) {
    let (Decision::Allow { payer, env }
    | Decision::AllowMcp { payer, env, .. }
    | Decision::AllowA2a { payer, env, .. }) = decision
    else {
        return;
    };
    let Some(key) = payer.key.as_ref().and_then(|id| state.cache.key(id)) else {
        return;
    };
    let Some(creator) = key.creator else {
        return;
    };
    let agent = state.cache.user(&payer.person).and_then(|user| user.agent);
    tracing::debug!(
        target: "audit",
        action = "agent_key.used",
        agent = agent.as_deref().unwrap_or("unknown"),
        key = %key.id,
        creator = %creator,
        environment = %env,
        "an agent key was used"
    );
}

/// Who acted as an agent (D342), for the log.
struct Acting {
    agent: String,
    person: Uuid,
    session: Uuid,
    jti: String,
    environment: EnvName,
}

impl Acting {
    fn new(
        agent: &CachedUser,
        person: &CachedUser,
        (session, jti): (Uuid, String),
        env: &EnvName,
    ) -> Self {
        Self {
            agent: agent.agent.clone().unwrap_or_else(|| "unknown".to_owned()),
            person: person.id,
            session,
            jti,
            environment: env.clone(),
        }
    }
}

/// Logs each use of a delegated token (D342), at `debug`: the agent, the
/// person who acts as it, their session and the environment. Never the token.
/// The records are the calls' own, which name both.
fn audit_acting(acting: &Acting) {
    tracing::debug!(
        target: "audit",
        action = "delegated_token.used",
        agent = %acting.agent,
        person = %acting.person,
        session = %acting.session,
        jti = %acting.jti,
        environment = %acting.environment,
        "a person acted as an agent"
    );
}

/// The environment a delegated token may act in on this request, or the
/// refusal (D342). The token is for one environment: a request for any other
/// gets `wrong_environment` whether or not that one exists. In its own
/// environment, every request asks again whether the person still holds Run
/// and both may use it ([`AuthCache::delegation_refusal`], which keys use
/// too), so a missing environment and one they may not use answer alike.
fn delegated_environment(
    state: &HooksState,
    agent: &CachedUser,
    person: &CachedUser,
    token_env: &EnvName,
    route: Option<&EnvName>,
) -> Result<CachedEnvironment, &'static str> {
    if route != Some(token_env) {
        return Err("wrong_environment");
    }
    let Some(env) = state.cache.environment(token_env) else {
        return Err("delegation_refused");
    };
    match state.cache.delegation_refusal(person, agent, &env) {
        Some(reason) => Err(reason),
        None => Ok(env),
    }
}

/// The value of exactly one `Authorization` header.
fn single_authorization(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(AUTHORIZATION).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    value.to_str().ok()
}

/// The environment of the route that called the hook. agentgateway adds
/// `x-sekisho-env` to the hook request (`addRequestHeaders`) from the
/// client's path, overwriting any copy the client sent. The path itself
/// is read only for its API ([`model_refusal`]).
fn route_environment(headers: &HeaderMap) -> Option<EnvName> {
    let mut values = headers.get_all(ROUTE_ENV_HEADER).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    EnvName::parse(value.to_str().ok()?).ok()
}

/// The model the request names: exactly one non-empty `x-sekisho-model`.
fn route_model(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(ROUTE_MODEL_HEADER).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    value.to_str().ok().filter(|model| !model.is_empty())
}

/// Why the request may not reach the model it names, if it may not: it
/// must be a POST to a model endpoint (as the gateway's authorization rule
/// admits too), for a model the environment lists, through an API that
/// reaches it, and name no other model the caller may not use (D393).
/// `path` is the client's, without its query.
fn model_refusal(
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    env: &CachedEnvironment,
    limits: Option<&KeyLimits>,
) -> Option<Decision> {
    let Some(api) = ClientApi::of_route(path).filter(|_| method == Method::POST) else {
        return Some(Decision::NotFound);
    };
    let named = route_model(headers);
    let Some((model, listed)) = named.and_then(|m| env.models.get_key_value(m)) else {
        return Some(Decision::ModelNotFound(named.map(str::to_owned)));
    };
    // A key's own list narrows the environment's, never widens it.
    if limits.is_some_and(|limits| !limits.allows_model(model)) {
        return Some(Decision::ModelNotAllowed(model.clone()));
    }
    if !reaches(api, listed.kind, model) {
        return Some(Decision::ApiNotServed {
            model: model.clone(),
            api,
            kind: listed.kind,
        });
    }
    let seconds = match second_models(headers) {
        Ok(seconds) => seconds,
        Err(refused) => return Some(Decision::Fields(refused)),
    };
    // The provider gets the name as it is, so it must be that provider's.
    seconds
        .into_iter()
        .find(|second| {
            let same_provider = env
                .models
                .get(&second.name)
                .is_some_and(|other| other.provider == listed.provider);
            !same_provider || limits.is_some_and(|limits| !limits.allows_model(&second.name))
        })
        .map(|second| Decision::SecondModel {
            model: model.clone(),
            second,
        })
}

/// The refusal's code, for the answer and the record.
fn fields_reason(refused: &FieldsRefusal) -> &'static str {
    match refused {
        FieldsRefusal::Unreadable => "unreadable_fields",
        FieldsRefusal::Respelled(_) => "respelled_key",
        FieldsRefusal::Hidden(_) => "second_model_hidden",
    }
}

/// Whether the request's `Origin`, if it sends one, is the gateway's.
fn own_origin(headers: &HeaderMap, gateway_url: &str) -> bool {
    let mut values = headers.get_all(ORIGIN).iter();
    let Some(value) = values.next() else {
        return true;
    };
    let ours = Url::parse(gateway_url).map(|url| url.origin().ascii_serialization());
    values.next().is_none() && ours.is_ok_and(|ours| value.as_bytes() == ours.as_bytes())
}

/// Why a credential was refused, as every route answers it.
fn refused_credential(refused: Refusal) -> Decision {
    match refused {
        Refusal::Malformed => Decision::Unauthorized(None),
        Refusal::UnknownKey => Decision::Forbidden("unknown_key"),
        Refusal::InvalidToken | Refusal::TokenExpired | Refusal::SessionEnded => {
            Decision::Unauthorized(Some(refused.reason()))
        }
        Refusal::Unavailable => Decision::Unavailable,
    }
}

/// An MCP route's decision. Its 401 is built from the path alone, so it
/// doesn't tell whether the environment exists.
async fn decide_mcp(
    state: &HooksState,
    method: &Method,
    env: EnvName,
    headers: &HeaderMap,
    body: &Body,
    acting: &mut Option<Acting>,
    who: &mut Who,
) -> Decision {
    let gateway = &state.mcp.gateway_url;
    if !own_origin(headers, gateway) {
        return Decision::BadOrigin;
    }
    let now = (state.clock)();
    let authorization = single_authorization(headers);
    let resource = mcp_resource(gateway, &env);
    let accept = Accept::Resource(&resource);
    let authenticated = authenticate(
        &state.cache,
        &state.store,
        authorization,
        now,
        accept,
        Delegation::Accepted,
    )
    .await;
    *who = Who::of(&state.cache, &authenticated, authorization, now, accept);
    let (payer, credential, env, personal, key) = match authenticated {
        Authenticated::Refused(refused) => {
            return match refused_credential(refused) {
                Decision::Unauthorized(reason) => {
                    let mut challenge = format!(
                        "Bearer resource_metadata=\"{}\"",
                        resource_metadata_url(gateway, &env)
                    );
                    let sent = authorization
                        .and_then(|value| value.split_once(' '))
                        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"));
                    if sent {
                        challenge.push_str(", error=\"invalid_token\"");
                    }
                    Decision::McpUnauthorized { reason, challenge }
                }
                other => other,
            };
        }
        Authenticated::Key { key, owner } => {
            let Some(env) = (env == key.environment)
                .then(|| state.cache.environment(&env))
                .flatten()
            else {
                return Decision::Forbidden("wrong_environment");
            };
            if let Some(reason) = state.cache.key_refusal(&key, &owner, &env, now) {
                return Decision::Forbidden(reason);
            }
            state.cache.key_uses().mark(&key.id, now);
            let payer = Payer {
                person: owner.id,
                key: Some(key.id.clone()),
            };
            let credential = SubjectCredential::Key {
                id: key.id.clone(),
                personal_connections: key.personal_connections,
            };
            let personal = key.personal_connections;
            (payer, credential, env.name, personal, Some(key))
        }
        Authenticated::Delegated {
            agent,
            person,
            session,
            environment,
            jti,
        } => {
            let env = match delegated_environment(state, &agent, &person, &environment, Some(&env))
            {
                Ok(env) => env,
                Err(reason) => return Decision::Forbidden(reason),
            };
            *acting = Some(Acting::new(&agent, &person, (session, jti), &env.name));
            let payer = Payer {
                person: agent.id,
                key: None,
            };
            // No connected account is the agent's, whoever acts as it.
            let credential = SubjectCredential::Delegated {
                session,
                person: person.id,
            };
            (payer, credential, env.name, false, None)
        }
        Authenticated::Session { user, session } => {
            // An environment that doesn't exist gets the answer one the person
            // may not use gets: the two must not be told apart (risk 11).
            let Some(env) = state.cache.environment(&env) else {
                return Decision::Forbidden("no_access");
            };
            if !can_use(&user.access, &env.access_groups) {
                return Decision::Forbidden("no_access");
            }
            let payer = Payer {
                person: user.id,
                key: None,
            };
            (
                payer,
                SubjectCredential::Session(session),
                env.name,
                true,
                None,
            )
        }
    };
    if !matches!(*method, Method::POST | Method::GET | Method::DELETE) {
        return Decision::NotFound;
    }
    // What the caller reaches: the servers they can use, narrowed by the key's
    // limits (D337). An answer past the cap is refused, never cut.
    let reach = state
        .cache
        .mcp_reach(key.as_ref(), &env, payer.person, personal);
    let tools = tools_header(&reach);
    if tools.len() > MAX_TOOLS_HEADER {
        // An agent's key reaches the read-only tools and its grants (D339)
        // even with no limits of its own: say which it is, so nobody is sent
        // to narrow limits the key does not have.
        let agent = state.cache.user(&payer.person).and_then(|user| user.agent);
        let key = payer
            .key
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_default();
        if let Some(agent) = agent {
            tracing::warn!(
                action = "key_limits.refused",
                environment = %env,
                key = %key,
                agent = %agent,
                limit = %MAX_TOOLS_HEADER,
                "an agent's allowed tools (the read-only ones and its grants) are too many for the cap"
            );
            return Decision::Forbidden("agent_tools_too_many");
        }
        tracing::warn!(
            action = "key_limits.refused",
            environment = %env,
            key = %key,
            limit = %MAX_TOOLS_HEADER,
            "a key's limits make a list of tools past the cap"
        );
        return Decision::Forbidden("limits_too_large");
    }
    let targets = if reach.unlimited {
        state.cache.mcp_targets(&env, payer.person, personal)
    } else {
        reach.servers.keys().cloned().collect()
    };
    let subject = Subject {
        user: payer.person,
        credential,
        env: env.clone(),
    };
    let instructions = if *method == Method::POST && opens_session(body) {
        kept_instructions(state, &env, payer.person, personal, &targets).await
    } else {
        None
    };
    Decision::AllowMcp {
        subject: subject_token::issue(&state.mcp.subject_key, &subject, now),
        payer,
        env,
        targets,
        tools,
        instructions,
    }
}

/// Whether the body is a JSON-RPC `initialize` or `server/discover`: the
/// requests whose answers carry a server's `instructions`. A body that was
/// cut short, or isn't JSON-RPC, is not.
fn opens_session(body: &Body) -> bool {
    #[derive(serde::Deserialize)]
    struct Rpc {
        method: Option<String>,
    }
    let Body::Bytes(bytes) = body else {
        return false;
    };
    matches!(
        serde_json::from_slice::<Rpc>(bytes),
        Ok(Rpc { method: Some(m) }) if m == "initialize" || m == "server/discover"
    )
}

/// The instructions of the kept servers this caller can use, as the answer
/// to `initialize` carries them (D296, D297); what the store has for this
/// person, never another's.
async fn kept_instructions(
    state: &HooksState,
    env: &EnvName,
    person: Uuid,
    personal: bool,
    reached: &[String],
) -> Option<String> {
    // A server the caller can't reach tells them nothing.
    let kept: Vec<_> = state
        .cache
        .mcp_kept(env, person, personal)
        .into_iter()
        .filter(|(target, ..)| reached.contains(target))
        .collect();
    if kept.is_empty() {
        return None;
    }
    let wanted: Vec<(Uuid, String)> = kept.iter().map(|(_, e, u)| (*e, u.clone())).collect();
    let mut texts = match state.store.kept_instructions(person, &wanted).await {
        Ok(texts) => texts,
        Err(error) => {
            tracing::warn!(%error, "couldn't read kept instructions");
            return None;
        }
    };
    let servers: Vec<(String, String)> = kept
        .into_iter()
        .filter_map(|(target, entry, _)| texts.remove(&entry).map(|text| (target, text)))
        .collect();
    crate::instructions::compose(&servers)
}

/// An A2A route's or card's decision. The credential and the environment are
/// checked first, as for every route, so that nothing about agents shows
/// before access is proved; then the agent.
async fn decide_a2a(
    state: &HooksState,
    method: &Method,
    (env, agent, card): (EnvName, EntryName, bool),
    (headers, context): (&HeaderMap, &RequestContext),
    body: &Body,
    who: &mut Who,
) -> Decision {
    let now = (state.clock)();
    let authorization = single_authorization(headers);
    // Tokens for Sekisho itself; an MCP endpoint's are bound to its URL and
    // never pass `Accept::Sekisho`. A delegated token is for the model and MCP
    // routes alone (D342): here it is a token that is not valid, as it is
    // everywhere else.
    let authenticated = authenticate(
        &state.cache,
        &state.store,
        authorization,
        now,
        Accept::Sekisho,
        Delegation::Refused,
    )
    .await;
    *who = Who::of(
        &state.cache,
        &authenticated,
        authorization,
        now,
        Accept::Sekisho,
    );
    let (payer, env) = match authenticated {
        Authenticated::Refused(refused) => return refused_credential(refused),
        Authenticated::Key { key, owner } => {
            let Some(env) = (env == key.environment)
                .then(|| state.cache.environment(&env))
                .flatten()
            else {
                return Decision::Forbidden("wrong_environment");
            };
            if let Some(reason) = state.cache.key_refusal(&key, &owner, &env, now) {
                return Decision::Forbidden(reason);
            }
            state.cache.key_uses().mark(&key.id, now);
            (
                Payer {
                    person: owner.id,
                    key: Some(key.id),
                },
                env.name,
            )
        }
        // Never given: `Delegation::Refused` above. Answered the same way anyway.
        Authenticated::Delegated { .. } => return refused_credential(Refusal::InvalidToken),
        Authenticated::Session { user, .. } => {
            // As on an MCP route: an environment that doesn't exist is one the
            // person may not use.
            let Some(env) = state.cache.environment(&env) else {
                return Decision::Forbidden("no_access");
            };
            if !can_use(&user.access, &env.access_groups) {
                return Decision::Forbidden("no_access");
            }
            (
                Payer {
                    person: user.id,
                    key: None,
                },
                env.name,
            )
        }
    };
    let wanted = if card { Method::GET } else { Method::POST };
    if *method != wanted {
        return Decision::A2a(A2aDenied::NotFound);
    }
    let caller = Caller {
        user: payer.person,
        key: payer.key.clone(),
    };
    if card {
        // The card is shown only to those who may call the agent; to anyone
        // else the answer is the one for an agent that isn't there (D341).
        let callable = state
            .cache
            .a2a_agent(&env, agent.as_str())
            .is_some_and(|a| a.callable().is_some() && state.cache.may_call(&caller, &a));
        return if callable {
            Decision::Allow { payer, env }
        } else {
            Decision::A2a(A2aDenied::NotFound)
        };
    }
    let bytes = match body {
        Body::Bytes(bytes) => bytes.as_ref(),
        Body::None => &[],
        Body::TooLarge => return Decision::A2a(A2aDenied::TooLarge),
    };
    let origin = who.origin(context);
    match admit(state, &env, agent.as_str(), &caller, &origin, bytes, now).await {
        Ok(admitted) => Decision::AllowA2a {
            payer,
            env,
            caller_token: admitted.caller_token,
            request_id: admitted.request_id,
        },
        Err(denied) => Decision::A2a(denied),
    }
}

async fn decide(
    state: &HooksState,
    method: &Method,
    path: &str,
    (headers, context): (&HeaderMap, &RequestContext),
    body: &Body,
    acting: &mut Option<Acting>,
    who: &mut Who,
) -> Decision {
    match RouteKind::of(path) {
        Some(RouteKind::Mcp(env)) => {
            return decide_mcp(state, method, env, headers, body, acting, who).await;
        }
        Some(RouteKind::A2a { env, agent, card }) => {
            let headers = (headers, context);
            return decide_a2a(state, method, (env, agent, card), headers, body, who).await;
        }
        Some(RouteKind::Model) | None => {}
    }
    let now = (state.clock)();
    let route = route_environment(headers);
    let authorization = single_authorization(headers);
    let authenticated = authenticate(
        &state.cache,
        &state.store,
        authorization,
        now,
        Accept::Sekisho,
        Delegation::Accepted,
    )
    .await;
    *who = Who::of(
        &state.cache,
        &authenticated,
        authorization,
        now,
        Accept::Sekisho,
    );
    let (payer, env, limits) = match authenticated {
        Authenticated::Refused(refused) => return refused_credential(refused),
        Authenticated::Key { key, owner } => {
            let Some(env) = route
                .filter(|env| *env == key.environment)
                .and_then(|env| state.cache.environment(&env))
            else {
                return Decision::Forbidden("wrong_environment");
            };
            if let Some(reason) = state.cache.key_refusal(&key, &owner, &env, now) {
                return Decision::Forbidden(reason);
            }
            state.cache.key_uses().mark(&key.id, now);
            let payer = Payer {
                person: owner.id,
                key: Some(key.id),
            };
            (payer, env, Some(*key.limits))
        }
        Authenticated::Delegated {
            agent,
            person,
            session,
            environment,
            jti,
        } => {
            let env =
                match delegated_environment(state, &agent, &person, &environment, route.as_ref()) {
                    Ok(env) => env,
                    Err(reason) => return Decision::Forbidden(reason),
                };
            *acting = Some(Acting::new(&agent, &person, (session, jti), &env.name));
            let payer = Payer {
                person: agent.id,
                key: None,
            };
            // No key, so no key limits: the agent's own rules apply.
            (payer, env, None)
        }
        Authenticated::Session { user, .. } => {
            // As on an MCP route: an environment that doesn't exist, or none
            // named, is one the person may not use.
            let Some(env) = route.and_then(|env| state.cache.environment(&env)) else {
                return Decision::Forbidden("no_access");
            };
            if !can_use(&user.access, &env.access_groups) {
                return Decision::Forbidden("no_access");
            }
            let payer = Payer {
                person: user.id,
                key: None,
            };
            (payer, env, None)
        }
    };
    if let Some(refusal) = model_refusal(method, path, headers, &env, limits.as_ref()) {
        return refusal;
    }
    let env = env.name;
    match exhausted_budget(&state.store, &env, &payer, now).await {
        Ok(None) => Decision::Allow { payer, env },
        Ok(Some(status)) => Decision::BudgetExhausted(status),
        Err(error) => {
            tracing::warn!(%error, "budget check failed; refusing the request");
            Decision::Unavailable
        }
    }
}

/// The used-up budget among those the request counts against, if any: the
/// one that resets last, since the request stays refused until then.
///
/// Reads PostgreSQL on every request (two indexed queries). Plan 6 can cache
/// this if the latency target needs it.
pub async fn exhausted_budget(
    store: &Store,
    env: &EnvName,
    payer: &Payer,
    now: OffsetDateTime,
) -> Result<Option<BudgetStatus>, StoreError> {
    let budgets = store
        .applicable_budgets(env, payer.key.as_ref(), payer.person)
        .await?;
    if budgets.is_empty() {
        return Ok(None);
    }
    Ok(store
        .status(&budgets, now)
        .await?
        .into_iter()
        .filter(BudgetStatus::exhausted)
        .max_by(|a, b| {
            a.resets_at
                .cmp(&b.resets_at)
                .then_with(|| b.budget.name.cmp(&a.budget.name))
        }))
}

fn forbidden_message(reason: &str) -> &'static str {
    match reason {
        "revoked" => "this key was revoked",
        "expired" => "this key has expired",
        "suspended" => "this key is suspended",
        "wrong_environment" => "this key or token is not for this environment",
        "delegation_refused" => {
            "you may not act as this agent here: you need Run on the agent and use of the environment, and the agent must be enabled and able to use it"
        }
        "invalid" => {
            "this key may not be used: its owner, or the person who made it, may not use this environment"
        }
        "no_access" => "you may not use this environment",
        "limits_too_large" => {
            "this key's limits make a list of tools past 64 KiB; make a key with narrower limits"
        }
        "agent_tools_too_many" => {
            "this agent's allowed tools (the read-only ones and its grants) make a list past 64 KiB; revoke grants, or use a key whose limits name fewer tools"
        }
        _ => "unknown key",
    }
}

/// The client APIs that reach a model, in [`ClientApi::ALL`]'s order, as a
/// phrase: "the A", "the A or the B", "the A, the B or the C". Messages and
/// Chat Completions reach every model, so the list is never empty.
fn apis_reaching(kind: ProviderKind, model: &str) -> String {
    let apis: Vec<String> = ClientApi::ALL
        .into_iter()
        .filter(|api| reaches(*api, kind, model))
        .map(|api| format!("the {}", api.described()))
        .collect();
    match apis.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => "no API".to_owned(),
    }
}

impl Decision {
    fn status(&self) -> StatusCode {
        match self {
            Decision::Allow { .. } | Decision::AllowMcp { .. } | Decision::AllowA2a { .. } => {
                StatusCode::OK
            }
            Decision::A2a(denied) => match denied {
                A2aDenied::NotFound | A2aDenied::UnknownTask(_) => StatusCode::NOT_FOUND,
                A2aDenied::Refused(_) => StatusCode::FORBIDDEN,
                A2aDenied::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
                A2aDenied::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            },
            Decision::Unauthorized(_) | Decision::McpUnauthorized { .. } => {
                StatusCode::UNAUTHORIZED
            }
            Decision::Forbidden(_) | Decision::BadOrigin => StatusCode::FORBIDDEN,
            Decision::NotFound | Decision::ModelNotFound(_) | Decision::ModelNotAllowed(_) => {
                StatusCode::NOT_FOUND
            }
            Decision::ApiNotServed { .. } | Decision::Fields(_) | Decision::SecondModel { .. } => {
                StatusCode::BAD_REQUEST
            }
            // D234: not 429, which coding tools retry for minutes.
            Decision::BudgetExhausted(_) => StatusCode::PAYMENT_REQUIRED,
            Decision::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

fn set(headers: &mut HeaderMap, name: &'static str, value: &str) {
    match HeaderValue::from_str(value) {
        Ok(value) => {
            headers.insert(HeaderName::from_static(name), value);
        }
        Err(_) => tracing::debug!(header = name, "value is not a valid header; left out"),
    }
}

/// Who an allowed request comes from, for the gateway to pass on.
fn caller_headers(payer: &Payer, env: &EnvName) -> HeaderMap {
    let mut headers = HeaderMap::new();
    // `none` for a session: the charge then names no key.
    set(
        &mut headers,
        "x-sekisho-key",
        payer.key.as_ref().map_or("none", |k| k.as_str()),
    );
    set(&mut headers, "x-sekisho-person", &payer.person.to_string());
    set(&mut headers, "x-sekisho-env", env.as_str());
    headers
}

impl IntoResponse for Decision {
    fn into_response(self) -> Response {
        let status = self.status();
        let body = match self {
            Decision::Allow { payer, env } => {
                return (status, caller_headers(&payer, &env)).into_response();
            }
            Decision::AllowMcp {
                payer,
                env,
                subject,
                targets,
                tools,
                instructions,
            } => {
                let mut headers = caller_headers(&payer, &env);
                set(&mut headers, "x-sekisho-subject", &subject);
                // Empty rather than missing when there are none.
                set(&mut headers, "x-sekisho-mcp", &targets.join(","));
                set(&mut headers, "x-sekisho-mcp-tools", &tools);
                if let Some(text) = instructions {
                    // Base64: the text has newlines and any character.
                    use base64::Engine as _;
                    let encoded = base64::engine::general_purpose::STANDARD.encode(text);
                    set(&mut headers, "x-sekisho-instructions", &encoded);
                }
                return (status, headers).into_response();
            }
            Decision::AllowA2a {
                payer,
                env,
                caller_token,
                request_id,
            } => {
                let mut headers = caller_headers(&payer, &env);
                set(&mut headers, REQUEST_HEADER, &request_id);
                if let Some(token) = caller_token {
                    set(&mut headers, "x-sekisho-caller", &token);
                }
                return (status, headers).into_response();
            }
            Decision::A2a(denied) => match denied {
                A2aDenied::NotFound => json!({
                    "error": "not_found",
                    "message": "no such agent",
                }),
                A2aDenied::Refused(refused) => json!({
                    "error": "a2a_refused",
                    "reason": refused.reason(),
                    "message": refused.message(),
                }),
                A2aDenied::TooLarge => json!({
                    "error": "a2a_refused",
                    "reason": "too_large",
                    "message": "the request is larger than Sekisho passes to an agent",
                }),
                // As an agent answers a task it doesn't know, so a caller
                // learns no more than that.
                A2aDenied::UnknownTask(id) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32001, "message": "Task not found" },
                }),
                A2aDenied::Unavailable => json!({
                    "error": "unavailable",
                    "message": "Sekisho couldn't check this request; try again",
                }),
            },
            Decision::McpUnauthorized { reason, challenge } => {
                let mut response = Decision::Unauthorized(reason).into_response();
                if let Ok(value) = HeaderValue::from_str(&challenge) {
                    response.headers_mut().insert(WWW_AUTHENTICATE, value);
                }
                return response;
            }
            Decision::BadOrigin => json!({
                "error": "forbidden",
                "reason": "bad_origin",
                "message": "this Origin may not call the gateway",
            }),
            Decision::Unauthorized(None) => json!({
                "error": "unauthorized",
                "message": "send Authorization: Bearer <a sek_ environment key or a session token>",
            }),
            Decision::Unauthorized(Some(reason)) => json!({
                "error": "unauthorized",
                "reason": reason,
                "message": match reason {
                    "token_expired" => "the session token has expired; get a new one",
                    "session_ended" => "the session has ended; sign in again",
                    _ => "the session token is not valid; sign in again",
                },
            }),
            Decision::Forbidden(reason) => json!({
                "error": "forbidden",
                "reason": reason,
                "message": forbidden_message(reason),
            }),
            Decision::NotFound => json!({
                "error": "not_found",
                "message": "not a model endpoint",
            }),
            Decision::ModelNotFound(model) => json!({
                "error": "model_not_found",
                "message": match model {
                    Some(model) => format!("this environment has no model named {model}"),
                    None => "the request names no model".to_owned(),
                },
            }),
            Decision::ModelNotAllowed(model) => json!({
                "error": "model_not_found",
                "message": format!("this key may not use model {model}"),
            }),
            Decision::ApiNotServed { model, api, kind } => json!({
                "error": "api_not_served",
                "message": format!(
                    "{model} can't be reached through the {}; use {}",
                    api.described(),
                    apis_reaching(kind, &model),
                ),
            }),
            Decision::Fields(refused) => json!({
                "error": fields_reason(&refused),
                "message": match refused {
                    FieldsRefusal::Unreadable => "Sekisho couldn't check the request's fields: \
                        send a JSON object with fewer or shorter lists. \
                        Just after Sekisho is upgraded, try again in a moment"
                        .to_owned(),
                    FieldsRefusal::Respelled(key) => format!(
                        "the key {key} is another spelling of one Sekisho checks; \
                         write it in lower case"
                    ),
                    // Claude Code sends a request again without `fallbacks`
                    // when a refusal has these words.
                    FieldsRefusal::Hidden(Place::Field("fallbacks")) => "The `fallbacks` \
                        parameter is not supported unless it lists each model by name; do \
                        that, or leave it out"
                        .to_owned(),
                    FieldsRefusal::Hidden(place) => format!(
                        "{} may run a model the request doesn't name; name each model, \
                         or leave it out",
                        place.described()
                    ),
                },
            }),
            Decision::SecondModel { model, second } => json!({
                "error": "second_model_not_allowed",
                "message": format!(
                    "{}: the environment must list it from the same provider, and your key \
                     must allow it",
                    match second.place {
                        // As above: Claude Code reads these words too.
                        Place::Field("fallbacks") =>
                            format!("{} is not a valid fallback target for {model}", second.name),
                        place => format!(
                            "{} names {}, which you may not use with {model}",
                            place.described(),
                            second.name
                        ),
                    },
                ),
            }),
            Decision::BudgetExhausted(s) => {
                let resets_at = s
                    .resets_at
                    .format(&Rfc3339)
                    .expect("a UTC time always formats as RFC 3339");
                json!({
                    "error": "budget_exhausted",
                    "budget": s.budget.name,
                    "resets_at": resets_at,
                    "message": format!("Budget '{}' is used up until {resets_at}.", s.budget.name),
                })
            }
            Decision::Unavailable => json!({
                "error": "unavailable",
                "message": "Sekisho couldn't check this request; try again",
            }),
        };
        if status == StatusCode::PAYMENT_REQUIRED {
            // Read by the Stainless-generated SDKs that most coding tools
            // use: a retry can't help until the budget resets (D234).
            return (status, [("x-should-retry", "false")], Json(body)).into_response();
        }
        (status, Json(body)).into_response()
    }
}
