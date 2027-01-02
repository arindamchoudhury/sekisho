//! The RFC 8628 device flow, for machines without a browser
//! (`sekisho login --device`).
//!
//! The device shows a code; the person types it on Sekisho's device page in
//! any browser, checks the confirmation page (which names the client), and
//! signs in at Dex. RFC 8628 section 5.4's two attacks are closed: the
//! confirmation form refuses a post from another site (its token is in a
//! `SameSite=Strict` cookie), and the sign-in at Dex is bound to the browser
//! that pressed Continue, so a forwarded Dex link approves nothing.

use axum::body::Bytes;
use axum::extract::{RawQuery, State};
use axum::http::{Extensions, HeaderMap, StatusCode, header};
use axum::response::Response;
use sekisho_core::audit::{Actor, AuditContext};
use sekisho_core::keys::{hash_secret, random_secret, verify_secret};
use sekisho_store::{DEVICE_CODE_LIFETIME, Device, DevicePoll, StoreError};
use serde_json::json;
use tracing::{error, info};

use crate::AuthState;
use crate::clients::{self, Client, DEVICE_CODE};
use crate::limits::{retry_after, too_many};
use crate::oauth::{DexAnswer, Params, finish_sign_in, to_dex};
use crate::pages::{self, escape};
use crate::refusals::{ACCESS_REFUSED, AUTH_REFUSED, Refusals, sign_in_failed, visitor};
use crate::tokens::client_of;
use crate::tokens::{
    NotAFailure, form as form_params, invalid_grant, invalid_request, invalid_target, no_store,
    oauth_error, same_resource, server_error, signing_key, tokens,
};

const TITLE: &str = "Sign in a device";
/// What a record calls this flow.
const FLOW: &str = "device";

/// The confirmation form's token against cross-site posts, as a cookie.
fn csrf_cookie(state: &AuthState) -> String {
    pages::cookie_name("sekisho_device", state.https())
}

fn database_failed(e: &StoreError) -> Response {
    error!(error = %e, "the store failed on the device pages");
    pages::error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Something went wrong",
        "Sekisho couldn't finish this step. Try again.",
    )
}

/// The page for a code that is wrong, expired or already used.
fn unknown_code(state: &AuthState) -> Response {
    pages::page(
        StatusCode::BAD_REQUEST,
        "That code didn't work",
        &format!(
            "<p>The code is wrong, has expired, or was already used. Check the code your \
             terminal shows, or start again there.</p>\n<p><a href=\"{}\">Enter a code</a></p>",
            escape(&state.url("/oauth/device"))
        ),
    )
}

/// The pending device of the `user_code` typed, or the page that refuses it.
/// Wrong codes are limited per address (RFC 8628 section 5.1, D404): nobody
/// has signed in yet. Past the limit no code is looked up, since a right one
/// that still worked would tell a guesser so.
async fn typed_device(
    state: &AuthState,
    params: &Params,
    ctx: &AuditContext,
) -> Result<Device, Box<Response>> {
    let now = state.now();
    let limit = &state.mcp.limits.wrong_code;
    limit.take(ctx.client_address, now).map_err(|seconds| {
        let page = pages::error(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many wrong codes",
            "Too many wrong codes came from your network address. Wait a minute, then open the \
             link your terminal shows again.",
        );
        retry_after(page, seconds)
    })?;
    let code = params.get("user_code").unwrap_or("");
    let found = state.store.device_by_user_code(code, now).await;
    if !matches!(found, Ok(None)) {
        limit.give_back(ctx.client_address);
    }
    match found {
        Ok(Some(device)) => Ok(device),
        Ok(None) => {
            sign_in_failed(state, "expired", Some((FLOW, None)), ctx);
            Err(Box::new(unknown_code(state)))
        }
        Err(e) => Err(Box::new(database_failed(&e))),
    }
}

