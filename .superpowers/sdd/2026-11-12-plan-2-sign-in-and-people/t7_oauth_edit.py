"""Task 7: bind every sign-in at Dex to the browser that started it, and hand
device sign-ins at the callback to device.rs."""

P = 'crates/sekisho-auth/src/oauth.rs'
s = open(P, encoding='utf-8').read()


def rep(old, new):
    global s
    assert s.count(old) == 1, old
    s = s.replace(old, new)


rep("""//! The browser's side of sign-in: RFC 8414 metadata, the signing keys, and
//! the authorisation code flow, whose sign-in happens at Dex.
//!
//! `/oauth/authorize` checks the client and its redirect URI before anything
//! else: until both check out, errors are pages, never redirects. Every
//! redirect back to a client carries `iss` (RFC 9207).
""", """//! The browser's side of sign-in: RFC 8414 metadata, the signing keys, and
//! the authorisation code flow, whose sign-in happens at Dex.
//!
//! `/oauth/authorize` checks the client and its redirect URI before anything
//! else: until both check out, errors are pages, never redirects. Every
//! redirect back to a client carries `iss` (RFC 9207).
//!
//! Every sign-in at Dex (this flow's, and the device flow's) is bound to the
//! browser that started it: a cookie whose SHA-256 is the Dex `nonce`
//! (OpenID Connect Core section 15.5.2). Someone who forwards Dex's link
//! can't have another person's sign-in finish as their own.
""")

rep("""use axum::Json;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sekisho_core::keys::random_secret;
use sekisho_store::{AuthFlow, CodeGrant, NewAuthRequest, SignInOutcome};
""", """use axum::Json;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sekisho_core::keys::{hash_secret, random_secret, verify_secret};
use sekisho_store::{
    AUTH_REQUEST_LIFETIME, AuthFlow, AuthRequest, CodeGrant, NewAuthRequest, SignInOutcome,
    StoreError,
};
""")

rep("""use crate::dex::{DEX_TIMEOUT, DexError};
use crate::pages;
use crate::revalidate::sign_in_of;
""", """use crate::dex::{DEX_TIMEOUT, DexError};
use crate::revalidate::sign_in_of;
use crate::{device, pages};
""")

rep("""/// A `302` to `location`, never cached, sending no referrer on.
fn redirect(location: &str) -> Response {""", """/// A `302` to `location`, never cached, sending no referrer on.
pub(crate) fn redirect(location: &str) -> Response {""")

rep("""    // Sekisho's own PKCE and nonce towards Dex.
    let dex_verifier = random_secret();
    let nonce = random_secret();
    let request = NewAuthRequest {
        client_id: client.id.to_owned(),
        flow: AuthFlow::Code {
            redirect_uri: redirect_uri.to_owned(),
            client_state: client_state.map(str::to_owned),
            code_challenge: code_challenge.to_owned(),
        },
        dex_verifier: dex_verifier.clone(),
        nonce: nonce.clone(),
    };
    match state
        .store
        .save_auth_request(&state.secret_box, request, state.now())
        .await
    {
        Ok(dex_state) => redirect(
            state
                .dex
                .authorize_url(&dex_state, &nonce, &s256(&dex_verifier))
                .as_str(),
        ),
        Err(e) => {
            error!(error = %e, "couldn't keep a sign-in request");
            deny("server_error", "Sekisho couldn't start the sign-in")
        }
    }
}
""", """    let flow = AuthFlow::Code {
        redirect_uri: redirect_uri.to_owned(),
        client_state: client_state.map(str::to_owned),
        code_challenge: code_challenge.to_owned(),
    };
    match to_dex(&state, client.id, flow).await {
        Ok(response) => response,
        Err(e) => {
            error!(error = %e, "couldn't keep a sign-in request");
            deny("server_error", "Sekisho couldn't start the sign-in")
        }
    }
}

/// The cookie that binds a sign-in to its browser, named after its Dex
/// `state` so sign-ins in several tabs don't clash.
fn binding_cookie(state: &AuthState, dex_state: &str) -> String {
    let id: String = hash_secret(dex_state)[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    pages::cookie_name(&format!("sekisho_signin_{id}"), state.https())
}

/// Starts the sign-in at Dex for `flow`: keeps the request, binds it to this
/// browser, and sends the browser to Dex with Sekisho's own PKCE and nonce.
pub(crate) async fn to_dex(
    state: &AuthState,
    client_id: &str,
    flow: AuthFlow,
) -> Result<Response, StoreError> {
    let binding = random_secret();
    let nonce = s256(&binding);
    let dex_verifier = random_secret();
    let request = NewAuthRequest {
        client_id: client_id.to_owned(),
        flow,
        dex_verifier: dex_verifier.clone(),
        nonce: nonce.clone(),
    };
    let dex_state = state
        .store
        .save_auth_request(&state.secret_box, request, state.now())
        .await?;
    let mut response = redirect(
        state
            .dex
            .authorize_url(&dex_state, &nonce, &s256(&dex_verifier))
            .as_str(),
    );
    // Lax: Dex sends the browser back with a top-level GET from its own site.
    response.headers_mut().append(
        header::SET_COOKIE,
        pages::set_cookie(
            &binding_cookie(state, &dex_state),
            &binding,
            "Lax",
            AUTH_REQUEST_LIFETIME.whole_seconds(),
            state.https(),
        ),
    );
    Ok(response)
}

/// Whether this browser holds the cookie the sign-in with this `nonce` set.
fn bound(headers: &HeaderMap, cookie: &str, nonce: &str) -> bool {
    let Some(binding) = pages::cookie(headers, cookie) else {
        return false;
    };
    let Some(expected) = URL_SAFE_NO_PAD
        .decode(nonce)
        .ok()
        .and_then(|n| <[u8; 32]>::try_from(n).ok())
    else {
        return false;
    };
    verify_secret(binding, &expected)
}
""")

