//! A person approves an MCP client, may connect the environment's servers,
//! and only then does the client get a code (D254).
//!
//! The pages are bound to the browser that signed in: a cookie, and a form
//! token made from it. The cookie is `SameSite=Lax`, since people arrive
//! through redirects from Dex and from servers' sign-ins, where browsers
//! send no `Strict` cookie; the form token guards every `POST`.

use async_trait::async_trait;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{Extensions, HeaderMap, StatusCode, header};
use axum::response::Response;
use sekisho_core::access::can_use;
use sekisho_core::audit::{AuditContext, EnvRef, Outcome};
use sekisho_core::keys::{hash_secret, random_secret, verify_secret};
use sekisho_core::names::EnvName;
use sekisho_core::routes::parse_mcp_resource;
use sekisho_store::{
    CONSENT_LIFETIME, CodeGrant, ConsentAbout, NewConsent, Store, StoreError, consent_event,
};
use tracing::{error, info, warn};
use url::Url;
use uuid::Uuid;

use crate::AuthState;
use crate::clients::{self, Client, ClientKind};
use crate::oauth::{redirect, s256, to_client};
use crate::pages::{self, escape};
use crate::refusals::{consent_refused, known, visitor};
use crate::tokens::form;

const TITLE: &str = "Approve an application";

/// One of an environment's servers, on the connect page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsentServer {
    pub label: String,
    pub connected: bool,
    /// What Sekisho will ask this server for; none leaves it to the server.
    pub scopes: Vec<String>,
    pub connect_url: Option<String>,
}

/// The servers a person can connect in an environment.
#[async_trait]
pub trait ConsentServers: Send + Sync {
    async fn list(&self, user: Uuid, env: &EnvName) -> Result<Vec<ConsentServer>, StoreError>;
}

/// No servers to connect: approval gives the code at once.
pub struct NoServers;

#[async_trait]
impl ConsentServers for NoServers {
    async fn list(&self, _: Uuid, _: &EnvName) -> Result<Vec<ConsentServer>, StoreError> {
        Ok(Vec::new())
    }
}

/// Whether the person may use the environment now.
pub(crate) async fn may_use(store: &Store, user: Uuid, env: &EnvName) -> Result<bool, StoreError> {
    let user = match store.user(&user).await {
        Ok(user) => user,
        Err(StoreError::NotFound) => return Ok(false),
        Err(e) => return Err(e),
    };
    match store.get_environment(env).await {
        Ok(env) => Ok(can_use(&user.access(), &env.spec.access_groups)),
        Err(StoreError::NotFound) => Ok(false),
        Err(e) => Err(e),
    }
}

fn cookie_name(state: &AuthState, id: &str) -> String {
    let short: String = hash_secret(id)[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    pages::cookie_name(&format!("sekisho_consent_{short}"), state.https())
}

/// The form token of the browser holding `cookie`.
fn form_token(cookie: &str) -> String {
    s256(&format!("sekisho consent form {cookie}"))
}

/// Keeps what the client asked for until the person decides, and sends this
/// browser to the approval page.
pub(crate) async fn open(
    state: &AuthState,
    mut consent: NewConsent,
) -> Result<Response, StoreError> {
    let browser = random_secret();
    consent.browser_sha256 = hash_secret(&browser);
    let id = state.store.save_consent(consent, state.now()).await?;
    let mut response = redirect(&state.url(&format!("/oauth/consent/{id}")));
    response.headers_mut().append(
        header::SET_COOKIE,
        pages::set_cookie(
            &cookie_name(state, &id),
            &browser,
            "Lax",
            CONSENT_LIFETIME.whole_seconds(),
            state.https(),
        ),
    );
    Ok(response)
}

fn gone() -> Response {
    pages::error(
        StatusCode::BAD_REQUEST,
        "This page has expired",
        "It was already used, is more than 10 minutes old, or was opened in a browser that \
         didn't start the sign-in. Start again from your application.",
    )
}

fn database_failed(e: &StoreError) -> Response {
    error!(error = %e, "the store failed on the consent pages");
    pages::error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Something went wrong",
        "Sekisho couldn't finish this step. Try again.",
    )
}

/// The consent this browser is deciding, and its form token.
struct Open {
    id: String,
    request: NewConsent,
    approved: bool,
    env: EnvName,
    token: String,
    /// The visit; [`Open::person`] has whose it is.
    visitor: AuditContext,
}

impl Open {
    /// The visit by the person deciding: this browser is theirs.
    async fn person(&self, state: &AuthState) -> AuditContext {
        known(state, self.request.user, &self.visitor).await
    }

