//! A stand-in for an MCP server's OAuth authorization server, at
//! `/upstream-oauth/`: RFC 8414 metadata, `iss` (RFC 9207), PKCE with S256,
//! the `resource` parameter (RFC 8707), dynamic registration (RFC 7591),
//! client ID metadata documents, rotating refresh tokens and revocation
//! (RFC 7009). Every authorization is approved at once.
//!
//! `GET /upstream-oauth/log` lists the authorizations it gave, in order: the
//! client, the redirect address, the scope and the resource each asked for.
//!
//! `GET /upstream-oauth/revoked` lists the tokens it was asked to end, in
//! order, each with whether it was still live.
//!
//! `POST /upstream-oauth/control` takes any of `lifetimeSeconds`,
//! `grantScope` (granted whatever was asked), `refuseRefresh`, `delayMs`
//! (before every token answer), `tokenDown` (the token endpoint answers 503),
//! `noRefreshToken` (answers carry none), `revokeAll` (every access and
//! refresh token given so far ends, as when a person ends all their sessions
//! at the server), `looseClients` (a client it has not registered is taken
//! if its redirect address is the machine's own, as a coding tool's is: its
//! maker's client ID metadata document can't be read here) and `tokens` (access tokens to
//! accept for any resource, each with its scope, for a stand-in token
//! exchange).

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Form, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// The authorization server's state, shared with the MCP servers that check
/// its tokens.
#[derive(Clone, Default)]
pub struct OAuth(Arc<Mutex<Data>>);

#[derive(Default)]
struct Data {
    next: u64,
    /// Registered clients' redirect URIs.
    clients: HashMap<String, Vec<String>>,
    codes: HashMap<String, Grant>,
    /// Access tokens: what they allow and when they end.
    access: HashMap<String, (Grant, Instant)>,
    refresh: HashMap<String, Refresh>,
    /// Tokens set by `control`, accepted for any resource.
    extra: HashMap<String, String>,
    lifetime: Option<u64>,
    grant_scope: Option<String>,
    refuse_refresh: bool,
    no_refresh_token: bool,
    delay: Duration,
    down: bool,
    loose: bool,
    /// What each authorization asked for.
    asked: Vec<Value>,
    /// Each token it was asked to revoke, and whether it was live.
    revoked: Vec<Value>,
}

#[derive(Clone)]
struct Grant {
    client_id: String,
    redirect_uri: String,
    scope: String,
    resource: Option<String>,
    challenge: String,
}

struct Refresh {
    grant: Grant,
    /// The access token this refresh token came with, ended by its use.
    access: String,
}

/// Why a token doesn't open a resource.
pub enum Refusal {
    /// No such token, expired, or meant for another resource: 401.
    Invalid,
    /// A good token without every scope needed: 403.
    Scope,
}

impl OAuth {
    /// Checks `token` for the MCP server at `resource`, which needs `scopes`.
    ///
    /// # Errors
    ///
    /// [`Refusal`] when the token doesn't allow it.
    pub fn check(&self, token: &str, resource: &str, scopes: &[&str]) -> Result<(), Refusal> {
        let data = self.0.lock().unwrap();
        let scope = if let Some(scope) = data.extra.get(token) {
            scope
        } else {
            let (grant, ends) = data.access.get(token).ok_or(Refusal::Invalid)?;
            if Instant::now() >= *ends || grant.resource.as_deref().is_some_and(|r| r != resource) {
                return Err(Refusal::Invalid);
            }
            &grant.scope
        };
        let held: BTreeSet<&str> = scope.split_whitespace().collect();
        if scopes.iter().all(|s| held.contains(s)) {
            Ok(())
        } else {
            Err(Refusal::Scope)
        }
    }
}

/// The base URL the caller reached the mock at.
pub fn base_url(headers: &HeaderMap) -> String {
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("mock");
    format!("http://{host}")
}

/// The routes under `/upstream-oauth/`, and the RFC 8414 metadata.
pub fn router(oauth: OAuth) -> Router {
    Router::new()
        // RFC 8414 puts the name of a path issuer after the well-known part.
        // The rest are where a tool looks that doesn't: OpenID's name, on the
        // issuer's path, and both names on the host's.
        .route(
            "/.well-known/oauth-authorization-server/upstream-oauth",
            get(metadata),
        )
        .route(
            "/upstream-oauth/.well-known/oauth-authorization-server",
            get(metadata),
        )
        .route(
            "/upstream-oauth/.well-known/openid-configuration",
            get(metadata),
        )
        .route("/.well-known/oauth-authorization-server", get(metadata))
        .route("/.well-known/openid-configuration", get(metadata))
        .route("/upstream-oauth/register", post(register))
        .route("/upstream-oauth/authorize", get(authorize))
        .route("/upstream-oauth/token", post(token))
        .route("/upstream-oauth/revoke", post(revoke))
        .route("/upstream-oauth/control", post(control))
        .route("/upstream-oauth/log", get(log))
        .route("/upstream-oauth/revoked", get(revoked))
        .with_state(oauth)
}

