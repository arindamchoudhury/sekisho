//! The CLI's token exchange (RFC 8693, D281) at `POST /oauth/token`: for one
//! MCP endpoint, `sekisho mcp` shows the CLI's access token and gets one for
//! it, of the same session and expiring no later; and, with `agent` and
//! `environment` (D342), a person who holds Run on an agent gets a delegated
//! token to work as it.
//!
//! It is not Task 9's private exchange (`/oauth/exchange` on the services
//! listener), and neither takes the other's tokens. Nothing is stored or
//! rotated, and Dex isn't asked, so any number of bridges can exchange at
//! once. The new token works while the session does: ending it ends them.
//!
//! `sekisho-cli` is a public client, so a stolen access token could be
//! exchanged (RFC 8693 section 2.1). An endpoint token is narrower than what
//! the thief holds and never lasts longer. A delegated token is not narrower
//! in every way: it spends the agent's budgets, not the person's, so a thief
//! who holds Run on an agent can work as it even when the person's own
//! budget is used up. It reaches nothing the agent doesn't, lasts at most an
//! hour and never past the session, and each issue and each use is audited
//! with the person's name and the token's `jti`.

use axum::http::StatusCode;
use axum::response::Response;
use sekisho_core::audit::{Actor, Credential, CredentialKind, EnvRef, Outcome};
use sekisho_core::delegated_token::{DelegatedClaims, issue as issue_delegated};
use sekisho_core::names::{AgentName, EnvName};
use sekisho_core::routes::parse_mcp_resource;
use sekisho_core::session_token::{SessionClaims, TokenError, issue, verify};
use sekisho_hooks::cache::{CachedEnvironment, CachedUser};
use sekisho_store::StoreError;
use serde_json::json;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use crate::AuthState;
use crate::clients::CLI;
use crate::consent::may_use;
use crate::oauth::Params;
use crate::refusals::{EXCHANGE_REFUSED, Refusals};
use crate::tokens::{invalid_request, no_store, oauth_error, server_error, signing_key};

pub const TOKEN_EXCHANGE: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
const ACCESS_TOKEN: &str = "urn:ietf:params:oauth:token-type:access_token";

/// RFC 8693 section 2.2.2: a subject token that is invalid or refused by
/// policy is `invalid_request`. The CLI reads it as "sign in again".
fn unusable() -> Response {
    invalid_request("the subject token can't be used: sign in again")
}

/// One environment the person can't use, or that doesn't exist: the two
/// answer alike, so the answer tells nobody which environments exist.
fn not_this_target() -> Response {
    oauth_error(
        StatusCode::BAD_REQUEST,
        "invalid_target",
        Some("the resource isn't an MCP endpoint you can use"),
    )
}

/// The exchange, once the client is known to be the CLI.
pub(crate) async fn redeem(
    state: &AuthState,
    refusals: &Refusals<'_>,
    params: &Params,
) -> Response {
    if params.get("subject_token_type") != Some(ACCESS_TOKEN) {
        return invalid_request("subject_token_type must be an access token");
    }
    let Some(subject) = params.get("subject_token") else {
        return invalid_request("subject_token is missing");
    };
    if params
        .get("requested_token_type")
        .is_some_and(|t| t != ACCESS_TOKEN)
    {
        return invalid_request("only an access token can be requested");
    }
    if params.get("audience").is_some() {
        return invalid_request("name the MCP endpoint as resource, not audience");
    }
    if params.get("actor_token").is_some() || params.get("actor_token_type").is_some() {
        return invalid_request("an actor token isn't accepted");
    }
    if params.get("scope").is_some() {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_scope",
            Some("the exchanged token has no scopes"),
        );
    }
    // `agent` and `environment` ask for a delegated token (D342): a person
    // works as an agent. Everything else here asks for one MCP endpoint's.
    if params.get("agent").is_some() || params.get("environment").is_some() {
        return redeem_delegated(state, refusals, params, subject).await;
    }
    let resource = match params.resource() {
        Ok(Some(resource)) => resource,
        Ok(None) => return invalid_request("resource is missing: name one MCP endpoint"),
        Err(()) => return no_such_endpoint(refusals).await,
    };
    let Some(env) = parse_mcp_resource(state.cache.gateway_url(), resource) else {
        return no_such_endpoint(refusals).await;
    };

    let now = state.now();
    let (claims, user, session) = match live_subject(state, refusals, subject, now).await {
        Ok(live) => live,
        Err(refused) => return *refused,
    };
    match may_use(&state.store, user, &env).await {
        Ok(true) => {}
        Ok(false) => {
            refusals
                .record(EXCHANGE_REFUSED, "no_access", Some(user), Some(session))
                .await;
            return not_this_target();
        }
        Err(e) => return server_error(&e),
    }

    let key = match signing_key(state, now).await {
        Ok(key) => key,
        Err(no_key) => return no_key.answer(),
    };
    let exchanged = SessionClaims {
        iss: claims.iss,
        sub: claims.sub,
        aud: resource.to_owned(),
        sid: claims.sid,
        client_id: claims.client_id,
        iat: now.unix_timestamp(),
        exp: claims.exp,
    };
    no_store(
        StatusCode::OK,
        json!({
            "access_token": issue(&key, &exchanged),
            "issued_token_type": ACCESS_TOKEN,
            "token_type": "Bearer",
            "expires_in": claims.exp - now.unix_timestamp(),
        }),
    )
}

