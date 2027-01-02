//! The browser's side of sign-in: RFC 8414 metadata, the signing keys, and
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

use std::collections::HashMap;

use axum::Json;
use axum::extract::{RawQuery, State};
use axum::http::{Extensions, HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sekisho_core::audit::{Actor, AuditContext};
use sekisho_core::keys::{hash_secret, random_secret, verify_secret};
use sekisho_core::routes::parse_mcp_resource;
use sekisho_store::{
    AUTH_REQUEST_LIFETIME, AuthFlow, AuthRequest, CodeGrant, NewAuthRequest, NewConsent,
    SignInOutcome, SignedInVia, StoreError,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::time::timeout;
use tracing::{error, info, warn};
use url::Url;
use uuid::Uuid;

use crate::AuthState;
use crate::clients::{
    self, AUTHORIZATION_CODE, ClientError, DEVICE_CODE, REFRESH_TOKEN, TOKEN_EXCHANGE,
};
use crate::connect;
use crate::dex::{DEX_TIMEOUT, DexError};
use crate::refusals::{sign_in_failed, visitor};
use crate::revalidate::sign_in_of;
use crate::{consent, device, pages};

/// The longest client `state` Sekisho keeps for a sign-in.
const MAX_CLIENT_STATE: usize = 1024;

/// Form or query parameters (RFC 6749 section 3.1): a parameter given twice
/// is an error, and one with an empty value counts as absent. `resource` may
/// be repeated (RFC 8707), which Sekisho refuses as its own error.
pub(crate) struct Params {
    values: HashMap<String, String>,
    resources_repeated: bool,
}

impl Params {
    /// Parses `application/x-www-form-urlencoded`. `Err` names a parameter
    /// given twice.
    pub(crate) fn parse(raw: &[u8]) -> Result<Self, String> {
        let mut values = HashMap::new();
        let mut resources_repeated = false;
        for (name, value) in url::form_urlencoded::parse(raw) {
            if values
                .insert(name.clone().into_owned(), value.into_owned())
                .is_some()
            {
                if name != "resource" {
                    return Err(name.into_owned());
                }
                resources_repeated = true;
            }
        }
        Ok(Self {
            values,
            resources_repeated,
        })
    }

    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.values
            .get(name)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    /// The one `resource` asked for, if any. `Err` when there are several.
    pub(crate) fn resource(&self) -> Result<Option<&str>, ()> {
        if self.resources_repeated {
            return Err(());
        }
        Ok(self.get("resource"))
    }
}

/// The PKCE `S256` challenge for `verifier` (RFC 7636).
pub(crate) fn s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// An `S256` challenge: 32 bytes in unpadded base64url.
fn is_challenge(s: &str) -> bool {
    s.len() == 43
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// A `302` to `location`, never cached, sending no referrer on.
pub(crate) fn redirect(location: &str) -> Response {
    let mut response = StatusCode::FOUND.into_response();
    let headers = response.headers_mut();
    match HeaderValue::from_str(location) {
        Ok(location) => {
            headers.insert(header::LOCATION, location);
        }
        Err(_) => {
            return pages::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Sign-in failed",
                "Sekisho couldn't build the address to send you on to.",
            );
        }
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// Back to the client's `redirect_uri` with `params`, its `state` and `iss`.
pub(crate) fn to_client(
    state: &AuthState,
    redirect_uri: &str,
    params: &[(&str, &str)],
    client_state: Option<&str>,
) -> Response {
    let Ok(mut url) = Url::parse(redirect_uri) else {
        error!("a stored redirect URI doesn't parse");
        return pages::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Sign-in failed",
            "Sekisho couldn't send you back to your application.",
        );
    };
    {
        let mut query = url.query_pairs_mut();
        query.extend_pairs(params);
        if let Some(s) = client_state {
            query.append_pair("state", s);
        }
        query.append_pair("iss", &state.issuer());
    }
    redirect(url.as_str())
}

fn bad_request(message: &str) -> Response {
    pages::error(StatusCode::BAD_REQUEST, "Sign-in can't start", message)
}

/// RFC 8414 authorisation server metadata.
/// The metadata where RFC 8414 section 3.1 puts it for an issuer with a
/// path, `/.well-known/oauth-authorization-server/<path>`; nothing for any
/// other path, or for an issuer without one.
pub(crate) async fn metadata_at_path(State(state): State<AuthState>, uri: Uri) -> Response {
    let path = state.public_url.path().trim_end_matches('/');
    if path.is_empty() || uri.path() != format!("/.well-known/oauth-authorization-server{path}") {
        return StatusCode::NOT_FOUND.into_response();
    }
    metadata(State(state)).await
}

pub(crate) async fn metadata(State(state): State<AuthState>) -> Response {
    let registration = match state.store.mcp_settings().await {
        Ok(settings) => settings.dynamic_registration,
        Err(e) => {
            error!(error = %e, "couldn't read the MCP settings");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let mut metadata = json!({
        "issuer": state.issuer(),
        "authorization_endpoint": state.url("/oauth/authorize"),
        "token_endpoint": state.url("/oauth/token"),
        "device_authorization_endpoint": state.url("/oauth/device_authorization"),
        "revocation_endpoint": state.url("/oauth/revoke"),
        "jwks_uri": state.url("/oauth/jwks"),
        "response_types_supported": ["code"],
        "grant_types_supported": [AUTHORIZATION_CODE, REFRESH_TOKEN, DEVICE_CODE, TOKEN_EXCHANGE],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "revocation_endpoint_auth_methods_supported": ["none"],
        "authorization_response_iss_parameter_supported": true,
        "client_id_metadata_document_supported": true,
    });
    if registration {
        metadata["registration_endpoint"] = state.url("/oauth/register").into();
    }
    Json(metadata).into_response()
}

/// The keys session tokens are signed with, including one about to sign
/// and retired ones whose tokens may not have expired yet.
pub(crate) async fn jwks(State(state): State<AuthState>) -> Response {
    match state.store.published_keys(state.now()).await {
        Ok(keys) => {
            let keys: Vec<_> = keys.iter().map(|k| k.to_jwk()).collect();
            (
                [(header::CONTENT_TYPE, "application/jwk-set+json")],
                json!({ "keys": keys }).to_string(),
            )
                .into_response()
        }
        Err(e) => {
            error!(error = %e, "couldn't read the signing keys");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// The authorisation endpoint: checks the request, keeps it, and sends the
/// browser to Dex.
pub(crate) async fn authorize(
    State(state): State<AuthState>,
    RawQuery(query): RawQuery,
) -> Response {
    let params = match Params::parse(query.unwrap_or_default().as_bytes()) {
        Ok(params) => params,
        Err(name) => {
            return bad_request(&format!(
                "The parameter {name} was given twice. Start the sign-in again from your \
                 application."
            ));
        }
    };
    let unknown =
        || bad_request("The application that sent you here isn't registered with Sekisho.");
    let Some(client_id) = params.get("client_id") else {
        return unknown();
    };
    let client = match clients::resolve(&state, client_id).await {
        Ok(Some(client)) => client,
        Ok(None) => return unknown(),
        Err(e) => {
            warn!(error = %e, "couldn't look up a client");
            return unknown();
        }
    };
    let extra_hosts = match state.store.mcp_settings().await {
        Ok(settings) => settings.allowed_redirect_hosts,
        Err(e) => {
            error!(error = %e, "couldn't read the MCP settings");
            return bad_request("Sekisho couldn't start the sign-in. Try again.");
        }
    };
    let Some(redirect_uri) = params
        .get("redirect_uri")
        .filter(|uri| client.redirect_allowed(uri, &extra_hosts))
    else {
        return bad_request(
            "The application asked to be sent the sign-in at an address Sekisho doesn't allow.",
        );
    };
    let client_state = params.get("state");
    let deny = |error: &str, description: &str| {
        to_client(
            &state,
            redirect_uri,
            &[("error", error), ("error_description", description)],
            client_state,
        )
    };
    if !client.allows(AUTHORIZATION_CODE) {
        return deny(
            "unauthorized_client",
            "this client may not use the authorization code flow",
        );
    }
    if params.get("response_type") != Some("code") {
        return deny(
            "unsupported_response_type",
            "only response_type=code is supported",
        );
    }
    let Some(code_challenge) = params.get("code_challenge").filter(|c| is_challenge(c)) else {
        return deny("invalid_request", "PKCE with S256 is required");
    };
    if params.get("code_challenge_method") != Some("S256") {
        return deny("invalid_request", "PKCE with S256 is required");
    }
    if client_state.is_some_and(|s| s.len() > MAX_CLIENT_STATE) {
        return deny("invalid_request", "state is too long");
    }
    // Every client but the CLI names the one MCP endpoint its tokens are for
    // (RFC 8707), whether or not that environment exists.
    let resource = match (client.needs_resource(), params.resource()) {
        (false, Ok(None)) => None,
        (true, Ok(Some(resource)))
            if parse_mcp_resource(state.cache.gateway_url(), resource).is_some() =>
        {
            Some(resource.to_owned())
        }
        _ => {
            return deny(
                "invalid_target",
                "name one MCP endpoint of this Sekisho as resource; the CLI names none",
            );
        }
    };

    let flow = AuthFlow::Code {
        redirect_uri: redirect_uri.to_owned(),
        client_state: client_state.map(str::to_owned),
        code_challenge: code_challenge.to_owned(),
        resource,
    };
    match to_dex(&state, &client.id, flow).await {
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

/// What Dex sent back to the callback (RFC 6749 section 4.1.2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DexAnswer<'a> {
    /// A code to exchange.
    Code(&'a str),
    /// `access_denied`: the person, or their identity provider, said no.
    Refused,
    /// `temporarily_unavailable`: Dex can't finish now.
    Unavailable,
    /// Any other error, or neither a code nor an error: Dex failed, or
    /// Sekisho's request to it did. Never the client's fault.
    Failed,
}

impl<'a> DexAnswer<'a> {
    fn of(params: &'a Params) -> Self {
        match params.get("error") {
            Some("access_denied") => Self::Refused,
            Some("temporarily_unavailable") => Self::Unavailable,
            Some(error) => {
                // Dex's own codes only: the value comes through the browser.
                const CODES: [&str; 5] = [
                    "invalid_request",
                    "unauthorized_client",
                    "unsupported_response_type",
                    "invalid_scope",
                    "server_error",
                ];
                let error = CODES
                    .into_iter()
                    .find(|c| *c == error)
                    .unwrap_or("another error");
                warn!(%error, "Dex answered a sign-in with an error");
                Self::Failed
            }
            None => params.get("code").map_or_else(
                || {
                    warn!("Dex answered a sign-in with neither a code nor an error");
                    Self::Failed
                },
                Self::Code,
            ),
        }
    }
}

impl DexAnswer<'_> {
    /// Why nobody signed in, for the record; none when there is a code.
    pub fn refusal(self) -> Option<&'static str> {
        match self {
            Self::Code(_) => None,
            Self::Refused => Some("idp_refused"),
            Self::Unavailable | Self::Failed => Some("unavailable"),
        }
    }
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

/// Dex's answer to a sign-in.
pub(crate) async fn callback(
    State(state): State<AuthState>,
    headers: HeaderMap,
    extensions: Extensions,
    RawQuery(query): RawQuery,
) -> Response {
    let Ok(params) = Params::parse(query.unwrap_or_default().as_bytes()) else {
        return bad_request("The answer from the sign-in page was malformed. Start again.");
    };
    let Some(dex_state) = params.get("state") else {
        return bad_request("The answer from the sign-in page was incomplete. Start again.");
    };
    let ctx = visitor(&state, &headers, &extensions);
    // Taken first: a forwarded link is used up whoever follows it.
    let request = match state
        .store
        .take_auth_request(&state.secret_box, dex_state, state.now())
        .await
    {
        Ok(Some(request)) => request,
        Ok(None) => {
            sign_in_failed(&state, "expired", None, &ctx);
            return bad_request(
                "This sign-in has expired or was already used. Start again from your application.",
            );
        }
        Err(e) => {
            error!(error = %e, "couldn't read a sign-in request");
            return pages::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Sign-in failed",
                "Sekisho couldn't finish the sign-in. Try again.",
            );
        }
    };
    let cookie = binding_cookie(&state, dex_state);
    let mut response = finish(&state, &headers, &cookie, &params, request, ctx).await;
    response.headers_mut().append(
        header::SET_COOKIE,
        pages::set_cookie(&cookie, "", "Lax", 0, state.https()),
    );
    response
}

/// The flow a sign-in is for, as its record says it.
fn flow_name(flow: &AuthFlow) -> &'static str {
    match flow {
        AuthFlow::Code { .. } => "code",
        AuthFlow::Device(_) => "device",
        AuthFlow::Connect { .. } => "connect",
    }
}

/// The rest of the callback, once the sign-in request is taken.
async fn finish(
    state: &AuthState,
    headers: &HeaderMap,
    cookie: &str,
    params: &Params,
    request: AuthRequest,
    ctx: AuditContext,
) -> Response {
    let flow = flow_name(&request.flow);
    if !bound(headers, cookie, &request.nonce) {
        let of = Some((flow, Some(request.client_id.as_str())));
        sign_in_failed(state, "other_browser", of, &ctx);
        warn!(client = %request.client_id, "a sign-in came back to a browser that didn't start it");
        return bad_request(
            "This sign-in was started in another browser, or its link was forwarded. Start \
             again from your application or terminal, in this browser.",
        );
    }
    let answer = DexAnswer::of(params);
    // A device's refusal is recorded with the device it denies.
    if !matches!(request.flow, AuthFlow::Device(_))
        && let Some(reason) = answer.refusal()
    {
        let of = Some((flow, Some(request.client_id.as_str())));
        sign_in_failed(state, reason, of, &ctx);
    }
    let (redirect_uri, client_state, code_challenge, resource) = match request.flow {
        AuthFlow::Code {
            redirect_uri,
            client_state,
            code_challenge,
            resource,
        } => (redirect_uri, client_state, code_challenge, resource),
        AuthFlow::Device(found) => {
            return device::finish(
                state,
                answer,
                request.dex_verifier,
                request.nonce,
                found,
                ctx,
            )
            .await;
        }
        AuthFlow::Connect { link, consent } => {
            let DexAnswer::Code(code) = answer else {
                return bad_request("The sign-in didn't finish. Open the link again.");
            };
            let (state, headers, code) = (state.clone(), headers.clone(), code.to_owned());
            let (verifier, nonce) = (request.dex_verifier, request.nonce);
            // On its own task, so the Dex token it replaces is kept.
            let task = tokio::spawn(async move {
                let client_id = request.client_id.as_str();
                let via = Some(SignedInVia { flow, client_id });
                match finish_sign_in(&state, &code, &verifier, &nonce, via, &ctx).await {
                    Ok(person) => {
                        let (user, ctx) = (person.user, person.ctx);
                        connect::signed_in(&state, &headers, user, link, consent, ctx).await
                    }
                    Err(failed) => {
                        failed.record(&state, flow, client_id);
                        bad_request("The sign-in didn't finish. Open the link again.")
                    }
                }
            });
            return task
                .await
                .unwrap_or_else(|_| bad_request("The sign-in failed. Open the link again."));
        }
    };
    let back =
        |params: &[(&str, &str)]| to_client(state, &redirect_uri, params, client_state.as_deref());
    let dex_code = match answer {
        DexAnswer::Code(code) => code,
        DexAnswer::Refused => return back(&[("error", "access_denied")]),
        DexAnswer::Unavailable => return back(&[("error", "temporarily_unavailable")]),
        DexAnswer::Failed => return back(&[("error", "server_error")]),
    };
    // Dex keeps one refresh token per person, and this exchange replaces it:
    // finish on a task the browser can't cancel, so the new token is kept.
    let finish = {
        let state = state.clone();
        let dex_code = dex_code.to_owned();
        let (client_id, redirect_uri) = (request.client_id, redirect_uri.clone());
        let (dex_verifier, nonce) = (request.dex_verifier, request.nonce);
        let client_state = client_state.clone();
        tokio::spawn(async move {
            let via = Some(SignedInVia {
                flow,
                client_id: &client_id,
            });
            let signed_in = finish_sign_in(&state, &dex_code, &dex_verifier, &nonce, via, &ctx)
                .await
                .map_err(|failed| {
                    failed.record(&state, flow, &client_id);
                    failed.error
                })?;
            let user = signed_in.user;
            // An MCP client's code comes only after the person approves it.
            if let Some(resource) = resource {
                let client = clients::resolve(&state, &client_id).await;
                let mut request = NewConsent {
                    user,
                    client_id,
                    client_name: String::new(),
                    redirect_uri,
                    client_state,
                    code_challenge,
                    resource,
                    browser_sha256: [0; 32],
                };
                match &client {
                    Ok(Some(client)) => request.client_name = client.name.clone(),
                    Ok(None) | Err(ClientError::Refused(_)) => {
                        if let Err(e) = &client {
                            warn!(error = %e, "a client is no longer accepted");
                        }
                        consent::client_gone(&state, &request, &signed_in.ctx).await;
                        return Err("access_denied");
                    }
                    Err(e) => {
                        warn!(error = %e, "couldn't look up a client");
                        return Err("temporarily_unavailable");
                    }
                }
                return consent::open(&state, request).await.map_err(|e| {
                    error!(%user, error = %e, "couldn't keep a consent");
                    "server_error"
                });
            }
            let grant = CodeGrant {
                client_id,
                redirect_uri: redirect_uri.clone(),
                code_challenge,
                user,
                resource: None,
            };
            let code = state
                .store
                .save_code(grant, state.now())
                .await
                .map_err(|e| {
                    error!(%user, error = %e, "couldn't make an authorisation code");
                    "server_error"
                })?;
            Ok(to_client(
                &state,
                &redirect_uri,
                &[("code", &code)],
                client_state.as_deref(),
            ))
        })
    };
    match finish.await {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => back(&[("error", error)]),
        Err(e) => {
            error!(error = %e, "a sign-in failed");
            back(&[("error", "server_error")])
        }
    }
}

/// Who signed in, and the visit as theirs.
pub(crate) struct SignedInPerson {
    pub user: Uuid,
    pub ctx: AuditContext,
}

/// Why nobody signed in.
pub(crate) struct SignInFailed {
    /// The OAuth error for the client.
    pub error: &'static str,
    /// The audit record's; none for Sekisho's own failure.
    pub reason: Option<&'static str>,
    /// The visit, by the person where Dex named one.
    pub ctx: Box<AuditContext>,
}

impl SignInFailed {
    pub fn record(&self, state: &AuthState, flow: &'static str, client_id: &str) {
        if let Some(reason) = self.reason {
            sign_in_failed(state, reason, Some((flow, Some(client_id))), &self.ctx);
        }
    }
}

/// Exchanges Dex's code, and records the person and their Dex token, and with
/// `via` that they signed in. A failure is the caller's to record. Run it on
/// a task the browser can't cancel: Dex has replaced the person's refresh
/// token by the time it answers.
///
/// The exchange is noted in the database from before Dex is asked until the
/// new token is stored, so that no replica takes Dex's refusal of the old one
/// for a refusal of the person ([`crate::revalidate`]).
pub(crate) async fn finish_sign_in(
    state: &AuthState,
    dex_code: &str,
    dex_verifier: &str,
    nonce: &str,
    via: Option<SignedInVia<'_>>,
    ctx: &AuditContext,
) -> Result<SignedInPerson, SignInFailed> {
    let exchange = match state.store.begin_dex_exchange().await {
        Ok(exchange) => exchange,
        Err(e) => {
            error!(error = %e, "couldn't note a sign-in before asking Dex");
            return Err(SignInFailed {
                error: "server_error",
                reason: None,
                ctx: Box::new(ctx.clone()),
            });
        }
    };
    let done = exchange_and_store(state, dex_code, dex_verifier, nonce, via, ctx).await;
    if let Err(e) = state.store.end_dex_exchange(&exchange).await {
        warn!(error = %e, "couldn't clear a finished sign-in's note; it runs out by itself");
    }
    done
}

async fn exchange_and_store(
    state: &AuthState,
    dex_code: &str,
    dex_verifier: &str,
    nonce: &str,
    via: Option<SignedInVia<'_>>,
    ctx: &AuditContext,
) -> Result<SignedInPerson, SignInFailed> {
    let failed = |error, reason| SignInFailed {
        error,
        reason,
        ctx: Box::new(ctx.clone()),
    };
    let identity = match timeout(
        DEX_TIMEOUT,
        state.dex.sign_in(dex_code, dex_verifier, nonce),
    )
    .await
    {
        Ok(Ok(identity)) => identity,
        Ok(Err(e @ (DexError::Refused(_) | DexError::Invalid(_)))) => {
            warn!(error = %e, "Dex's sign-in was refused");
            return Err(failed("access_denied", Some("idp_refused")));
        }
        Ok(Err(
            e @ (DexError::Unavailable(_) | DexError::Unreachable(_) | DexError::NoAnswer(_)),
        )) => {
            warn!(error = %e, "Dex couldn't finish a sign-in");
            return Err(failed("temporarily_unavailable", Some("unavailable")));
        }
        Err(_) => {
            warn!("Dex didn't finish a sign-in within {DEX_TIMEOUT:?}");
            return Err(failed("temporarily_unavailable", Some("unavailable")));
        }
    };
    let Some(dex_token) = identity.refresh_token.as_deref() else {
        warn!("Dex signed someone in without a refresh token");
        return Err(failed("access_denied", Some("idp_refused")));
    };
    let now = state.now();
    let user = match state.store.sign_in(&sign_in_of(&identity), now).await {
        Ok(SignInOutcome::User(user)) => user,
        Ok(SignInOutcome::Disabled { user, email }) => {
            info!("a disabled user tried to sign in");
            return Err(SignInFailed {
                ctx: Box::new(ctx.acting(Actor::person(user, email), None)),
                ..failed("access_denied", Some("user_disabled"))
            });
        }
        Ok(SignInOutcome::UnknownLocalAccount) => {
            info!("Dex signed in a local account Sekisho doesn't know");
            return Err(failed("access_denied", Some("unknown_account")));
        }
        Err(e) => {
            error!(error = %e, "couldn't record a sign-in");
            return Err(failed("server_error", None));
        }
    };
    let ctx = ctx.acting(Actor::person(user.id, user.email), None);
    if let Err(e) = state
        .store
        .save_dex_token(&state.secret_box, user.id, dex_token, via, now, &ctx)
        .await
    {
        error!(user = %user.id, error = %e, "couldn't keep the Dex token of a sign-in");
        return Err(failed("server_error", None));
    }
    info!(user = %user.id, "signed in at Dex");
    Ok(SignedInPerson { user: user.id, ctx })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_refuse_repeats_and_drop_empty_values() {
        let p = Params::parse(b"a=1&b=&c=%20x").unwrap();
        assert_eq!(p.get("a"), Some("1"));
        assert_eq!(p.get("b"), None);
        assert_eq!(p.get("c"), Some(" x"));
        assert_eq!(p.get("d"), None);
        assert_eq!(Params::parse(b"a=1&a=2").err().as_deref(), Some("a"));
    }

    #[test]
    fn s256_matches_rfc_7636_appendix_b() {
        assert_eq!(
            s256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert!(is_challenge("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"));
        assert!(!is_challenge("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-c"));
        assert!(!is_challenge("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw+cM"));
    }
}
