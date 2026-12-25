//! Connecting a person's account to an MCP server (D258, D259), in their
//! browser: a one-time link, a sign-in at Dex that must be the link's own
//! person, then the server's sign-in or Sekisho's form for their header.

use async_trait::async_trait;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, RawQuery, State};
use axum::http::{Extensions, HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use sekisho_core::audit::AuditContext;
use sekisho_core::keys::{hash_secret, random_secret, verify_secret};
use sekisho_core::names::EnvName;
use sekisho_core::secret::Secret;
use sekisho_mcp::flow::{self, Answer};
use sekisho_mcp::{About, ConnectError, McpState};
use sekisho_store::{
    CONNECT_LINK_LIFETIME, ConnectFlow, ConnectLink, ConnectionKey, EntryKey, EnvServer,
    NewConnection, ScopeCap, ServerSignIn, StoreError,
};
use serde::{Deserialize, Serialize};
use tracing::{error, info, warn};
use url::form_urlencoded;
use uuid::Uuid;

use crate::AuthState;
use crate::consent::{ConsentServer, ConsentServers, may_use};
use crate::oauth::{redirect, s256, to_dex};
use crate::pages::{self, escape};
use crate::refusals::{known, visitor};
use crate::tokens::form;

const TITLE: &str = "Connect your account";
/// The longest header value a person may save.
const MAX_VALUE: usize = 4096;
/// What the Dex sign-in is recorded as being for.
const CLIENT: &str = "connect";

fn query(raw: Option<String>) -> impl Fn(&str) -> Option<String> {
    let pairs: Vec<(String, String)> = form_urlencoded::parse(raw.unwrap_or_default().as_bytes())
        .into_owned()
        .collect();
    move |name| {
        pairs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    }
}

fn gone() -> Response {
    pages::error(
        StatusCode::BAD_REQUEST,
        "This link has expired",
        "It was already used, is more than 10 minutes old, or was opened in a browser that \
         didn't start it. Ask for a new link.",
    )
}

fn failed(e: &StoreError) -> Response {
    error!(error = %e, "the store failed while connecting");
    pages::error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Something went wrong",
        "Sekisho couldn't finish this step. Ask for a new link.",
    )
}

fn refused(e: ConnectError) -> Response {
    let status = match &e {
        ConnectError::Store(e) => return failed(e),
        ConnectError::NoSuchServer => StatusCode::NOT_FOUND,
        _ => StatusCode::BAD_REQUEST,
    };
    info!(reason = %e, "a connection wasn't made");
    pages::error(status, "Not connected", &e.to_string())
}

/// One visit to these pages: who it is by, and what it is about, as far as
/// they are known. Its answers that connect nothing are recorded
/// (`account.connect_refused`).
struct Visit<'a> {
    state: &'a AuthState,
    ctx: AuditContext,
    person: Option<Uuid>,
    server: Option<(EntryKey, String)>,
}

impl<'a> Visit<'a> {
    fn new(state: &'a AuthState, ctx: AuditContext) -> Self {
        Self {
            state,
            ctx,
            person: None,
            server: None,
        }
    }

    fn about(&self) -> About<'_> {
        About {
            person: self.person,
            server: self.server.as_ref().map(|(key, url)| (key, url.as_str())),
        }
    }

    async fn record(&self, why: &ConnectError) {
        let connections = &self.state.connections;
        connections
            .connect_failed(why, self.about(), &self.ctx)
            .await;
    }

    async fn refused(&self, why: ConnectError) -> Response {
        self.record(&why).await;
        refused(why)
    }

    async fn gone(&self) -> Response {
        self.record(&ConnectError::Gone).await;
        gone()
    }

    async fn other_browser(&self) -> Response {
        self.record(&ConnectError::OtherBrowser).await;
        gone()
    }

    /// Whose account and which server a link is for. A server that is gone
    /// stays unnamed.
    async fn is_about(&mut self, person: Uuid, entry: Uuid) -> Result<(), StoreError> {
        self.person = Some(person);
        self.server = self
            .state
            .store
            .remote_server(entry)
            .await?
            .map(|server| (server.key, server.url));
        Ok(())
    }
}

