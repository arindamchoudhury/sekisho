//! Who is calling: people by their session tokens for the API, environment
//! keys on the routes machines read, gateway agents by the gateway token.
//!
//! A session token is checked against the published signing keys, its
//! session must not have ended, and the person is read from the database on
//! every request, so disabling them or changing their admin mark applies at
//! once. Admins are the people marked as one and the members of
//! `SEKISHO_ADMIN_GROUPS`.
//!
//! What is refused here is recorded (D354, D359): a credential that was
//! presented and doesn't authenticate as `auth.refused`, and a signed-in
//! caller's 403 as `access.refused`. A request with no credential is only
//! asked to sign in.

use axum::extract::{Request, State};
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use sekisho_auth::refusals::api_context;
use sekisho_core::access::is_admin;
use sekisho_core::agents::creator_keeps_key;
use sekisho_core::audit::{Actor, Credential, CredentialKind, EnvRef};
use sekisho_core::keys::{EnvKeyId, KeyState, parse_token, verify_secret};
use sekisho_core::names::{AgentName, EnvName};
use sekisho_core::session_token::{TokenError, unverified_kid, verify};
use sekisho_hooks::authz::refusal;
use sekisho_hooks::context::RequestContext;
use sekisho_store::{EnvKey, StoreError, User};
use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::api::ApiError;
use crate::app::AppState;

/// The signed-in person behind a request.
#[derive(Clone, Debug)]
pub struct Caller {
    /// As stored now, not as the token says.
    pub user: User,
    pub session: Uuid,
    /// Marked as an admin, or in one of `SEKISHO_ADMIN_GROUPS`.
    pub admin: bool,
}

/// The reason a handler refused a request for, on its response, when the
/// status doesn't say: it is recorded, and never sent.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RefusedFor(pub &'static str);

/// Why a handler's answer is a refusal to record, if it is one.
fn refused_for(response: &Response) -> Option<&'static str> {
    if response.status() == StatusCode::FORBIDDEN {
        return Some("forbidden");
    }
    response.extensions().get::<RefusedFor>().map(|r| r.0)
}

/// Records the refusals of one request. Writing a record never waits for the
/// database (a caller may read a name or a key first), and nothing changes the
/// answer.
struct Recorder {
    state: AppState,
    context: RequestContext,
}

impl Recorder {
    fn new(state: &AppState, req: &Request, route: &'static str) -> Self {
        Self {
            state: state.clone(),
            context: api_context(
                req.headers(),
                req.extensions(),
                state.trusted_proxies(),
                route,
            ),
        }
    }

    fn record(
        &self,
        event: &'static str,
        reason: &'static str,
        actor: Actor,
        credential: Option<Credential>,
        environment: Option<EnvRef>,
        kid: Option<String>,
    ) {
        let mut record = refusal(
            event,
            reason,
            &self.context,
            credential,
            actor,
            environment,
            OffsetDateTime::now_utc(),
        );
        if let Some(kid) = kid {
            record = record.with_details(json!({ "kid": kid }));
        }
        self.state.audit().refused(record);
    }

    /// A credential that didn't authenticate.
    fn unauthenticated(&self, reason: &'static str, actor: Actor, credential: Option<Credential>) {
        self.record("auth.refused", reason, actor, credential, None, None);
    }

    /// An `Authorization` header that is no bearer token; without one there
    /// is nothing to record.
    fn not_a_bearer(&self, headers: &HeaderMap) {
        if headers.contains_key(AUTHORIZATION) {
            self.unauthenticated("malformed_credential", Actor::anonymous(), None);
        }
    }

    /// A token that didn't verify. It names nobody: only its `kid` is kept,
    /// and for a key's token the ID, if Sekisho issued it.
    fn bad_token(&self, reason: &'static str, token: &str) {
        let credential = parse_token(token)
            .filter(|(id, _)| self.state.cache().key(id).is_some())
            .map(|(id, _)| key_credential(&id));
        self.record(
            "auth.refused",
            reason,
            Actor::anonymous(),
            credential,
            None,
            unverified_kid(token),
        );
    }

