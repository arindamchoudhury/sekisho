//! The CLI's token exchange (RFC 8693, D281) at `POST /oauth/token`:
//! `sekisho mcp` shows the CLI's access token and gets one for a single MCP
//! endpoint, of the same session and expiring no later.
//!
//! It is not Task 9's private exchange (`/oauth/exchange` on the services
//! listener), and neither takes the other's tokens. Nothing is stored or
//! rotated, and Dex isn't asked, so any number of bridges can exchange at
//! once. The new token works while the session does: ending it ends them.
//!
//! `sekisho-cli` is a public client, so a stolen access token could be
//! exchanged (RFC 8693 section 2.1). The result is always narrower and never
//! lasts longer, so that gains a thief nothing.

use axum::http::StatusCode;
use axum::response::Response;
use sekisho_core::routes::parse_mcp_resource;
use sekisho_core::session_token::{SessionClaims, issue, verify};
use sekisho_store::StoreError;
use serde_json::json;
use uuid::Uuid;

use crate::AuthState;
use crate::clients::CLI;
use crate::consent::may_use;
use crate::oauth::Params;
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
pub(crate) async fn redeem(state: &AuthState, params: &Params) -> Response {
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
    let resource = match params.resource() {
        Ok(Some(resource)) => resource,
        Ok(None) => return invalid_request("resource is missing: name one MCP endpoint"),
        Err(()) => return not_this_target(),
    };
    let Some(env) = parse_mcp_resource(state.cache.gateway_url(), resource) else {
        return not_this_target();
    };

    let now = state.now();
    // Only the CLI's own token for Sekisho: not an endpoint's, a caller
    // token, a subject token or another client's.
    let claims = match verify(
        subject,
        |kid| state.cache.public_key(kid),
        &state.issuer(),
        now,
    ) {
        Ok(claims) if claims.client_id == CLI => claims,
        _ => return unusable(),
    };
    let (Ok(user), Ok(session)) = (claims.sub.parse::<Uuid>(), claims.sid.parse::<Uuid>()) else {
        return unusable();
    };
    // As the store has them now, not the hooks' cache.
    match state.store.session_live(&session, &user, now).await {
        Ok(true) => {}
        Ok(false) => return unusable(),
        Err(e) => return server_error(&e),
    }
    match state.store.user(&user).await {
        Ok(person) if person.disabled_at.is_none() => {}
        Ok(_) | Err(StoreError::NotFound) => return unusable(),
        Err(e) => return server_error(&e),
    }
    match may_use(&state.store, user, &env).await {
        Ok(true) => {}
        Ok(false) => return not_this_target(),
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