/// `GET /connect/{token}`: to Dex. The link is used only once the person is
/// known.
pub(crate) async fn open(
    State(state): State<AuthState>,
    Path(token): Path<String>,
    headers: HeaderMap,
    extensions: Extensions,
    RawQuery(raw): RawQuery,
) -> Response {
    match state.store.connect_link(&token, state.now()).await {
        Ok(Some(_)) => {}
        Ok(None) => {
            let visit = Visit::new(&state, visitor(&state, &headers, &extensions));
            return visit.gone().await;
        }
        Err(e) => return failed(&e),
    }
    let flow = sekisho_store::AuthFlow::Connect {
        link: hash_secret(&token),
        consent: query(raw)("consent"),
    };
    match to_dex(&state, CLIENT, flow).await {
        Ok(mut response) => {
            remember(&state, &mut response, &token);
            response
        }
        Err(e) => failed(&e),
    }
}

/// A short name for a cookie that belongs to `secret`.
fn cookie_for(state: &AuthState, kind: &str, secret: &str) -> String {
    let short: String = hash_secret(secret)[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    pages::cookie_name(&format!("sekisho_{kind}_{short}"), state.https())
}

fn set(state: &AuthState, response: &mut Response, name: &str, value: &str, seconds: i64) {
    response.headers_mut().append(
        header::SET_COOKIE,
        pages::set_cookie(name, value, "Lax", seconds, state.https()),
    );
}

/// The Dex callback knows only the link's hash, and the header form's URL
/// holds the link: the browser keeps it meanwhile.
fn remember(state: &AuthState, response: &mut Response, token: &str) {
    let hex: String = hash_secret(token)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let name = pages::cookie_name(&format!("sekisho_link_{}", &hex[..16]), state.https());
    set(
        state,
        response,
        &name,
        token,
        CONNECT_LINK_LIFETIME.whole_seconds(),
    );
}

fn remembered<'a>(state: &AuthState, headers: &'a HeaderMap, link: &[u8; 32]) -> Option<&'a str> {
    let hex: String = link.iter().map(|b| format!("{b:02x}")).collect();
    let name = pages::cookie_name(&format!("sekisho_link_{}", &hex[..16]), state.https());
    pages::cookie(headers, &name).filter(|token| verify_secret(token, link))
}

/// What the header form's browser is connecting.
#[derive(Serialize, Deserialize)]
struct Header {
    user: Uuid,
    entry: Uuid,
    environment: Uuid,
    url: String,
    cap: Option<Vec<String>>,
    consent: Option<String>,
}

/// The rest of a Dex sign-in that a connect link started, for `user`, who
/// `ctx` names.
pub(crate) async fn signed_in(
    state: &AuthState,
    headers: &HeaderMap,
    user: Uuid,
    link_sha256: [u8; 32],
    consent: Option<String>,
    ctx: AuditContext,
) -> Response {
    let mut visit = Visit::new(state, ctx);
    let link = match state
        .store
        .connect_link_hash(&link_sha256, state.now())
        .await
    {
        Ok(Some(link)) => link,
        Ok(None) => return visit.gone().await,
        Err(e) => return failed(&e),
    };
    if let Err(e) = visit.is_about(link.user, link.entry).await {
        return failed(&e);
    }
    if link.user != user {
        warn!(%user, "a connect link was opened by someone else");
        if let Err(e) = state
            .store
            .use_connect_link_hash(&link_sha256, state.now())
            .await
        {
            return failed(&e);
        }
        state
            .connections
            .wrong_person(visit.about(), &visit.ctx)
            .await;
        return pages::error(
            StatusCode::FORBIDDEN,
            "This link isn't yours",
            "It was made for another person's account, so nothing was connected, and it no \
             longer works. Ask for your own link.",
        );
    }
    match may_use_environment(state, user, link.environment).await {
        Ok(true) => {}
        Ok(false) => return visit.refused(ConnectError::NoSuchServer).await,
        Err(e) => return failed(&e),
    }
    // Back to the approval page only if it is this person's.
    let consent = match consent {
        Some(id) => match state.store.consent(&id, state.now()).await {
            Ok(found) => found.filter(|c| c.request.user == user).map(|_| id),
            Err(e) => return failed(&e),
        },
        None => None,
    };
    let target = match state
        .connections
        .server_of(link.environment, link.entry)
        .await
    {
        Ok(target) => target,
        Err(e) => return visit.refused(e).await,
    };
    match target.sign_in {
        ServerSignIn::OAuth => to_server(&visit, link_sha256, consent).await,
        ServerSignIn::PersonalHeader { .. } => {
            let Some(token) = remembered(state, headers, &link_sha256) else {
                return visit.other_browser().await;
            };
            to_form(state, &link, link_sha256, token, target, consent).await
        }
        _ => visit.refused(ConnectError::NotNeeded).await,
    }
}