/// `POST /oauth/device_authorization`: a device code for a client with the
/// device grant. Each makes a row, so every request counts against the
/// address's limit (D404).
pub(crate) async fn device_authorization(
    State(state): State<AuthState>,
    headers: HeaderMap,
    extensions: Extensions,
    body: Bytes,
) -> Response {
    let refusals = Refusals::new(&state, &headers, &extensions);
    let limit = &state.mcp.limits.new_device;
    if let Err(seconds) = limit.take(refusals.client_address(), state.now()) {
        let why = "too many device codes asked for from this address; try again later";
        return too_many("temporarily_unavailable", why, seconds);
    }
    let params = match form_params(&headers, &body) {
        Ok(params) => params,
        Err(why) => return invalid_request(&why),
    };
    let client = match client_of(&state, &params).await {
        Ok(client) => client,
        Err(refusal) => {
            refusals.unknown_client(refusal.status()).await;
            return *refusal;
        }
    };
    if !client.allows(DEVICE_CODE) {
        refusals
            .record(ACCESS_REFUSED, "unauthorized_client", None, None)
            .await;
        return oauth_error(StatusCode::BAD_REQUEST, "unauthorized_client", None);
    }
    // Only the CLI has this flow, and its tokens are for no one resource.
    if !same_resource(&params, None) {
        refusals
            .record(ACCESS_REFUSED, "invalid_target", None, None)
            .await;
        return invalid_target();
    }
    let started = match state.store.create_device(&client.id, state.now()).await {
        Ok(started) => started,
        Err(e) => return server_error(&e),
    };
    let verification_uri = state.url("/oauth/device");
    no_store(
        StatusCode::OK,
        json!({
            "device_code": started.device_code,
            "user_code": started.user_code,
            "verification_uri_complete":
                format!("{verification_uri}?user_code={}", started.user_code),
            "verification_uri": verification_uri,
            "expires_in": started.expires_in,
            "interval": started.interval,
        }),
    )
}

/// `GET /oauth/device[?user_code=]`: the form for the code, filled in from
/// the link the terminal showed. Nothing happens until the person submits
/// it and confirms (RFC 8628 section 5.4).
pub(crate) async fn form(State(state): State<AuthState>, RawQuery(query): RawQuery) -> Response {
    let params = Params::parse(query.unwrap_or_default().as_bytes()).ok();
    let typed = params
        .as_ref()
        .and_then(|p| p.get("user_code"))
        .unwrap_or("");
    pages::page(
        StatusCode::OK,
        TITLE,
        &format!(
            "<p>Enter the code your terminal shows.</p>\n\
             <form method=\"post\" action=\"{action}\">\n\
             <p><label for=\"user_code\">Code</label><br>\
             <input id=\"user_code\" name=\"user_code\" value=\"{typed}\" autocomplete=\"off\" \
             autocapitalize=\"characters\" spellcheck=\"false\" required></p>\n\
             <p><button type=\"submit\">Next</button></p>\n</form>",
            action = escape(&state.url("/oauth/device")),
            typed = escape(typed),
        ),
    )
}

/// `POST /oauth/device`: the confirmation page for the typed code, naming
/// the client that asked.
pub(crate) async fn confirmation(
    State(state): State<AuthState>,
    headers: HeaderMap,
    extensions: Extensions,
    body: Bytes,
) -> Response {
    let Ok(params) = form_params(&headers, &body) else {
        return unknown_code(&state);
    };
    let ctx = visitor(&state, &headers, &extensions);
    let device = match typed_device(&state, &params, &ctx).await {
        Ok(device) => device,
        Err(refusal) => return *refusal,
    };
    let client = clients::built_in(&device.client_id)
        .map_or_else(|| "An unregistered application".to_owned(), |c| c.name);
    let token = random_secret();
    let mut response = pages::page(
        StatusCode::OK,
        TITLE,
        &format!(
            "<p><strong>{client}</strong> asks to sign in as you with the code \
             <strong>{code}</strong>.</p>\n\
             <p>Continue only if you started this sign-in yourself, and the code matches the one \
             your terminal shows. Someone who sent you this code is trying to sign in as \
             you.</p>\n\
             <form method=\"post\" action=\"{action}\">\n\
             <input type=\"hidden\" name=\"user_code\" value=\"{code}\">\n\
             <input type=\"hidden\" name=\"csrf\" value=\"{token}\">\n\
             <p><button type=\"submit\" name=\"decision\" value=\"continue\">Continue</button> \
             <button type=\"submit\" name=\"decision\" value=\"deny\">Deny</button></p>\n</form>",
            client = escape(&client),
            code = escape(&device.user_code),
            action = escape(&state.url("/oauth/device/confirm")),
            token = escape(&token),
        ),
    );
    // Strict: a post from any other site comes without it.
    response.headers_mut().append(
        header::SET_COOKIE,
        pages::set_cookie(
            &csrf_cookie(&state),
            &token,
            "Strict",
            DEVICE_CODE_LIFETIME.whole_seconds(),
            state.https(),
        ),
    );
    response
}

