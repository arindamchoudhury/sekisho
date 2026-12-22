//! Turning an `Authorization` value into a key or a session, the same way in
//! every hook.
//!
//! A `Bearer sek_…` token is an environment key, checked against the cache.
//! A `Bearer` JWT is a session token: its signature is checked against
//! Sekisho's published keys before anything else, so a forged token never
//! costs a database read; then its session must not have ended and its user
//! must be enabled. Which session tokens a route takes is its [`Accept`].
//!
//! A token whose signature was checked is remembered (D343), so the second
//! check of a model call, and every later call with the same token, skips the
//! signature. Only that is remembered: the session and the user are checked
//! on every request.

use std::cell::RefCell;

use sekisho_core::audit::{Credential, CredentialKind};
use sekisho_core::delegated_token::{self, DelegatedClaims};
use sekisho_core::keys::{KeyState, effective_state, hash_secret, parse_token, verify_secret};
use sekisho_core::names::EnvName;
use sekisho_core::session_token::{
    AUDIENCE, SessionClaims, TokenError, looks_like_jwt, unverified_kid, verify,
    verify_for_resource,
};
use sekisho_store::Store;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::cache::{AuthCache, CachedKey, CachedUser};

/// The session tokens a route takes. Every route takes environment keys too.
#[derive(Clone, Copy, Debug)]
pub enum Accept<'a> {
    /// Tokens for Sekisho itself.
    Sekisho,
    /// Only tokens bound to this resource.
    Resource(&'a str),
}

/// Whether a route takes a delegated token (D342). Only the model and MCP
/// routes do; on any other it is refused as a token that is not valid there,
/// as every other verifier refuses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delegation {
    Accepted,
    Refused,
}

/// Who a request comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Authenticated {
    /// An environment key, and the person who owns it.
    Key {
        key: CachedKey,
        owner: CachedUser,
    },
    /// A signed-in person's session.
    Session {
        user: CachedUser,
        session: Uuid,
    },
    /// A person acting as an agent (D342): the agent is who the request is
    /// for and who is charged; the person and their session are why it may
    /// happen. Only for the environment the token names.
    Delegated {
        agent: CachedUser,
        person: CachedUser,
        session: Uuid,
        environment: EnvName,
        /// The token's `jti`, to tie each use to the issue in the audit trail.
        jti: String,
    },
    Refused(Refusal),
}

/// Why a credential was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Neither a `sek_` key nor a session token.
    Malformed,
    /// A well-formed key that is unknown or whose secret is wrong: the two
    /// look the same, so a wrong secret reveals nothing.
    UnknownKey,
    /// A session token that fails its checks.
    InvalidToken,
    TokenExpired,
    /// The session ended, or its user is disabled or unknown.
    SessionEnded,
    /// The database couldn't be read for a user the cache doesn't have yet.
    Unavailable,
}

impl Refusal {
    /// The `reason` hooks answer with.
    pub fn reason(self) -> &'static str {
        match self {
            Refusal::Malformed => "unauthorized",
            Refusal::UnknownKey => "unknown_key",
            Refusal::InvalidToken => "invalid_token",
            Refusal::TokenExpired => "token_expired",
            Refusal::SessionEnded => "session_ended",
            Refusal::Unavailable => "unavailable",
        }
    }
}

/// The token of an `Authorization` value (`Bearer <token>`, any case of
/// `Bearer`).
fn bearer(authorization: Option<&str>) -> Option<&str> {
    authorization
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token)
}

