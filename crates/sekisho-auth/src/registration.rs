//! Dynamic client registration (RFC 7591), for MCP clients that support
//! nothing better (D253). Public clients only. Anyone may register, so it is
//! limited in rate, per client address and per replica, and not in total,
//! which anyone could fill.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{Extensions, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use tracing::info;

use crate::AuthState;
use crate::cimd::is_name;
use crate::clients::{AUTHORIZATION_CODE, REFRESH_TOKEN, usable_redirect};
use crate::limits;
use crate::refusals::visitor;
use crate::tokens::{no_store, oauth_error, server_error};

const MAX_BODY: usize = 4 * 1024;
const MAX_REDIRECTS: usize = 10;

fn too_many(seconds: i64) -> Response {
    let why = "too many registrations; try again later";
    limits::too_many("temporarily_unavailable", why, seconds)
}

/// The name and redirect URIs to keep, or the RFC 7591 error and why.
fn metadata(body: &[u8]) -> Result<(String, Vec<String>), (&'static str, &'static str)> {
    let invalid = |why| ("invalid_client_metadata", why);
    if body.len() > MAX_BODY {
        return Err(invalid("the request is larger than 4 KiB"));
    }
    let body: Value = serde_json::from_slice(body).map_err(|_| invalid("send a JSON object"))?;
    if !body.is_object() {
        return Err(invalid("send a JSON object"));
    }
    let method = body.get("token_endpoint_auth_method");
    if method.is_some_and(|m| m.as_str() != Some("none")) {
        return Err(invalid(
            "only public clients: token_endpoint_auth_method none",
        ));
    }
    let name = match body.get("client_name") {
        None => "Unnamed client",
        Some(name) => name
            .as_str()
            .filter(|n| is_name(n))
            .ok_or_else(|| invalid("client_name needs 1 to 64 visible characters"))?,
    };
    let redirects: Option<Vec<String>> = body["redirect_uris"]
        .as_array()
        .filter(|uris| (1..=MAX_REDIRECTS).contains(&uris.len()))
        .and_then(|uris| {
            uris.iter()
                .map(|u| {
                    u.as_str()
                        .filter(|u| usable_redirect(u).is_some())
                        .map(str::to_owned)
                })
                .collect()
        });
    let redirects = redirects.ok_or((
        "invalid_redirect_uri",
        "give 1 to 10 redirect URIs, each https or http on this computer",
    ))?;
    Ok((name.to_owned(), redirects))
}

/// `POST /oauth/register`.
pub(crate) async fn register(
    State(state): State<AuthState>,
    extensions: Extensions,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    match state.store.mcp_settings().await {
        Ok(settings) if settings.dynamic_registration => {}
        Ok(_) => return StatusCode::NOT_FOUND.into_response(),
        Err(e) => return server_error(&e),
    }
    let ctx = visitor(&state, &headers, &extensions);
    let now = state.now();
    if let Err(seconds) = state.mcp.limits.registration.take(ctx.client_address, now) {
        return too_many(seconds);
    }
    let (name, redirects) = match metadata(&body) {
        Ok(found) => found,
        Err((error, why)) => return oauth_error(StatusCode::BAD_REQUEST, error, Some(why)),
    };
    // Only now: bad requests never use up everyone's allowance.
    if let Err(seconds) = state.mcp.limits.registered.take(now) {
        return too_many(seconds);
    }
    let id = match state
        .store
        .register_oauth_client(&name, &redirects, now, &ctx)
        .await
    {
        Ok(id) => id,
        Err(e) => return server_error(&e),
    };
    info!(client = %id, address = ctx.client_address.map(tracing::field::display), "registered an OAuth client");
    no_store(
        StatusCode::CREATED,
        json!({
            "client_id": id,
            "client_id_issued_at": now.unix_timestamp(),
            "client_name": name,
            "redirect_uris": redirects,
            "grant_types": [AUTHORIZATION_CODE, REFRESH_TOKEN],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
        }),
    )
}