/// Whether the form's token is the one this browser's cookie holds.
fn same_form(state: &AuthState, headers: &HeaderMap, params: &Params) -> bool {
    match (
        pages::cookie(headers, &csrf_cookie(state)),
        params.get("csrf"),
    ) {
        (Some(cookie), Some(field)) => verify_secret(field, &hash_secret(cookie)),
        _ => false,
    }
}

/// `POST /oauth/device/confirm`: *Deny* denies the device; *Continue* starts
/// the sign-in at Dex, bound to this browser.
pub(crate) async fn decide(
    State(state): State<AuthState>,
    headers: HeaderMap,
    extensions: Extensions,
    body: Bytes,
) -> Response {
    let Ok(params) = form_params(&headers, &body) else {
        return unknown_code(&state);
    };
    if !same_form(&state, &headers, &params) {
        info!("a device confirmation came without its own form's token");
        return pages::error(
            StatusCode::FORBIDDEN,
            "This form has expired",
            "This page only accepts its own form. Open the code page again from your terminal.",
        );
    }
    let ctx = visitor(&state, &headers, &extensions);
    let mut response = decided(&state, &params, &ctx).await;
    response.headers_mut().append(
        header::SET_COOKIE,
        pages::set_cookie(&csrf_cookie(&state), "", "Strict", 0, state.https()),
    );
    response
}

async fn decided(state: &AuthState, params: &Params, ctx: &AuditContext) -> Response {
    let device = match typed_device(state, params, ctx).await {
        Ok(device) => device,
        Err(refusal) => return *refusal,
    };
    match params.get("decision") {
        Some("deny") => match deny(state, &device, "denied", ctx).await {
            Ok(true) => cancelled(),
            Ok(false) => unknown_code(state),
            Err(e) => database_failed(&e),
        },
        Some("continue") => {
            let client_id = device.client_id.clone();
            match to_dex(state, &client_id, sekisho_store::AuthFlow::Device(device)).await {
                Ok(response) => response,
                Err(e) => database_failed(&e),
            }
        }
        _ => pages::error(
            StatusCode::BAD_REQUEST,
            TITLE,
            "Choose Continue or Deny. Open the code page again from your terminal.",
        ),
    }
}

fn cancelled() -> Response {
    pages::page(
        StatusCode::OK,
        "Sign-in cancelled",
        "<p>Nothing was granted. You can close this tab.</p>",
    )
}

/// Denies the device, and records why; `false` if it was answered meanwhile
/// and stays as it is, which is recorded all the same. The record is a
/// refusal's, which collapses: anyone can start a device's sign-in and turn
/// it down.
async fn deny(
    state: &AuthState,
    device: &Device,
    reason: &'static str,
    ctx: &AuditContext,
) -> Result<bool, StoreError> {
    let denied = state.store.deny_device(device).await;
    sign_in_failed(state, reason, Some((FLOW, Some(&device.client_id))), ctx);
    denied
}