/// Who an `Authorization` header value names, at `now`.
pub async fn authenticate(
    cache: &AuthCache,
    store: &Store,
    authorization: Option<&str>,
    now: OffsetDateTime,
    accept: Accept<'_>,
    delegation: Delegation,
) -> Authenticated {
    let Some(token) = bearer(authorization) else {
        return Authenticated::Refused(Refusal::Malformed);
    };
    if let Some((id, secret)) = parse_token(token) {
        let Some(key) = cache
            .key(&id)
            .filter(|key| verify_secret(&secret, &key.secret_sha256))
        else {
            return Authenticated::Refused(Refusal::UnknownKey);
        };
        return match cache.user_or_load(store, &key.owner).await {
            Ok(Some(owner)) => Authenticated::Key { key, owner },
            Ok(None) => Authenticated::Refused(Refusal::UnknownKey),
            Err(error) => {
                tracing::warn!(%error, "reading a key's owner failed");
                Authenticated::Refused(Refusal::Unavailable)
            }
        };
    }
    if !looks_like_jwt(token) {
        return Authenticated::Refused(Refusal::Malformed);
    }
    if delegated_token::is_delegated(token) {
        return match delegation {
            Delegation::Accepted => delegated(cache, store, token, now).await,
            Delegation::Refused => Authenticated::Refused(Refusal::InvalidToken),
        };
    }
    let claims = match session_claims(cache, token, now, accept) {
        Ok(claims) => claims,
        Err(TokenError::Expired) => return Authenticated::Refused(Refusal::TokenExpired),
        Err(_) => return Authenticated::Refused(Refusal::InvalidToken),
    };
    let (Ok(user), Ok(session)) = (Uuid::parse_str(&claims.sub), Uuid::parse_str(&claims.sid))
    else {
        return Authenticated::Refused(Refusal::InvalidToken);
    };
    if cache.session_ended(&session) {
        return Authenticated::Refused(Refusal::SessionEnded);
    }
    match cache.user_or_load(store, &user).await {
        Ok(Some(user)) if !user.access.disabled => Authenticated::Session { user, session },
        Ok(_) => Authenticated::Refused(Refusal::SessionEnded),
        Err(error) => {
            tracing::warn!(%error, "reading a session's user failed");
            Authenticated::Refused(Refusal::Unavailable)
        }
    }
}

/// What a refused credential still shows about who sent it, for the record
/// of the refusal (D357). Only what Sekisho vouches for is an identity: a key
/// it issued, or the claims of a token whose signature was checked. Of any
/// other token only the `kid` is kept, and it names nobody.
#[derive(Debug, Default)]
pub(crate) struct Presented {
    /// The user a verified token is for.
    pub user: Option<Uuid>,
    /// The person acting, in a delegated token.
    pub on_behalf_of: Option<Uuid>,
    /// The key or token, by its public ID.
    pub credential: Option<Credential>,
    pub kid: Option<String>,
}

/// What `authorization`, which [`authenticate`] refused as `refused` with the
/// same `accept`, shows.
pub(crate) fn presented(
    cache: &AuthCache,
    authorization: Option<&str>,
    refused: Refusal,
    now: OffsetDateTime,
    accept: Accept<'_>,
) -> Presented {
    let mut shown = Presented::default();
    let Some(token) = bearer(authorization) else {
        return shown;
    };
    match refused {
        // A wrong secret for a key Sekisho has. An ID it never issued is the
        // sender's own words: kept, it would make each guess its own record.
        Refusal::UnknownKey => {
            shown.credential = parse_token(token)
                .filter(|(id, _)| cache.key(id).is_some())
                .map(|(id, _)| Credential {
                    kind: CredentialKind::Key,
                    id: id.to_string(),
                });
        }
        // The token verified before its session or user was found wanting.
        Refusal::SessionEnded if delegated_token::is_delegated(token) => {
            if let Ok(claims) = delegated_claims(cache, token, now) {
                shown.user = Uuid::parse_str(&claims.sub).ok();
                shown.on_behalf_of = Uuid::parse_str(&claims.act.sub).ok();
                shown.credential = Some(Credential {
                    kind: CredentialKind::Delegated,
                    id: claims.jti,
                });
            }
        }
        Refusal::SessionEnded => {
            if let Ok(claims) = session_claims(cache, token, now, accept) {
                shown.user = Uuid::parse_str(&claims.sub).ok();
                shown.credential = Some(Credential {
                    kind: CredentialKind::Session,
                    id: claims.sid,
                });
            }
        }
        Refusal::InvalidToken | Refusal::TokenExpired => {
            shown.kid = unverified_kid(token);
        }
        Refusal::Malformed | Refusal::Unavailable => {}
    }
    shown
}

/// The claims of a session token that `accept` takes: from the cache of
/// tokens already checked, if the token's audience is the one `accept` wants,
/// or by checking its signature and claims in full, and remembering a token
/// that passes.
fn session_claims(
    cache: &AuthCache,
    token: &str,
    now: OffsetDateTime,
    accept: Accept<'_>,
) -> Result<SessionClaims, TokenError> {
    let wanted = match accept {
        Accept::Sekisho => AUDIENCE,
        Accept::Resource(resource) => resource,
    };
    let digest = hash_secret(token);
    // A token checked for one audience says so in its `aud`: it can't serve
    // another.
    if let Some(claims) = cache
        .verified_token(digest, now)
        .filter(|claims| claims.aud == wanted)
    {
        return Ok(claims);
    }
    cache.count_token_verification();
    // The key the signature is checked with, to remember it.
    let used = RefCell::new(None);
    let key = |kid: &str| {
        let key = cache.public_key(kid);
        if key.is_some() {
            *used.borrow_mut() = Some(kid.to_owned());
        }
        key
    };
    let claims = match accept {
        Accept::Sekisho => verify(token, key, cache.issuer(), now),
        Accept::Resource(resource) => {
            verify_for_resource(token, key, cache.issuer(), resource, now)
        }
    }?;
    if let Some(kid) = used.take() {
        cache.remember_token(digest, &kid, claims.clone(), now);
    }
    Ok(claims)
}