/// A refusal of what was asked for, before the subject token is read: the
/// record names nobody.
async fn no_such_endpoint(refusals: &Refusals<'_>) -> Response {
    refusals
        .record(EXCHANGE_REFUSED, "invalid_target", None, None)
        .await;
    not_this_target()
}

/// The CLI's own session token for Sekisho, still good: not an endpoint's, a
/// delegated, a caller or a subject token, nor another client's; its session
/// open and its person enabled, as the store has them now rather than the
/// hooks' cache. Gives the claims, the person, and the session.
async fn live_subject(
    state: &AuthState,
    refusals: &Refusals<'_>,
    subject: &str,
    now: OffsetDateTime,
) -> Result<(SessionClaims, Uuid, Uuid), Box<Response>> {
    let claims = match verify(
        subject,
        |kid| state.cache.public_key(kid),
        &state.issuer(),
        now,
    ) {
        Ok(claims) => claims,
        Err(error) => {
            let reason = match error {
                TokenError::Expired => "token_expired",
                _ => "invalid_token",
            };
            refusals.record(EXCHANGE_REFUSED, reason, None, None).await;
            return Err(Box::new(unusable()));
        }
    };
    let (Ok(user), Ok(session)) = (claims.sub.parse::<Uuid>(), claims.sid.parse::<Uuid>()) else {
        refusals
            .record(EXCHANGE_REFUSED, "invalid_token", None, None)
            .await;
        return Err(Box::new(unusable()));
    };
    let refused = async |reason: &'static str| {
        refusals
            .record(EXCHANGE_REFUSED, reason, Some(user), Some(session))
            .await;
    };
    if claims.client_id != CLI {
        refused("invalid_token").await;
        return Err(Box::new(unusable()));
    }
    match state.store.session_live(&session, &user, now).await {
        Ok(true) => {}
        Ok(false) => {
            refused("session_ended").await;
            return Err(Box::new(unusable()));
        }
        Err(e) => return Err(Box::new(server_error(&e))),
    }
    match state.store.user(&user).await {
        Ok(person) if person.disabled_at.is_none() => {}
        Ok(_) | Err(StoreError::NotFound) => {
            refused("user_disabled").await;
            return Err(Box::new(unusable()));
        }
        Err(e) => return Err(Box::new(server_error(&e))),
    }
    Ok((claims, user, session))
}

/// Every reason a person may not act as an agent in an environment answers
/// alike, and the same as for an agent that doesn't exist: a person with no
/// Run on it, one with only Call, a disabled agent, an environment either may
/// not use or that isn't there.
fn not_this_agent() -> Response {
    oauth_error(
        StatusCode::BAD_REQUEST,
        "invalid_target",
        Some(
            "you can't act as that agent in that environment: you need Run on the agent and use of the environment",
        ),
    )
}