async fn metadata(headers: HeaderMap) -> Json<Value> {
    let issuer = format!("{}/upstream-oauth", base_url(&headers));
    Json(json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/authorize"),
        "token_endpoint": format!("{issuer}/token"),
        "registration_endpoint": format!("{issuer}/register"),
        "revocation_endpoint": format!("{issuer}/revoke"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "authorization_response_iss_parameter_supported": true,
        "client_id_metadata_document_supported": true,
    }))
}

async fn register(State(oauth): State<OAuth>, Json(body): Json<Value>) -> Response {
    let redirect_uris = strings(&body["redirect_uris"]);
    if redirect_uris.is_empty() {
        return error("invalid_redirect_uri");
    }
    let mut data = oauth.0.lock().unwrap();
    data.next += 1;
    let client_id = format!("client-{}", data.next);
    data.clients
        .insert(client_id.clone(), redirect_uris.clone());
    (
        StatusCode::CREATED,
        Json(json!({ "client_id": client_id, "redirect_uris": redirect_uris })),
    )
        .into_response()
}

/// The redirect URIs of a registered client, or of a client ID metadata
/// document at an `http` URL.
async fn redirect_uris(oauth: &OAuth, client_id: &str) -> Option<Vec<String>> {
    if !client_id.starts_with("http://") {
        return oauth.0.lock().unwrap().clients.get(client_id).cloned();
    }
    let body = reqwest::get(client_id).await.ok()?.bytes().await.ok()?;
    let document: Value = serde_json::from_slice(&body).ok()?;
    (document["client_id"] == client_id).then(|| strings(&document["redirect_uris"]))
}

/// Whether `uri` is a web address on this machine: where a tool's own
/// listener is.
fn on_this_machine(uri: &str) -> bool {
    url::Url::parse(uri).is_ok_and(|u| {
        u.scheme() == "http" && matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
    })
}

async fn log(State(oauth): State<OAuth>) -> Json<Vec<Value>> {
    Json(oauth.0.lock().unwrap().asked.clone())
}