    /// An authenticated caller refused.
    fn denied(&self, reason: &'static str, actor: Actor, credential: Credential) {
        self.record(
            "access.refused",
            reason,
            actor,
            Some(credential),
            None,
            None,
        );
    }
}

pub(crate) fn person(user: &User) -> Actor {
    Actor::person(user.id, user.email.clone())
}

pub(crate) fn session_credential(session: Uuid) -> Credential {
    Credential {
        kind: CredentialKind::Session,
        id: session.to_string(),
    }
}

fn key_credential(id: &EnvKeyId) -> Credential {
    Credential {
        kind: CredentialKind::Key,
        id: id.to_string(),
    }
}

/// Who a key acts for, for the record: its owner, and for an agent's key the
/// person who made it.
async fn key_actor(state: &AppState, key: &EnvKey) -> Actor {
    let store = state.store();
    let Ok(owner) = store.user(&key.owner).await else {
        return Actor::anonymous();
    };
    if !owner.agent {
        return person(&owner);
    }
    let creator = match key.creator {
        Some(creator) => store.user(&creator).await.ok(),
        None => None,
    };
    Actor::agent(
        owner.id,
        owner.name,
        creator.map(|creator| (creator.id, creator.email)),
    )
}

/// The token of an `Authorization: Bearer <token>` header.
fn bearer(headers: &HeaderMap) -> Option<&str> {
    let (scheme, token) = headers.get(AUTHORIZATION)?.to_str().ok()?.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then_some(token.trim())
}

fn unauthorized(message: &str) -> ApiError {
    ApiError::Unauthorized(message.to_owned())
}

/// The person a request's session token names.
async fn caller(
    state: &AppState,
    headers: &HeaderMap,
    recorder: &Recorder,
) -> Result<Caller, ApiError> {
    let Some(token) = bearer(headers) else {
        recorder.not_a_bearer(headers);
        return Err(unauthorized(
            "sign in: send your session token as a bearer token",
        ));
    };
    if verify_secret(token, state.bootstrap_sha256()) {
        recorder.unauthenticated("invalid_token", Actor::anonymous(), None);
        return Err(unauthorized(
            "sign in; the bootstrap token only works on /setup",
        ));
    }
    let cache = state.cache();
    let claims = match verify(
        token,
        |kid| cache.public_key(kid),
        cache.issuer(),
        OffsetDateTime::now_utc(),
    ) {
        Ok(claims) => claims,
        Err(TokenError::Expired) => {
            recorder.bad_token("token_expired", token);
            return Err(unauthorized("session token expired; refresh it"));
        }
        Err(_) => {
            recorder.bad_token("invalid_token", token);
            return Err(unauthorized(
                "not a session token; environment keys work only on the gateway \
                 and the routes sekisho use reads",
            ));
        }
    };
    let (Ok(user_id), Ok(session)) = (claims.sub.parse::<Uuid>(), claims.sid.parse::<Uuid>())
    else {
        recorder.unauthenticated("invalid_token", Actor::anonymous(), None);
        return Err(unauthorized("not a session token"));
    };
    let ended = |actor| {
        recorder.unauthenticated("session_ended", actor, Some(session_credential(session)));
        unauthorized("session ended; sign in again")
    };
    if cache.session_ended(&session) {
        let actor = match state.store().user(&user_id).await {
            Ok(user) => person(&user),
            Err(_) => Actor::anonymous(),
        };
        return Err(ended(actor));
    }
    let user = match state.store().user(&user_id).await {
        Ok(user) => user,
        Err(StoreError::NotFound) => return Err(ended(Actor::anonymous())),
        Err(e) => return Err(e.into()),
    };
    // Disabling ends sessions; the cache may not know yet.
    if user.disabled_at.is_some() {
        recorder.unauthenticated(
            "user_disabled",
            person(&user),
            Some(session_credential(session)),
        );
        return Err(unauthorized("session ended; sign in again"));
    }
    let admin = is_admin(user.admin, &user.access(), state.admin_groups());
    Ok(Caller {
        user,
        session,
        admin,
    })
}