/// Why the key may not be used at `now` by its own state, if it may not.
/// Its owner's access is checked separately.
pub(crate) fn refusal(key: &CachedKey, now: OffsetDateTime) -> Option<&'static str> {
    match effective_state(
        key.revoked.then_some(now),
        key.suspended,
        key.expires_at,
        now,
    ) {
        KeyState::Active => None,
        KeyState::Invalid => Some("invalid"),
        KeyState::Revoked => Some("revoked"),
        KeyState::Expired => Some("expired"),
        KeyState::Suspended => Some("suspended"),
    }
}

/// A delegated token (D342): the signature and claims first, from the cache
/// of tokens already checked if it was; then, on every request, that the
/// person's session still lives and they are enabled, and that the agent is
/// there. Whether the person still holds Run, and who may use the
/// environment, is the route's to ask ([`AuthCache::delegation_refusal`]),
/// since it also knows the environment.
async fn delegated(
    cache: &AuthCache,
    store: &Store,
    token: &str,
    now: OffsetDateTime,
) -> Authenticated {
    let claims = match delegated_claims(cache, token, now) {
        Ok(claims) => claims,
        Err(TokenError::Expired) => return Authenticated::Refused(Refusal::TokenExpired),
        Err(_) => return Authenticated::Refused(Refusal::InvalidToken),
    };
    let (Ok(agent), Ok(person), Ok(session), Ok(environment)) = (
        Uuid::parse_str(&claims.sub),
        Uuid::parse_str(&claims.act.sub),
        Uuid::parse_str(&claims.sid),
        EnvName::parse(&claims.env),
    ) else {
        return Authenticated::Refused(Refusal::InvalidToken);
    };
    if cache.session_ended(&session) {
        return Authenticated::Refused(Refusal::SessionEnded);
    }
    let (person, agent) = match (
        cache.user_or_load(store, &person).await,
        cache.user_or_load(store, &agent).await,
    ) {
        (Ok(person), Ok(agent)) => (person, agent),
        (Err(error), _) | (_, Err(error)) => {
            tracing::warn!(%error, "reading a delegated token's parties failed");
            return Authenticated::Refused(Refusal::Unavailable);
        }
    };
    match (person, agent) {
        // A disabled person's sessions have ended; the cache may not know yet.
        (Some(person), _) if person.access.disabled => {
            Authenticated::Refused(Refusal::SessionEnded)
        }
        (Some(person), Some(agent)) => Authenticated::Delegated {
            agent,
            person,
            session,
            environment,
            jti: claims.jti,
        },
        // A person who isn't there ended their session; an agent that isn't
        // is refused as any request for it is, by the route.
        (None, _) => Authenticated::Refused(Refusal::SessionEnded),
        (Some(_), None) => Authenticated::Refused(Refusal::InvalidToken),
    }
}

/// The claims of a delegated token: from the cache of tokens already
/// checked, or by checking its signature and claims in full (and remembering
/// a token that passes, never past its `exp`).
fn delegated_claims(
    cache: &AuthCache,
    token: &str,
    now: OffsetDateTime,
) -> Result<DelegatedClaims, TokenError> {
    let digest = hash_secret(token);
    if let Some(claims) = cache.verified_delegated(digest, now) {
        return Ok(claims);
    }
    cache.count_token_verification();
    let used = RefCell::new(None);
    let key = |kid: &str| {
        let key = cache.public_key(kid);
        if key.is_some() {
            *used.borrow_mut() = Some(kid.to_owned());
        }
        key
    };
    // The session's end is checked live on every request, not here.
    let claims =
        delegated_token::verify(token, key, cache.issuer(), cache.gateway_url(), now, None)?;
    if let Some(kid) = used.take() {
        cache.remember_delegated(digest, &kid, claims.clone(), now);
    }
    Ok(claims)
}