    /// Records that the client got nothing, for `reason`.
    async fn refused(&self, state: &AuthState, reason: &'static str) {
        let about = about_consent(state, &self.request).await;
        let ctx = self.person(state).await;
        let event = consent_event(&self.request, Some(reason), state.now(), &about, &ctx);
        consent_refused(state, event);
    }

    /// The consent was answered or ran out while this page was open.
    async fn gone(&self, state: &AuthState) -> Response {
        self.refused(state, "expired").await;
        gone()
    }
}

/// Records that the client a person signed in for is gone, so there is nobody
/// to approve. `ctx` is the visit as that person's.
pub(crate) async fn client_gone(state: &AuthState, request: &NewConsent, ctx: &AuditContext) {
    let about = about_consent(state, request).await;
    let event = consent_event(request, Some("not_found"), state.now(), &about, ctx);
    consent_refused(state, event);
}

/// What a record says of a consent besides the request itself. An environment
/// that can't be read is left out.
async fn about_consent(state: &AuthState, request: &NewConsent) -> ConsentAbout {
    let environment = match parse_mcp_resource(state.cache.gateway_url(), &request.resource) {
        Some(name) => state.store.get_environment(&name).await.ok(),
        None => None,
    };
    ConsentAbout {
        registered: clients::kind_of(&request.client_id).as_str(),
        environment: environment.map(|env| EnvRef {
            id: env.id,
            name: env.spec.name.to_string(),
        }),
    }
}

async fn load(
    state: &AuthState,
    headers: &HeaderMap,
    extensions: &Extensions,
    id: String,
) -> Result<Open, Box<Response>> {
    let visitor = visitor(state, headers, extensions);
    let consent = match state.store.consent(&id, state.now()).await {
        Ok(Some(consent)) => consent,
        Ok(None) => {
            let event = visitor
                .event("account.client_denied", Outcome::Failure, state.now())
                .with_reason("expired");
            consent_refused(state, event);
            return Err(Box::new(gone()));
        }
        Err(e) => return Err(Box::new(database_failed(&e))),
    };
    let Some(cookie) = pages::cookie(headers, &cookie_name(state, &id))
        .filter(|c| verify_secret(c, &consent.request.browser_sha256))
    else {
        warn!("a consent page was opened without its browser's cookie");
        // Whoever this is, it isn't shown to be the person who signed in.
        let about = about_consent(state, &consent.request).await;
        let reason = Some("other_browser");
        let event = consent_event(&consent.request, reason, state.now(), &about, &visitor);
        consent_refused(state, event);
        return Err(Box::new(gone()));
    };
    let Some(env) = parse_mcp_resource(state.cache.gateway_url(), &consent.request.resource) else {
        return Err(Box::new(gone()));
    };
    Ok(Open {
        token: form_token(cookie),
        id,
        request: consent.request,
        approved: consent.approved,
        env,
        visitor,
    })
}

/// One form for these buttons, with the page's token.
fn buttons(state: &AuthState, open: &Open, buttons: &[(&str, &str)]) -> String {
    let buttons: Vec<String> = buttons
        .iter()
        .map(|(value, label)| {
            format!("<button type=\"submit\" name=\"decision\" value=\"{value}\">{label}</button>")
        })
        .collect();
    format!(
        "<form method=\"post\" action=\"{action}\">\n\
         <input type=\"hidden\" name=\"csrf\" value=\"{token}\">\n\
         <p>{buttons}</p>\n</form>",
        action = escape(&state.url(&format!("/oauth/consent/{}", open.id))),
        token = escape(&open.token),
        buttons = buttons.join(" "),
    )
}

/// The same answer for an environment that doesn't exist and one the person
/// can't use, or `None` when they may use it.
async fn refusal(state: &AuthState, open: &Open) -> Option<Response> {
    match may_use(&state.store, open.request.user, &open.env).await {
        Ok(true) => None,
        Ok(false) => {
            open.refused(state, "no_access").await;
            Some(pages::page(
                StatusCode::FORBIDDEN,
                "No access",
                &format!(
                    "<p>You can&#39;t use the environment <strong>{env}</strong>: it \
                     doesn&#39;t exist, or your account has no access to it.</p>\n{form}",
                    env = escape(open.env.as_str()),
                    form = buttons(state, open, &[("leave", "Back to the application")]),
                ),
            ))
        }
        Err(e) => Some(database_failed(&e)),
    }
}

