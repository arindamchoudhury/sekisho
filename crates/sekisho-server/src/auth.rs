//! Who is calling: people by their session tokens for the API, environment
//! keys on the routes machines read, gateway agents by the gateway token.
//!
//! A session token is checked against the published signing keys, its
//! session must not have ended, and the person is read from the database on
//! every request, so disabling them or changing their admin mark applies at
//! once. Admins are the people marked as one and the members of
//! `SEKISHO_ADMIN_GROUPS`.

use axum::extract::{Request, State};
use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use sekisho_core::access::is_admin;
use sekisho_core::agents::creator_keeps_key;
use sekisho_core::keys::{EnvKeyId, KeyState, parse_token, verify_secret};
use sekisho_core::names::{AgentName, EnvName};
use sekisho_core::session_token::{TokenError, verify};
use sekisho_store::{EnvKey, StoreError, User};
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
async fn caller(state: &AppState, headers: &HeaderMap) -> Result<Caller, ApiError> {
    let Some(token) = bearer(headers) else {
        return Err(unauthorized(
            "sign in: send your session token as a bearer token",
        ));
    };
    if verify_secret(token, state.bootstrap_sha256()) {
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
            return Err(unauthorized("session token expired; refresh it"));
        }
        Err(_) => {
            return Err(unauthorized(
                "not a session token; environment keys work only on the gateway \
                 and the routes sekisho use reads",
            ));
        }
    };
    let (Ok(user_id), Ok(session)) = (claims.sub.parse::<Uuid>(), claims.sid.parse::<Uuid>())
    else {
        return Err(unauthorized("not a session token"));
    };
    if cache.session_ended(&session) {
        return Err(unauthorized("session ended; sign in again"));
    }
    let user = match state.store().user(&user_id).await {
        Ok(user) => user,
        Err(StoreError::NotFound) => return Err(unauthorized("session ended; sign in again")),
        Err(e) => return Err(e.into()),
    };
    // Disabling ends sessions; the cache may not know yet.
    if user.disabled_at.is_some() {
        return Err(unauthorized("session ended; sign in again"));
    }
    let admin = is_admin(user.admin, &user.access(), state.admin_groups());
    Ok(Caller {
        user,
        session,
        admin,
    })
}

/// Any signed-in person.
pub async fn require_user(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    match caller(&state, req.headers()).await {
        Ok(caller) => {
            req.extensions_mut().insert(caller);
            next.run(req).await
        }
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
async fn key_caller(state: &AppState, token: &str) -> Result<Option<Principal>, ApiError> {
    let Some((id, secret)) = parse_token(token) else {
        return Ok(None);
    };
    let Some((key, _)) = state
        .store()
        .find_key(&id)
        .await?
        .filter(|(_, sha)| verify_secret(&secret, sha))
    else {
        return Err(unauthorized("unknown key"));
    };
    let message = match key.state(OffsetDateTime::now_utc()) {
        KeyState::Active => None,
        KeyState::Revoked => Some("this key was revoked"),
        KeyState::Expired => Some("this key has expired"),
        KeyState::Suspended => Some("this key is suspended"),
        KeyState::Invalid => Some("this key's owner may not use its environment"),
    };
    if let Some(message) = message {
        return Err(unauthorized(message));
    }
    // An agent's key works only while the person who made it may still run
    // the agent there (D336), as on the gateway.
    if !creator_standing(state, &key).await? {
        return Err(unauthorized(
            "this key's owner, or the person who made it, may not use its environment",
        ));
    }
    Ok(Some(Principal::Key {
        id: key.id,
        environment: key.environment,
        owner: key.owner,
    }))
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
    let principal = match bearer(req.headers()).map(|token| key_caller(&state, token)) {
        Some(found) => match found.await {
            Ok(Some(key)) => Ok(key),
            Ok(None) => caller(&state, req.headers())
                .await
                .map(|c| Principal::Person(Box::new(c))),
            Err(e) => Err(e),
        },
        None => caller(&state, req.headers())
            .await
            .map(|c| Principal::Person(Box::new(c))),
    };
    match principal {
        Ok(principal) => {
            req.extensions_mut().insert(principal);
            next.run(req).await
        }
        Err(e) => e.into_response(),
    }
}

/// An admin.
pub async fn require_admin(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Response {
    match caller(&state, req.headers()).await {
        Ok(caller) if caller.admin => {
            req.extensions_mut().insert(caller);
            next.run(req).await
        }
        Ok(_) => ApiError::Forbidden.into_response(),
        Err(e) => e.into_response(),
    }
}

/// A gateway agent, by the gateway token.
pub async fn require_gateway(State(state): State<AppState>, req: Request, next: Next) -> Response {
    match bearer(req.headers()) {
        Some(token) if verify_secret(token, state.gateway_sha256()) => next.run(req).await,
        _ => unauthorized("missing or wrong bearer token").into_response(),
    }
}