async fn to_server(visit: &Visit<'_>, link_sha256: [u8; 32], consent: Option<String>) -> Response {
    let state = visit.state;
    let link = match state
        .store
        .use_connect_link_hash(&link_sha256, state.now())
        .await
    {
        Ok(Some(link)) => link,
        Ok(None) => return visit.gone().await,
        Err(e) => return failed(&e),
    };
    // Which records its own refusal.
    match flow::start(&state.connections, &link, link_sha256, consent, &visit.ctx).await {
        Ok(started) => {
            let mut response = redirect(started.location.as_str());
            let name = cookie_for(state, "connect", &started.state);
            set(
                state,
                &mut response,
                &name,
                &started.browser,
                CONNECT_LINK_LIFETIME.whole_seconds(),
            );
            response
        }
        Err(e) => refused(e),
    }
}

async fn to_form(
    state: &AuthState,
    link: &ConnectLink,
    link_sha256: [u8; 32],
    token: &str,
    target: EnvServer,
    consent: Option<String>,
) -> Response {
    let key = ConnectionKey {
        user: link.user,
        entry: link.entry,
        url: target.url.clone(),
        cap: target.cap.clone(),
    };
    let generation = match state.store.connection_generation(&key).await {
        Ok(generation) => generation,
        Err(e) => return failed(&e),
    };
    let kept = Header {
        user: key.user,
        entry: key.entry,
        environment: link.environment,
        url: key.url,
        cap: key.cap.0,
        consent,
    };
    let browser = random_secret();
    let flow = ConnectFlow {
        link: link_sha256,
        browser_sha256: hash_secret(&browser),
        verifier: Secret::new(""),
        issuer: String::new(),
        redirect_uri: String::new(),
        generation,
        metadata: serde_json::to_value(&kept).unwrap_or_default(),
    };
    if let Err(e) = state
        .store
        .save_connect_flow(&state.secret_box, &browser, &flow, state.now())
        .await
    {
        return failed(&e);
    }
    let mut response = redirect(&state.url(&format!("/connect/{token}/header")));
    let name = cookie_for(state, "header", token);
    set(
        state,
        &mut response,
        &name,
        &browser,
        CONNECT_LINK_LIFETIME.whole_seconds(),
    );
    response
}

/// The form this browser has open.
struct Form {
    browser: String,
    flow: ConnectFlow,
    kept: Header,
    server: EnvServer,
    header: String,
    prefix: Option<String>,
}

/// The form this visit's browser has open. The visit names its person once
/// the browser proves to be theirs.
async fn load(
    visit: &mut Visit<'_>,
    headers: &HeaderMap,
    token: &str,
) -> Result<Form, Box<Response>> {
    let state = visit.state;
    let name = cookie_for(state, "header", token);
    // Another browser, or this one after its cookie ran out with the link.
    let Some(browser) = pages::cookie(headers, &name).map(str::to_owned) else {
        return Err(Box::new(visit.gone().await));
    };
    let store = &state.store;
    let flow = match store
        .take_connect_flow(&state.secret_box, &browser, state.now())
        .await
    {
        Ok(Some(flow)) => flow,
        Ok(None) => return Err(Box::new(visit.gone().await)),
        Err(e) => return Err(Box::new(failed(&e))),
    };
    // Kept until the value is saved.
    if let Err(e) = store
        .save_connect_flow(&state.secret_box, &browser, &flow, state.now())
        .await
    {
        return Err(Box::new(failed(&e)));
    }
    if flow.link != hash_secret(token) {
        return Err(Box::new(visit.other_browser().await));
    }
    let Ok(kept) = serde_json::from_value::<Header>(flow.metadata.clone()) else {
        return Err(Box::new(visit.gone().await));
    };
    visit.ctx = known(state, kept.user, &visit.ctx).await;
    if let Err(e) = visit.is_about(kept.user, kept.entry).await {
        return Err(Box::new(failed(&e)));
    }
    // The link's own 10 minutes still count.
    match store.connect_link_hash(&flow.link, state.now()).await {
        Ok(Some(_)) => {}
        Ok(None) => return Err(Box::new(visit.gone().await)),
        Err(e) => return Err(Box::new(failed(&e))),
    }
    let server = match state
        .connections
        .server_of(kept.environment, kept.entry)
        .await
    {
        Ok(server) if server.url == kept.url => server,
        Ok(_) => return Err(Box::new(visit.gone().await)),
        Err(e) => return Err(Box::new(visit.refused(e).await)),
    };
    let ServerSignIn::PersonalHeader { name, prefix } = server.sign_in.clone() else {
        return Err(Box::new(visit.refused(ConnectError::NotNeeded).await));
    };
    Ok(Form {
        browser,
        flow,
        kept,
        server,
        header: name,
        prefix,
    })
}