/// A delegated token (D342): the person's session token in, and out a token
/// that lets them work as one agent in one environment for up to an hour,
/// never past the token it came from. It names both, so the agent's spend and
/// the person's part are both recorded. The agent's rules apply: the person's
/// wider access is not carried over.
async fn redeem_delegated(
    state: &AuthState,
    refusals: &Refusals<'_>,
    params: &Params,
    subject: &str,
) -> Response {
    if params.get("resource").is_some() {
        return invalid_request("name the agent and environment, not a resource");
    }
    let (Some(agent), Some(environment)) = (params.get("agent"), params.get("environment")) else {
        return invalid_request("name both the agent and the environment");
    };
    let now = state.now();
    let (claims, person, session) = match live_subject(state, refusals, subject, now).await {
        Ok(live) => live,
        Err(refused) => return *refused,
    };
    let refused = async || {
        refusals
            .record(
                EXCHANGE_REFUSED,
                "delegation_refused",
                Some(person),
                Some(session),
            )
            .await;
        not_this_agent()
    };
    let (Ok(name), Ok(env)) = (AgentName::parse(agent), EnvName::parse(environment)) else {
        return refused().await;
    };
    let agent = match state.store.agent(&name).await {
        Ok(agent) => agent,
        Err(StoreError::NotFound) => return refused().await,
        Err(e) => return server_error(&e),
    };
    // The one judgment every route makes on each request: Run on the agent,
    // use of the environment by both, an agent that is not disabled.
    let parties = (
        state.cache.user_or_load(&state.store, &person).await,
        state.cache.user_or_load(&state.store, &agent.id).await,
    );
    let (Some(person_user), Some(agent_user)) = (match parties {
        (Ok(person), Ok(agent)) => (person, agent),
        (Err(e), _) | (_, Err(e)) => return server_error(&e),
    }) else {
        return refused().await;
    };
    let Some(env) = state.cache.environment(&env) else {
        return refused().await;
    };
    if state
        .cache
        .delegation_refusal(&person_user, &agent_user, &env)
        .is_some()
    {
        return refused().await;
    }

    let key = match signing_key(state, now).await {
        Ok(key) => key,
        Err(no_key) => return no_key.answer(),
    };
    // Never past the session token it came from, which never outlives the
    // session.
    let session_ends =
        OffsetDateTime::from_unix_timestamp(claims.exp).unwrap_or(now + time::Duration::HOUR);
    let delegated = DelegatedClaims::new(
        &state.issuer(),
        state.cache.gateway_url(),
        &agent.id.to_string(),
        &person.to_string(),
        &session.to_string(),
        env.name.as_str(),
        now,
        session_ends,
    );
    delegation_issued(state, refusals, &person_user, &agent_user, &env, &delegated);
    no_store(
        StatusCode::OK,
        json!({
            "access_token": issue_delegated(&key, &delegated),
            "issued_token_type": ACCESS_TOKEN,
            "token_type": "Bearer",
            "expires_in": delegated.exp - now.unix_timestamp(),
        }),
    )
}

/// The start of a delegation on the record; each use is
/// `delegated_token.used` at the hooks, with the same `jti`. Never the token.
fn delegation_issued(
    state: &AuthState,
    refusals: &Refusals<'_>,
    person: &CachedUser,
    agent: &CachedUser,
    env: &CachedEnvironment,
    token: &DelegatedClaims,
) {
    let actor = Actor::agent(
        agent.id,
        agent.name.clone(),
        Some((person.id, person.name.clone())),
    );
    let credential = Credential {
        kind: CredentialKind::Delegated,
        id: token.jti.clone(),
    };
    let expires = OffsetDateTime::from_unix_timestamp(token.exp).ok();
    let event = refusals
        .context(actor, Some(credential))
        .event("token.delegated_issued", Outcome::Success, state.now())
        .with_environment(EnvRef {
            id: env.id,
            name: env.name.to_string(),
        })
        .with_details(json!({
            "session": token.sid,
            "expires_at": expires.and_then(|at| at.format(&Rfc3339).ok()),
        }));
    state.audit.submit(event);
}