rep("""/// Dex's answer to a sign-in.
pub(crate) async fn callback(
    State(state): State<AuthState>,
    RawQuery(query): RawQuery,
) -> Response {""", """/// Dex's answer to a sign-in.
pub(crate) async fn callback(
    State(state): State<AuthState>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {""")

rep("""    let request = match state
        .store
        .take_auth_request(&state.secret_box, dex_state, state.now())
        .await
    {
        Ok(Some(request)) => request,""", """    // Taken first: a forwarded link is used up whoever follows it.
    let request = match state
        .store
        .take_auth_request(&state.secret_box, dex_state, state.now())
        .await
    {
        Ok(Some(request)) => request,""")

rep("""    let AuthFlow::Code {
        redirect_uri,
        client_state,
        code_challenge,
    } = request.flow
    else {
        return bad_request("Device sign-in isn't available yet.");
    };
    let back =""", """    let cookie = binding_cookie(&state, dex_state);
    let mut response = finish(&state, &headers, &cookie, &params, request).await;
    response.headers_mut().append(
        header::SET_COOKIE,
        pages::set_cookie(&cookie, "", "Lax", 0, state.https()),
    );
    response
}

/// The rest of the callback, once the sign-in request is taken.
async fn finish(
    state: &AuthState,
    headers: &HeaderMap,
    cookie: &str,
    params: &Params,
    request: AuthRequest,
) -> Response {
    if !bound(headers, cookie, &request.nonce) {
        warn!(client = %request.client_id, "a sign-in came back to a browser that didn't start it");
        return bad_request(
            "This sign-in was started in another browser, or its link was forwarded. Start \\
             again from your application or terminal, in this browser.",
        );
    }
    let dex_code = if params.get("error").is_some() {
        info!("Dex answered a sign-in with an error");
        None
    } else {
        params.get("code")
    };
    let (redirect_uri, client_state, code_challenge) = match request.flow {
        AuthFlow::Code {
            redirect_uri,
            client_state,
            code_challenge,
        } => (redirect_uri, client_state, code_challenge),
        AuthFlow::Device(found) => {
            return device::finish(state, dex_code, request.dex_verifier, request.nonce, found)
                .await;
        }
    };
    let back =""")

rep("""    let back =
        |params: &[(&str, &str)]| to_client(&state, &redirect_uri, params, client_state.as_deref());
    if params.get("error").is_some() {
        info!("Dex answered a sign-in with an error");
        return back(&[("error", "access_denied")]);
    }
    let Some(dex_code) = params.get("code") else {
        return back(&[("error", "access_denied")]);
    };""", """    let back =
        |params: &[(&str, &str)]| to_client(state, &redirect_uri, params, client_state.as_deref());
    let Some(dex_code) = dex_code else {
        return back(&[("error", "access_denied")]);
    };""")

rep("""/// Exchanges Dex's code, and records the person and their Dex token. `Err`
/// is the OAuth error for the client.
async fn finish_sign_in(""", """/// Exchanges Dex's code, and records the person and their Dex token. `Err`
/// is the OAuth error for the client. Run it on a task the browser can't
/// cancel: Dex has replaced the person's refresh token by the time it
/// answers.
pub(crate) async fn finish_sign_in(""")

open(P, 'w', encoding='utf-8', newline='\n').write(s)
print('oauth.rs edited')