/// What the approval page says about the client itself.
fn about(client: &Client) -> String {
    let mut about = String::new();
    if client.kind == ClientKind::MetadataDocument
        && let Some(host) = Url::parse(&client.id)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
    {
        about.push_str(&format!(
            "<p>Its name comes from a document at <strong>{}</strong>. Sekisho can&#39;t check \
             the name.</p>\n",
            escape(&host)
        ));
    }
    if !client.redirects().iter().any(|r| r.starts_with("https://")) {
        about.push_str(
            "<p><strong>Any program on this computer can claim to be it.</strong> Approve only a \
             sign-in you started yourself.</p>\n",
        );
    }
    about
}

/// `GET /oauth/consent/{id}`: the approval page.
pub(crate) async fn page(
    State(state): State<AuthState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    extensions: Extensions,
) -> Response {
    let open = match load(&state, &headers, &extensions, id).await {
        Ok(open) => open,
        Err(response) => return *response,
    };
    if open.approved {
        return redirect(&state.url(&format!("/oauth/consent/{}/connect", open.id)));
    }
    if let Some(response) = refusal(&state, &open).await {
        return response;
    }
    let client = match clients::resolve(&state, &open.request.client_id).await {
        Ok(Some(client)) => client,
        Ok(None) => return open.gone(&state).await,
        Err(e) => {
            warn!(error = %e, "couldn't look up a client");
            return pages::error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Try again",
                "Sekisho couldn't read the application's details. Reload this page.",
            );
        }
    };
    let email = match state.store.user(&open.request.user).await {
        Ok(user) => user.email,
        Err(e) => return database_failed(&e),
    };
    let host = Url::parse(&open.request.redirect_uri)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default();
    pages::page(
        StatusCode::OK,
        TITLE,
        &format!(
            "<p><strong>{client_name}</strong> asks to use the MCP tools of the environment \
             <strong>{env}</strong> as <strong>{email}</strong>.</p>\n\
             <p>The answer goes to <strong>{host}</strong>.</p>\n{about}{form}",
            client_name = escape(&open.request.client_name),
            env = escape(open.env.as_str()),
            email = escape(&email),
            host = escape(&host),
            about = about(&client),
            form = buttons(&state, &open, &[("approve", "Approve"), ("deny", "Deny")]),
        ),
    )
}

/// `GET /oauth/consent/{id}/connect`: the servers to connect, after approval.
pub(crate) async fn connect(
    State(state): State<AuthState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    extensions: Extensions,
) -> Response {
    let open = match load(&state, &headers, &extensions, id).await {
        Ok(open) => open,
        Err(response) => return *response,
    };
    if !open.approved {
        return pages::error(
            StatusCode::FORBIDDEN,
            "Approve first",
            "Approve the application before connecting anything.",
        );
    }
    if let Some(response) = refusal(&state, &open).await {
        return response;
    }
    let servers = match state
        .consent_servers
        .list(open.request.user, &open.env)
        .await
    {
        Ok(servers) => servers,
        Err(e) => return database_failed(&e),
    };
    // A connection made from here comes back here.
    let items: String = servers
        .into_iter()
        .map(|mut server| {
            server.connect_url = server
                .connect_url
                .map(|url| format!("{url}?consent={}", open.id));
            item(&server)
        })
        .collect();
    pages::page(
        StatusCode::OK,
        "Connect your accounts",
        &format!(
            "<p>These servers act with your own account. Connecting is optional: you can do it \
             later.</p>\n<ul>\n{items}</ul>\n{form}",
            form = buttons(
                &state,
                &open,
                &[("continue", "Continue"), ("deny", "Cancel")]
            ),
        ),
    )
}

fn item(server: &ConsentServer) -> String {
    let state = match &server.connect_url {
        _ if server.connected => "connected".to_owned(),
        Some(url) => format!("<a href=\"{}\">Connect</a>", escape(url)),
        None => "not connected".to_owned(),
    };
    let scopes = if server.scopes.is_empty() {
        "Sekisho names no scopes: the server chooses them.".to_owned()
    } else {
        let scopes: Vec<String> = server
            .scopes
            .iter()
            .map(|s| format!("<code>{}</code>", escape(s)))
            .collect();
        format!("Sekisho asks for {}.", scopes.join(", "))
    };
    format!(
        "<li><strong>{}</strong>: {state}<br>{scopes}</li>\n",
        escape(&server.label)
    )
}