/// Whether what let `caller` in still holds, for an answer that takes long:
/// their session goes on, they aren't disabled, and who was an admin is one.
pub(crate) async fn still_stands(state: &AppState, caller: &Caller) -> Result<bool, StoreError> {
    if state.cache().session_ended(&caller.session) {
        return Ok(false);
    }
    let user = match state.store().user(&caller.user.id).await {
        Ok(user) => user,
        Err(StoreError::NotFound) => return Ok(false),
        Err(e) => return Err(e),
    };
    let admin = is_admin(user.admin, &user.access(), state.admin_groups());
    Ok(user.disabled_at.is_none() && (admin || !caller.admin))
}

/// Runs the handler for a signed-in person, and records what it refuses.
async fn handle(recorder: Recorder, caller: Caller, mut req: Request, next: Next) -> Response {
    let (actor, credential) = (person(&caller.user), session_credential(caller.session));
    req.extensions_mut().insert(caller);
    let response = next.run(req).await;
    if let Some(reason) = refused_for(&response) {
        recorder.denied(reason, actor, credential);
    }
    response
}

/// Any signed-in person.
pub async fn require_user(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let recorder = Recorder::new(&state, &req, "api");
    match caller(&state, req.headers(), &recorder).await {
        Ok(caller) => handle(recorder, caller, req, next).await,
        Err(e) => e.into_response(),
    }
}

/// Who calls a route machines read (D198): a signed-in person, or an
/// environment key, which reads only its own environment.
#[derive(Clone, Debug)]
pub enum Principal {
    Person(Box<Caller>),
    Key {
        id: EnvKeyId,
        environment: EnvName,
        /// The user the key belongs to.
        owner: Uuid,
    },
}

/// The active key a request's `sek_` token names, or why not. The key is
/// read from the database on every request, as people are, so a key made
/// a moment ago works and a revoked one stops at once; its owner must
/// still be enabled and allowed to use its environment (`Invalid`
/// otherwise). A wrong secret and an unknown key get the same answer.
async fn key_caller(
    state: &AppState,
    token: &str,
    recorder: &Recorder,
) -> Result<Option<EnvKey>, ApiError> {
    let Some((id, secret)) = parse_token(token) else {
        return Ok(None);
    };
    let found = state.store().find_key(&id).await?;
    // The ID is recorded only for a key that exists: any other is the
    // sender's own words.
    let known = found.is_some().then(|| key_credential(&id));
    let Some((key, _)) = found.filter(|(_, sha)| verify_secret(&secret, sha)) else {
        recorder.unauthenticated("unknown_key", Actor::anonymous(), known);
        return Err(unauthorized("unknown key"));
    };
    let refused = match key.state(OffsetDateTime::now_utc()) {
        KeyState::Active => None,
        KeyState::Revoked => Some(("revoked", "this key was revoked")),
        KeyState::Expired => Some(("expired", "this key has expired")),
        KeyState::Suspended => Some(("suspended", "this key is suspended")),
        KeyState::Invalid => Some(("invalid", "this key's owner may not use its environment")),
    };
    // An agent's key works only while the person who made it may still run
    // the agent there (D336), as on the gateway.
    let refused = match refused {
        None if !creator_standing(state, &key).await? => Some((
            "invalid",
            "this key's owner, or the person who made it, may not use its environment",
        )),
        refused => refused,
    };
    if let Some((reason, message)) = refused {
        let actor = key_actor(state, &key).await;
        let environment = state
            .cache()
            .environment(&key.environment)
            .map(|env| EnvRef {
                id: env.id,
                name: key.environment.to_string(),
            });
        recorder.record(
            "auth.refused",
            reason,
            actor,
            Some(key_credential(&key.id)),
            environment,
            None,
        );
        return Err(unauthorized(message));
    }
    Ok(Some(key))
}