/// The callback for a device: Dex's code exchanged and the device approved,
/// on a task the browser can't cancel. Only Dex's refusal denies the
/// device (RFC 8628's `access_denied`); when Dex fails, the code stays
/// usable and the person can enter it again.
pub(crate) async fn finish(
    state: &AuthState,
    answer: DexAnswer<'_>,
    dex_verifier: String,
    nonce: String,
    device: Device,
    ctx: AuditContext,
) -> Response {
    if device.expires_at <= state.now() {
        sign_in_failed(
            state,
            "expired",
            Some((FLOW, Some(&device.client_id))),
            &ctx,
        );
        return unknown_code(state);
    }
    let unavailable = || {
        sign_in_failed(
            state,
            "unavailable",
            Some((FLOW, Some(&device.client_id))),
            &ctx,
        );
    };
    let dex_code = match answer {
        DexAnswer::Code(code) => code,
        DexAnswer::Refused => {
            return match deny(state, &device, "idp_refused", &ctx).await {
                Ok(_) => cancelled(),
                Err(e) => database_failed(&e),
            };
        }
        DexAnswer::Unavailable => {
            unavailable();
            return pages::error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Try again",
                "The sign-in service is busy right now. Enter the code again in a minute.",
            );
        }
        DexAnswer::Failed => {
            unavailable();
            return pages::error(
                StatusCode::BAD_GATEWAY,
                "Try again",
                "The sign-in service couldn't finish the sign-in. Enter the code again.",
            );
        }
    };
    let outcome = {
        let state = state.clone();
        let dex_code = dex_code.to_owned();
        tokio::spawn(async move {
            // Approving the device is what completes this sign-in, so that is
            // what records it.
            match finish_sign_in(&state, &dex_code, &dex_verifier, &nonce, None, &ctx).await {
                Ok(person) => {
                    let (user, ctx) = (person.user, person.ctx);
                    let approved = state
                        .store
                        .approve_device(&device, user, state.now(), &ctx)
                        .await
                        .map_err(|e| {
                            error!(%user, error = %e, "couldn't approve a device");
                            "server_error"
                        })?;
                    if !approved {
                        let of = Some((FLOW, Some(device.client_id.as_str())));
                        sign_in_failed(&state, "expired", of, &ctx);
                    }
                    Ok((approved, user))
                }
                Err(failed) => {
                    match failed.reason {
                        Some(reason) if failed.error == "access_denied" => {
                            deny(&state, &device, reason, &failed.ctx)
                                .await
                                .map_err(|e| {
                                    error!(error = %e, "couldn't deny a device");
                                    "server_error"
                                })?;
                        }
                        _ => failed.record(&state, FLOW, &device.client_id),
                    }
                    Err(failed.error)
                }
            }
        })
        .await
    };
    match outcome {
        Ok(Ok((true, user))) => {
            info!(%user, "a device was approved");
            pages::page(
                StatusCode::OK,
                "Signed in",
                "<p>Signed in. Return to your terminal.</p>\n<p>You can close this tab.</p>",
            )
        }
        Ok(Ok((false, _))) => unknown_code(state),
        Ok(Err("access_denied")) => pages::error(
            StatusCode::FORBIDDEN,
            "Sign-in refused",
            "Sekisho refused this sign-in, so the device got nothing.",
        ),
        Ok(Err("temporarily_unavailable")) => pages::error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Try again",
            "The sign-in service can't be reached right now. Enter the code again in a minute.",
        ),
        Ok(Err(_)) | Err(_) => pages::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Something went wrong",
            "Sekisho couldn't finish the sign-in. Enter the code again.",
        ),
    }
}

/// The token endpoint's device grant (RFC 8628 section 3.4).
pub(crate) async fn redeem(
    state: &AuthState,
    refusals: &Refusals<'_>,
    client: &Client,
    params: &Params,
) -> Response {
    let Some(device_code) = params.get("device_code") else {
        return invalid_request("device_code is missing");
    };
    if !same_resource(params, None) {
        refusals
            .record(ACCESS_REFUSED, "invalid_target", None, None)
            .await;
        return invalid_target();
    }
    let now = state.now();
    // The key first: an approved device's tokens are issued only once.
    let key = match signing_key(state, now).await {
        Ok(key) => key,
        Err(no_key) => return no_key.answer(),
    };
    let user = match state.store.poll_device(device_code, &client.id, now).await {
        Ok(DevicePoll::Approved(user)) => user,
        Ok(DevicePoll::Pending) => {
            let mut pending = oauth_error(StatusCode::BAD_REQUEST, "authorization_pending", None);
            pending.extensions_mut().insert(NotAFailure);
            return pending;
        }
        Ok(DevicePoll::SlowDown) => {
            return oauth_error(StatusCode::BAD_REQUEST, "slow_down", None);
        }
        Ok(DevicePoll::Denied) => {
            return oauth_error(StatusCode::BAD_REQUEST, "access_denied", None);
        }
        Ok(DevicePoll::Expired) => {
            refusals.record(AUTH_REFUSED, "expired", None, None).await;
            return oauth_error(StatusCode::BAD_REQUEST, "expired_token", None);
        }
        Ok(DevicePoll::Unknown) => {
            refusals
                .record(AUTH_REFUSED, "invalid_grant", None, None)
                .await;
            return invalid_grant();
        }
        Err(e) => return server_error(&e),
    };
    let person = match state.store.user(&user).await {
        Ok(found) if found.disabled_at.is_none() => Actor::person(found.id, found.email),
        Ok(_) | Err(StoreError::NotFound) => {
            refusals
                .record(AUTH_REFUSED, "user_disabled", Some(user), None)
                .await;
            return invalid_grant();
        }
        Err(e) => return server_error(&e),
    };
    let ctx = refusals.context(person, None);
    let (session, refresh_token) = match state
        .store
        .create_session(user, &client.id, now, &ctx)
        .await
    {
        Ok(created) => created,
        Err(e) => return server_error(&e),
    };
    info!(%user, session = %session.id, "opened a session for a device");
    tokens(state, &key, &session, &refresh_token, now)
}