/// `POST /oauth/consent/{id}`: *Approve*, *Continue* or *Deny*, or back from
/// the page that says the person has no access.
pub(crate) async fn decide(
    State(state): State<AuthState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    extensions: Extensions,
    body: Bytes,
) -> Response {
    let open = match load(&state, &headers, &extensions, id).await {
        Ok(open) => open,
        Err(response) => return *response,
    };
    let Ok(params) = form(&headers, &body) else {
        return gone();
    };
    if !params
        .get("csrf")
        .is_some_and(|field| verify_secret(field, &hash_secret(&open.token)))
    {
        info!("a consent came without its own form's token");
        return pages::error(
            StatusCode::FORBIDDEN,
            "This form has expired",
            "This page only accepts its own form. Reload it.",
        );
    }
    match params.get("decision") {
        Some("deny") => deny(&state, &open).await,
        Some("leave") => leave(&state, &open).await,
        Some("approve") if !open.approved => approve(&state, &open).await,
        Some("continue") if open.approved => match refusal(&state, &open).await {
            Some(response) => response,
            None => issue(&state, &open).await,
        },
        _ => gone(),
    }
}

/// The page's last answer: its cookie goes with it.
fn done(state: &AuthState, open: &Open, mut response: Response) -> Response {
    response.headers_mut().append(
        header::SET_COOKIE,
        pages::set_cookie(&cookie_name(state, &open.id), "", "Lax", 0, state.https()),
    );
    response
}

/// Back to the application, with nothing for it.
fn denied(state: &AuthState, open: &Open) -> Response {
    done(
        state,
        open,
        to_client(
            state,
            &open.request.redirect_uri,
            &[("error", "access_denied")],
            open.request.client_state.as_deref(),
        ),
    )
}

async fn deny(state: &AuthState, open: &Open) -> Response {
    let about = about_consent(state, &open.request).await;
    let ctx = open.person(state).await;
    match state
        .store
        .delete_consent(&open.id, state.now(), &about, &ctx)
        .await
    {
        Ok(true) => denied(state, open),
        Ok(false) => open.gone(state).await,
        Err(e) => database_failed(&e),
    }
}

/// Leaves the page that says the person has no access, which is on record
/// already. Someone who has access by now is denying the client.
async fn leave(state: &AuthState, open: &Open) -> Response {
    match may_use(&state.store, open.request.user, &open.env).await {
        Ok(true) => return deny(state, open).await,
        Ok(false) => {}
        Err(e) => return database_failed(&e),
    }
    match state.store.leave_consent(&open.id).await {
        Ok(true) => denied(state, open),
        Ok(false) => gone(),
        Err(e) => database_failed(&e),
    }
}

async fn approve(state: &AuthState, open: &Open) -> Response {
    if let Some(response) = refusal(state, open).await {
        return response;
    }
    let about = about_consent(state, &open.request).await;
    let ctx = open.person(state).await;
    match state
        .store
        .approve_consent(&open.id, state.now(), &about, &ctx)
        .await
    {
        Ok(true) => {}
        Ok(false) => return open.gone(state).await,
        Err(e) => return database_failed(&e),
    }
    info!(user = %open.request.user, client = %open.request.client_id, env = %open.env,
        "approved an MCP client");
    match state
        .consent_servers
        .list(open.request.user, &open.env)
        .await
    {
        Ok(servers) if servers.is_empty() => issue(state, open).await,
        Ok(_) => redirect(&state.url(&format!("/oauth/consent/{}/connect", open.id))),
        Err(e) => database_failed(&e),
    }
}

/// Takes the approved consent, so it can't be replayed, and only then makes
/// the code.
async fn issue(state: &AuthState, open: &Open) -> Response {
    let request = match state
        .store
        .take_approved_consent(&open.id, state.now())
        .await
    {
        Ok(Some(request)) => request,
        Ok(None) => return open.gone(state).await,
        Err(e) => return database_failed(&e),
    };
    let grant = CodeGrant {
        client_id: request.client_id,
        redirect_uri: request.redirect_uri.clone(),
        code_challenge: request.code_challenge,
        user: request.user,
        resource: Some(request.resource),
    };
    let client_state = request.client_state.as_deref();
    let response = match state.store.save_code(grant, state.now()).await {
        Ok(code) => to_client(
            state,
            &request.redirect_uri,
            &[("code", &code)],
            client_state,
        ),
        Err(e) => {
            error!(user = %request.user, error = %e, "couldn't make an authorisation code");
            to_client(
                state,
                &request.redirect_uri,
                &[("error", "server_error")],
                client_state,
            )
        }
    };
    done(state, open, response)
}