/// Whether the key's creator still stands behind it (D336): `true` for a
/// person's own key; for an agent's, the person who made it must exist, be a
/// person, may use the environment and hold Run on the agent, an admin
/// included ([`creator_keeps_key`], the judgment the hooks make). Anything
/// missing or unreadable as such is `false`.
pub(crate) async fn creator_standing(state: &AppState, key: &EnvKey) -> Result<bool, ApiError> {
    let store = state.store();
    let Some(owner) = found(store.user(&key.owner).await)? else {
        return Ok(false);
    };
    if !owner.agent {
        // Only agents' keys have a creator.
        return Ok(key.creator.is_none());
    }
    let Some(creator) = key.creator else {
        return Ok(false);
    };
    let Some(creator) = found(store.user(&creator).await)? else {
        return Ok(false);
    };
    let Ok(name) = AgentName::parse(&owner.name) else {
        return Ok(false);
    };
    let Some(grants) = found(store.agent_grants(&name).await)? else {
        return Ok(false);
    };
    let Some(environment) = found(store.get_environment(&key.environment).await)? else {
        return Ok(false);
    };
    Ok(creator_keeps_key(
        &grants,
        creator.id,
        creator.agent,
        &creator.access(),
        creator.admin,
        state.admin_groups(),
        &environment.spec.access_groups,
    ))
}

/// A read's value, or `None` when there was nothing to read.
fn found<T>(read: Result<T, StoreError>) -> Result<Option<T>, ApiError> {
    match read {
        Ok(value) => Ok(Some(value)),
        Err(StoreError::NotFound) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// A signed-in person or an active environment key.
pub async fn require_person_or_key(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Response {
    let recorder = Recorder::new(&state, &req, "api");
    let found = match bearer(req.headers()).map(|token| key_caller(&state, token, &recorder)) {
        Some(found) => found.await,
        None => Ok(None),
    };
    let key = match found {
        Ok(Some(key)) => key,
        Ok(None) => {
            return match caller(&state, req.headers(), &recorder).await {
                Ok(caller) => {
                    req.extensions_mut()
                        .insert(Principal::Person(Box::new(caller.clone())));
                    handle(recorder, caller, req, next).await
                }
                Err(e) => e.into_response(),
            };
        }
        Err(e) => return e.into_response(),
    };
    req.extensions_mut().insert(Principal::Key {
        id: key.id.clone(),
        environment: key.environment.clone(),
        owner: key.owner,
    });
    let response = next.run(req).await;
    if let Some(reason) = refused_for(&response) {
        let actor = key_actor(&state, &key).await;
        recorder.denied(reason, actor, key_credential(&key.id));
    }
    response
}

/// An admin.
pub async fn require_admin(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let recorder = Recorder::new(&state, &req, "api");
    match caller(&state, req.headers(), &recorder).await {
        Ok(caller) if caller.admin => handle(recorder, caller, req, next).await,
        Ok(caller) => {
            recorder.denied(
                "not_admin",
                person(&caller.user),
                session_credential(caller.session),
            );
            ApiError::Forbidden.into_response()
        }
        Err(e) => e.into_response(),
    }
}

/// A gateway agent, by the gateway token.
pub async fn require_gateway(State(state): State<AppState>, req: Request, next: Next) -> Response {
    match bearer(req.headers()) {
        Some(token) if verify_secret(token, state.gateway_sha256()) => next.run(req).await,
        presented => {
            let recorder = Recorder::new(&state, &req, "internal");
            match presented {
                Some(_) => recorder.unauthenticated("invalid_token", Actor::anonymous(), None),
                None => recorder.not_a_bearer(req.headers()),
            }
            unauthorized("missing or wrong bearer token").into_response()
        }
    }
}