fn form_token(browser: &str) -> String {
    s256(&format!("sekisho header form {browser}"))
}

fn form_page(
    state: &AuthState,
    token: &str,
    form: &Form,
    status: StatusCode,
    problem: &str,
) -> Response {
    let prefix = form
        .prefix
        .as_deref()
        .map(|p| format!(", after <code>{}</code>", escape(p)))
        .unwrap_or_default();
    pages::page(
        status,
        TITLE,
        &format!(
            "{problem}<p><strong>{server}</strong> takes your own value in the header \
             <code>{header}</code>{prefix}. Sekisho keeps it sealed and sends it only to \
             <strong>{url}</strong>.</p>\n\
             <form method=\"post\" action=\"{action}\">\n\
             <input type=\"hidden\" name=\"csrf\" value=\"{csrf}\">\n{field}\
             <p><button type=\"submit\">Save</button></p>\n</form>",
            server = escape(&form.server.target),
            header = escape(&form.header),
            url = escape(&form.server.url),
            action = escape(&state.url(&format!("/connect/{token}/header"))),
            csrf = form_token(&form.browser),
            field = pages::field("Value", "value", "password", "", "off"),
        ),
    )
}

/// `GET /connect/{token}/header`.
pub(crate) async fn header_form(
    State(state): State<AuthState>,
    Path(token): Path<String>,
    headers: HeaderMap,
    extensions: Extensions,
) -> Response {
    let mut visit = Visit::new(&state, visitor(&state, &headers, &extensions));
    match load(&mut visit, &headers, &token).await {
        Ok(form) => form_page(&state, &token, &form, StatusCode::OK, ""),
        Err(response) => *response,
    }
}

/// `POST /connect/{token}/header`: saves the value and uses the link up.
pub(crate) async fn header_save(
    State(state): State<AuthState>,
    Path(token): Path<String>,
    headers: HeaderMap,
    extensions: Extensions,
    body: Bytes,
) -> Response {
    let mut visit = Visit::new(&state, visitor(&state, &headers, &extensions));
    let open = match load(&mut visit, &headers, &token).await {
        Ok(open) => open,
        Err(response) => return *response,
    };
    let params = form(&headers, &body).ok();
    let Some(params) = params.filter(|p| {
        p.get("csrf")
            .is_some_and(|f| verify_secret(f, &hash_secret(&form_token(&open.browser))))
    }) else {
        return pages::error(
            StatusCode::FORBIDDEN,
            "This form has expired",
            "This page only accepts its own form. Reload it.",
        );
    };
    let value = params.get("value").unwrap_or_default().trim();
    if value.is_empty()
        || value.len() > MAX_VALUE
        || !value.bytes().all(|b| (0x20..0x7f).contains(&b))
    {
        let problem = pages::alert("Give at most 4 KiB of visible ASCII characters.");
        return form_page(&state, &token, &open, StatusCode::BAD_REQUEST, &problem);
    }
    match may_use_environment(&state, open.kept.user, open.kept.environment).await {
        Ok(true) => {}
        Ok(false) => return visit.refused(ConnectError::NoSuchServer).await,
        Err(e) => return failed(&e),
    }
    match state
        .store
        .use_connect_link_hash(&open.flow.link, state.now())
        .await
    {
        Ok(Some(_)) => {}
        Ok(None) => return visit.gone().await,
        Err(e) => return failed(&e),
    }
    let key = ConnectionKey {
        user: open.kept.user,
        entry: open.kept.entry,
        url: open.kept.url.clone(),
        cap: ScopeCap(open.kept.cap.clone()),
    };
    let new = NewConnection {
        access: Secret::new(value),
        refresh: None,
        expires_at: None,
        scopes: Vec::new(),
        issued_by: None,
    };
    if let Err(e) = state
        .store
        .save_connection(
            &state.secret_box,
            &key,
            new,
            open.flow.generation,
            &visit.ctx,
        )
        .await
    {
        return match e {
            StoreError::Conflict(_) => visit.refused(ConnectError::Superseded).await,
            StoreError::NotFound => visit.refused(ConnectError::NoSuchServer).await,
            e => failed(&e),
        };
    }
    if let Err(e) = state
        .store
        .take_connect_flow(&state.secret_box, &open.browser, state.now())
        .await
    {
        warn!(error = %e, "couldn't drop a used form");
    }
    info!(user = %key.user, server = %open.server.target, "saved a personal header");
    let mut response = connected(&state, &open.server.target, open.kept.consent.as_deref());
    let name = cookie_for(&state, "header", &token);
    set(&state, &mut response, &name, "", 0);
    response
}

