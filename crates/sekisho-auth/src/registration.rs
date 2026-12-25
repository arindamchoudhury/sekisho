//! Dynamic client registration (RFC 7591), for MCP clients that support
//! nothing better (D253). Public clients only. Anyone may register, so it is
//! limited in rate, per client address and per replica, and not in total,
//! which anyone could fill.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Mutex;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{Extensions, HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use sekisho_core::client_address::client_address;
use serde_json::{Value, json};
use time::OffsetDateTime;
use tracing::info;

use crate::AuthState;
use crate::cimd::is_name;
use crate::clients::{AUTHORIZATION_CODE, REFRESH_TOKEN, usable_redirect};
use crate::refusals::visitor;
use crate::tokens::{no_store, oauth_error, server_error};

const MAX_BODY: usize = 4 * 1024;
const MAX_REDIRECTS: usize = 10;
/// Per client address: a burst of 80, then one every 10 s.
const ADDRESS: (u32, u32) = (80, 10);
/// Per replica, valid requests only: a burst of 300, then one every 5 s.
const REPLICA: (u32, u32) = (300, 5);
/// Past this many addresses, those with a full allowance are forgotten.
const MAX_ADDRESSES: usize = 10_000;

/// When each allowance is next full: a token bucket kept as one time.
#[derive(Default)]
pub(crate) struct Limits(Mutex<Used>);

#[derive(Default)]
struct Used {
    addresses: HashMap<IpAddr, OffsetDateTime>,
    replica: Option<OffsetDateTime>,
}

/// Takes one from the allowance full at `full`, or says in how many seconds
/// there is one to take.
fn take(
    full: Option<OffsetDateTime>,
    (burst, every): (u32, u32),
    now: OffsetDateTime,
) -> Result<OffsetDateTime, i64> {
    let every = time::Duration::seconds(every.into());
    let next = full.unwrap_or(now).max(now) + every;
    let over = next - now - every * burst;
    if over.is_positive() {
        return Err((over.as_seconds_f64().ceil() as i64).max(1));
    }
    Ok(next)
}

impl Limits {
    fn address(&self, address: IpAddr, now: OffsetDateTime) -> Result<(), i64> {
        let mut used = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if used.addresses.len() >= MAX_ADDRESSES {
            used.addresses.retain(|_, full| *full > now);
        }
        let next = take(used.addresses.get(&address).copied(), ADDRESS, now)?;
        used.addresses.insert(address, next);
        Ok(())
    }

    fn replica(&self, now: OffsetDateTime) -> Result<(), i64> {
        let mut used = self.0.lock().unwrap_or_else(|e| e.into_inner());
        used.replica = Some(take(used.replica, REPLICA, now)?);
        Ok(())
    }
}

fn too_many(seconds: i64) -> Response {
    let mut response = oauth_error(
        StatusCode::TOO_MANY_REQUESTS,
        "temporarily_unavailable",
        Some("too many registrations; try again later"),
    );
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, seconds.into());
    response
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
    let peer = extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |c| c.0.ip());
    let forwarded: Vec<&str> = headers
        .get_all("x-forwarded-for")
        .iter()
        // A line that isn't text ends the search, as any bad value does.
        .map(|v| v.to_str().unwrap_or("?"))
        .collect();
    let address = client_address(peer, &forwarded, &state.mcp.trusted_proxies);
    let now = state.now();
    if let Err(seconds) = state.mcp.limits.address(address, now) {
        return too_many(seconds);
    }
    let (name, redirects) = match metadata(&body) {
        Ok(found) => found,
        Err((error, why)) => return oauth_error(StatusCode::BAD_REQUEST, error, Some(why)),
    };
    // Only now: bad requests never use up everyone's allowance.
    if let Err(seconds) = state.mcp.limits.replica(now) {
        return too_many(seconds);
    }
    let ctx = visitor(&state, &headers, &extensions);
    let id = match state
        .store
        .register_oauth_client(&name, &redirects, now, &ctx)
        .await
    {
        Ok(id) => id,
        Err(e) => return server_error(&e),
    };
    info!(client = %id, %address, "registered an OAuth client");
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