async fn revoked(State(oauth): State<OAuth>) -> Json<Vec<Value>> {
    Json(oauth.0.lock().unwrap().revoked.clone())
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

async fn authorize(
    State(oauth): State<OAuth>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let get = |name: &str| query.get(name).cloned().unwrap_or_default();
    let (client_id, redirect_uri) = (get("client_id"), get("redirect_uri"));
    let known = redirect_uris(&oauth, &client_id).await;
    let loose = oauth.0.lock().unwrap().loose;
    // Never redirect to a URI the client didn't register: a client it has
    // not heard of, with `looseClients`, has only the machine's own.
    let allowed = match known {
        Some(uris) => uris.contains(&redirect_uri),
        None => loose && on_this_machine(&redirect_uri),
    };
    if !allowed {
        return error("invalid_request");
    }
    if get("response_type") != "code" || get("code_challenge_method") != "S256" {
        return error("invalid_request");
    }
    let Ok(mut location) = url::Url::parse(&redirect_uri) else {
        return error("invalid_request");
    };
    let code = {
        let mut data = oauth.0.lock().unwrap();
        data.next += 1;
        let code = format!("code-{}", data.next);
        data.asked.push(json!({
            "client_id": client_id,
            "redirect_uri": redirect_uri,
            "scope": get("scope"),
            "resource": query.get("resource"),
        }));
        data.codes.insert(
            code.clone(),
            Grant {
                client_id,
                redirect_uri,
                scope: get("scope"),
                resource: query.get("resource").cloned(),
                challenge: get("code_challenge"),
            },
        );
        code
    };
    location.query_pairs_mut().extend_pairs([
        ("code", code.as_str()),
        ("state", get("state").as_str()),
        (
            "iss",
            format!("{}/upstream-oauth", base_url(&headers)).as_str(),
        ),
    ]);
    (
        StatusCode::FOUND,
        [(header::LOCATION, location.to_string())],
    )
        .into_response()
}

async fn token(
    State(oauth): State<OAuth>,
    headers: HeaderMap,
    Form(mut form): Form<HashMap<String, String>>,
) -> Response {
    // `client_secret_basic` names the client in the header only.
    if let Some(id) = basic_client(&headers) {
        form.entry("client_id".to_owned()).or_insert(id);
    }
    let delay = oauth.0.lock().unwrap().delay;
    tokio::time::sleep(delay).await;
    let get = |name: &str| form.get(name).map_or("", String::as_str);
    let mut data = oauth.0.lock().unwrap();
    if data.down {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let grant = match get("grant_type") {
        "authorization_code" => {
            // A code is spent whether or not the rest checks out.
            let Some(grant) = data.codes.remove(get("code")) else {
                return error("invalid_grant");
            };
            let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(get("code_verifier")));
            if grant.client_id != get("client_id")
                || grant.redirect_uri != get("redirect_uri")
                || grant.challenge != challenge
            {
                return error("invalid_grant");
            }
            grant
        }
        "refresh_token" => {
            if data.refuse_refresh {
                return error("invalid_grant");
            }
            let Some(old) = data.refresh.remove(get("refresh_token")) else {
                return error("invalid_grant");
            };
            if old.grant.client_id != get("client_id") {
                return error("invalid_grant");
            }
            data.access.remove(&old.access);
            old.grant
        }
        _ => return error("unsupported_grant_type"),
    };
    let mut grant = grant;
    if let Some(scope) = &data.grant_scope {
        grant.scope.clone_from(scope);
    }
    data.next += 1;
    let (access, refresh) = (format!("at-{}", data.next), format!("rt-{}", data.next));
    let lifetime = data.lifetime.unwrap_or(3600);
    let scope = grant.scope.clone();
    let ends = Instant::now() + Duration::from_secs(lifetime);
    data.access.insert(access.clone(), (grant.clone(), ends));
    data.refresh.insert(
        refresh.clone(),
        Refresh {
            grant,
            access: access.clone(),
        },
    );
    let mut answer = json!({
        "access_token": access,
        "token_type": "Bearer",
        "expires_in": lifetime,
        "scope": scope,
    });
    if !data.no_refresh_token {
        answer["refresh_token"] = json!(refresh);
    }
    Json(answer).into_response()
}

fn basic_client(headers: &HeaderMap) -> Option<String> {
    let value = headers.get("authorization")?.to_str().ok()?;
    let pair = STANDARD.decode(value.strip_prefix("Basic ")?).ok()?;
    String::from_utf8(pair)
        .ok()?
        .split_once(':')
        .map(|(id, _)| id.to_owned())
}

async fn revoke(
    State(oauth): State<OAuth>,
    Form(form): Form<HashMap<String, String>>,
) -> StatusCode {
    let token = form.get("token").map_or("", String::as_str);
    let mut data = oauth.0.lock().unwrap();
    let live = data.access.contains_key(token) || data.refresh.contains_key(token);
    data.revoked.push(json!({ "token": token, "live": live }));
    data.access.remove(token);
    if let Some(old) = data.refresh.remove(token) {
        data.access.remove(&old.access);
    }
    StatusCode::OK
}

async fn control(State(oauth): State<OAuth>, Json(body): Json<Value>) -> StatusCode {
    let mut data = oauth.0.lock().unwrap();
    if let Some(lifetime) = body["lifetimeSeconds"].as_u64() {
        data.lifetime = Some(lifetime);
    }
    if let Some(scope) = body.get("grantScope") {
        data.grant_scope = scope.as_str().map(str::to_owned);
    }
    if let Some(refuse) = body["refuseRefresh"].as_bool() {
        data.refuse_refresh = refuse;
    }
    if let Some(delay) = body["delayMs"].as_u64() {
        data.delay = Duration::from_millis(delay);
    }
    if let Some(down) = body["tokenDown"].as_bool() {
        data.down = down;
    }
    if let Some(loose) = body["looseClients"].as_bool() {
        data.loose = loose;
    }
    if let Some(none) = body["noRefreshToken"].as_bool() {
        data.no_refresh_token = none;
    }
    if body["revokeAll"].as_bool() == Some(true) {
        data.access.clear();
        data.refresh.clear();
    }
    for (token, scope) in body["tokens"].as_object().into_iter().flatten() {
        data.extra
            .insert(token.clone(), scope.as_str().unwrap_or_default().to_owned());
    }
    StatusCode::NO_CONTENT
}

fn error(code: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": code }))).into_response()
}