/// Whether the person may still use the environment the link was made in.
async fn may_use_environment(
    state: &AuthState,
    user: Uuid,
    environment: Uuid,
) -> Result<bool, StoreError> {
    for env in state.store.list_environments().await? {
        if env.id == environment {
            return may_use(&state.store, user, &env.spec.name).await;
        }
    }
    Ok(false)
}

fn connected(state: &AuthState, server: &str, consent: Option<&str>) -> Response {
    match consent {
        Some(id) => redirect(&state.url(&format!("/oauth/consent/{id}/connect"))),
        None => pages::page(
            StatusCode::OK,
            "Connected",
            &format!(
                "<p><strong>{}</strong> is connected to your account. You can close this \
                 page.</p>",
                escape(server)
            ),
        ),
    }
}

/// `GET /connect/callback`: the server's answer.
pub(crate) async fn callback(
    State(state): State<AuthState>,
    headers: HeaderMap,
    extensions: Extensions,
    RawQuery(raw): RawQuery,
) -> Response {
    let get = query(raw);
    let Some(flow_state) = get("state") else {
        return gone();
    };
    let answer = Answer {
        code: get("code"),
        error: get("error"),
        iss: get("iss"),
        state: flow_state,
    };
    let name = cookie_for(&state, "connect", &answer.state);
    let cookie = pages::cookie(&headers, &name);
    let ctx = visitor(&state, &headers, &extensions);
    // Which records its own refusal.
    let mut response = match flow::finish(&state.connections, &answer, cookie, &ctx).await {
        Ok(done) => connected(&state, &done.server, done.consent.as_deref()),
        Err(e) => refused(e),
    };
    set(&state, &mut response, &name, "", 0);
    response
}

/// `GET /oauth/mcp-client.json`: Sekisho's client ID metadata document,
/// which only an HTTPS URL can be.
pub(crate) async fn client_document(State(state): State<AuthState>) -> Response {
    if !state.https() {
        return StatusCode::NOT_FOUND.into_response();
    }
    Json(sekisho_mcp::clients::metadata_document(&state.public_url)).into_response()
}

/// The environment's servers that act with a person's own account.
pub struct EnvironmentServers(pub McpState);

#[async_trait]
impl ConsentServers for EnvironmentServers {
    async fn list(&self, user: Uuid, env: &EnvName) -> Result<Vec<ConsentServer>, StoreError> {
        let store = &self.0.store;
        let id = store.get_environment(env).await?.id;
        let servers = store
            .env_servers(&[id])
            .await?
            .remove(&id)
            .and_then(Result::ok)
            .unwrap_or_default();
        let held = store.connections(user).await?;
        let mut list = Vec::new();
        for server in servers {
            if !matches!(
                server.sign_in,
                ServerSignIn::OAuth | ServerSignIn::PersonalHeader { .. }
            ) {
                continue;
            }
            let connected = sekisho_mcp::is_connected(&held, &server);
            let connect_url = if connected {
                None
            } else {
                match sekisho_mcp::connect_link(&self.0, user, env, &server.target, None).await {
                    Ok((url, _)) => Some(url.into()),
                    Err(ConnectError::Store(e)) => return Err(e),
                    Err(_) => None,
                }
            };
            list.push(ConsentServer {
                label: server.target,
                connected,
                scopes: server.cap.0.unwrap_or_default(),
                connect_url,
            });
        }
        Ok(list)
    }
}
