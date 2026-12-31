//! Finding out whether a server signs people in (D261), by asking it
//! without a credential.

use http::Method;
use http::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, WWW_AUTHENTICATE};
use sekisho_catalog::model::SignIn;
use sekisho_core::audit::{Actor, AuditContext, AuditEvent, Outcome, Target};
use sekisho_core::tool_defs::ToolDef;
use sekisho_outbound::{Fetched, is_own_address};
use sekisho_store::{ProbeTarget, RemoteServer, ServerState, StoreError};
use serde_json::{Value, json};
use time::OffsetDateTime;
use url::Url;
use uuid::Uuid;

use crate::McpState;
use crate::discovery::{LIMIT, discover, parse_challenge};

const PROTOCOL: &str = "2026-07-28";
const BEFORE: &str = "2025-11-25";
const SESSION: &str = "mcp-session-id";

/// Checks every server that is due.
pub async fn check_due(s: &McpState) -> Result<(), StoreError> {
    let refused = s.store.refused_servers().await?;
    for server in s.store.due_checks(OffsetDateTime::now_utc()).await? {
        let spec = &server.spec;
        let settled =
            spec.sign_in != SignIn::Auto || spec.static_oauth || spec.oauth_scopes.is_some();
        let state = if !settled {
            check(s, &server).await
        } else if refused.contains(&(server.entry, server.url.clone())) {
            // The entry says how people sign in, but a refusal recorded before
            // it did still keeps the server out, until its address passes.
            match reachable(s, &server).await {
                Ok(_) => {
                    // Not `record_check`: the check stays due, so an entry
                    // that goes back to `auto` is asked in the next round.
                    s.store
                        .record_server_state(server.entry, &server.url, &ServerState::Unknown)
                        .await?;
                    continue;
                }
                Err(why) => ServerState::Unsupported(why),
            }
        } else {
            continue;
        };
        if let ServerState::Unsupported(why) = &state {
            tracing::warn!(server = %server.key.name, source = %server.key.source, reason = %why,
                "an MCP server failed the check of its host and address");
        }
        s.store
            .record_check(server.entry, &server.url, &state, OffsetDateTime::now_utc())
            .await?;
    }
    Ok(())
}

/// How many servers are asked at once. A server that hangs costs the
/// outbound timeout (30 s), so a round of many must not wait for them one
/// after another.
const PROBES_AT_ONCE: usize = 8;

/// Probes the tools of every server whose entry needs no sign-in and that is
/// due (not probed in `every`), and keeps what each lists, all of it or none
/// (D339). The agents' read-only default and the grants' freshness come from
/// these probes. A server that fails, or whose result can't be stored, is
/// recorded and counted (a moved one is asked less often); the others go on.
/// Only the claim of the servers that are due is an error.
pub async fn probe_tools_due(s: &McpState, every: time::Duration) -> Result<(), StoreError> {
    let now = OffsetDateTime::now_utc();
    let mut due = s.store.claim_tool_probes(now, every).await?.into_iter();
    let mut running = tokio::task::JoinSet::new();
    loop {
        while running.len() < PROBES_AT_ONCE {
            let Some(target) = due.next() else {
                break;
            };
            let s = s.clone();
            running.spawn(async move { probe_one(&s, target).await });
        }
        let Some(done) = running.join_next().await else {
            return Ok(());
        };
        if let Err(error) = done {
            tracing::error!(%error, "a probe of an MCP server's tools stopped");
        }
    }
}

/// One server: asks it, keeps what it listed, or says why not.
async fn probe_one(s: &McpState, target: ProbeTarget) {
    let mut name = None;
    let outcome = match s.store.remote_server(target.entry_id).await {
        Ok(Some(server)) => {
            name = Some(server.key.name.to_string());
            let listed = probe_tools(s, &server, &target.headers).await;
            match listed {
                Ok(tools) => s
                    .store
                    .record_probe(
                        target.entry_id,
                        &server.url,
                        &tools,
                        OffsetDateTime::now_utc(),
                        &AuditContext::system(),
                    )
                    .await
                    .map_err(|error| {
                        let reason = format!("what it listed could not be kept: {error}");
                        ("not_kept", reason)
                    }),
                Err(failed) => Err(failed),
            }
        }
        Ok(None) => return,
        Err(error) => Err((
            "entry_unreadable",
            format!("the server could not be read: {error}"),
        )),
    };
    if let Err((why, reason)) = outcome {
        tracing::warn!(
            entry = %target.entry_id,
            reason = %reason,
            "a server's tools could not be listed; what was kept stays as it was"
        );
        // The record says why in one word: the reason may quote the server.
        if let Some(audit) = &s.audit {
            audit.submit(
                AuditEvent::new(
                    "tool_probe.failed",
                    Outcome::Failure,
                    Actor::system(),
                    OffsetDateTime::now_utc(),
                )
                .with_target(Target {
                    kind: "mcp_server",
                    id: Some(target.entry_id.to_string()),
                    name,
                })
                .with_details(json!({ "why": why })),
            );
        }
        if let Err(error) = s
            .store
            .probe_failed(target.entry_id, OffsetDateTime::now_utc())
            .await
        {
            tracing::error!(%error, entry = %target.entry_id, "noting a failed probe failed");
        }
    }
}

/// An entry's fixed headers, or which part of one is not valid. A value may be
/// more than ASCII, as the gateway sends it, so it isn't read with `from_str`,
/// which refuses that.
pub(crate) fn fixed_headers(fixed: &[(String, String)]) -> Result<HeaderMap, &'static str> {
    let mut headers = HeaderMap::new();
    for (name, value) in fixed {
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| "name")?;
        let value = HeaderValue::from_bytes(value.as_bytes()).map_err(|_| "value")?;
        headers.insert(name, value);
    }
    Ok(headers)
}

async fn probe_tools(
    s: &McpState,
    server: &RemoteServer,
    fixed: &[(String, String)],
) -> Result<Vec<ToolDef>, (&'static str, String)> {
    let url = reachable(s, server)
        .await
        .map_err(|why| ("unreachable", why))?;
    let headers = fixed_headers(fixed).map_err(|what| {
        (
            "invalid_header",
            format!("a fixed header {what} is not valid"),
        )
    })?;
    list_tools(s, &url, server.allow_private, headers)
        .await
        .map_err(|e| (e.word(), e.to_string()))
}

/// A real call was refused with this `WWW-Authenticate`. Turns sign-in on
/// when the server's metadata is good, and says whether it did.
pub async fn challenged(s: &McpState, entry: Uuid, header: &str) -> Result<bool, StoreError> {
    let Some(server) = s.store.remote_server(entry).await? else {
        return Ok(false);
    };
    if server.spec.sign_in == SignIn::None {
        return Ok(false);
    }
    let (Ok(url), Some(challenge)) = (Url::parse(&server.url), parse_challenge(header)) else {
        return Ok(false);
    };
    // A bare challenge names no metadata: the well-known ones are asked.
    if let Err(e) = discover(&s.outbound, &url, server.allow_private, Some(&challenge)).await {
        tracing::debug!(server = %server.key.name, reason = %e, "a challenge without metadata");
        return Ok(false);
    }
    s.store.record_challenge(entry, &server.url).await?;
    Ok(true)
}

/// The server's URL, once it is known to be somewhere Sekisho may ask:
/// resolvable, allowed and not Sekisho's own. Why not, otherwise.
async fn reachable(s: &McpState, server: &RemoteServer) -> Result<Url, String> {
    let url = Url::parse(&server.url).map_err(|_| "its URL can't be read".to_owned())?;
    let (Some(host), Some(port)) = (url.host(), url.port_or_known_default()) else {
        return Err("its URL has no host".into());
    };
    let found =
        sekisho_store::address::resolve_checked(&host.to_owned(), port, server.allow_private)
            .await?;
    let addresses: Vec<_> = found.iter().map(|a| a.ip()).collect();
    if is_own_address(&url, &addresses, &s.own) {
        return Err("it is one of Sekisho's own addresses".into());
    }
    Ok(url)
}

/// One server, now.
async fn check(s: &McpState, server: &RemoteServer) -> ServerState {
    let url = match reachable(s, server).await {
        Ok(url) => url,
        Err(why) => return ServerState::Unsupported(why),
    };
    match ask(s, &url, server.allow_private).await {
        Asked::Open => ServerState::None,
        Asked::Refused(header) => {
            let challenge = header.as_deref().and_then(parse_challenge);
            match discover(&s.outbound, &url, server.allow_private, challenge.as_ref()).await {
                Ok(_) => ServerState::OAuth,
                Err(e) => {
                    tracing::info!(server = %server.key.name, reason = %e,
                        "a server refuses callers but has no usable sign-in");
                    ServerState::Unknown
                }
            }
        }
        Asked::Forbidden(_) | Asked::Unclear => ServerState::Unknown,
    }
}

pub(crate) enum Asked {
    Open,
    /// A 401, with its `WWW-Authenticate`.
    Refused(Option<String>),
    /// A 403 to a call that carried a credential, with its
    /// `WWW-Authenticate`.
    Forbidden(Option<String>),
    Unclear,
}

struct Session<'a> {
    s: &'a McpState,
    url: &'a Url,
    allow_private: bool,
    id: Option<HeaderValue>,
    /// The `MCP-Protocol-Version` header: none before `initialize`.
    version: Option<&'static str>,
    /// Sent with every request: a person's credential and the entry's fixed
    /// headers. None for the question that finds out whether sign-in is
    /// needed.
    credentials: HeaderMap,
    /// What the server said in `instructions` when it started the session.
    instructions: Option<String>,
}

impl Session<'_> {
    fn headers(&self) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/event-stream"),
        );
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        if let Some(version) = self.version {
            headers.insert("mcp-protocol-version", HeaderValue::from_static(version));
        }
        if let Some(id) = &self.id {
            headers.insert(SESSION, id.clone());
        }
        for (name, value) in &self.credentials {
            headers.insert(name.clone(), value.clone());
        }
        headers
    }

    async fn post(&mut self, method: &str, body: Value) -> Result<Fetched, Asked> {
        let mut headers = self.headers();
        if let Ok(value) = HeaderValue::from_str(method) {
            headers.insert("mcp-method", value);
        }
        let fetched = self
            .s
            .outbound
            .send(
                Method::POST,
                self.url,
                self.allow_private,
                headers,
                Some(body.to_string().into_bytes()),
                LIMIT,
            )
            .await
            .map_err(|_| Asked::Unclear)?;
        let challenge = || {
            fetched
                .headers
                .get(WWW_AUTHENTICATE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        if fetched.status == 401 {
            return Err(Asked::Refused(challenge()));
        }
        if fetched.status == 403 && !self.credentials.is_empty() {
            return Err(Asked::Forbidden(challenge()));
        }
        if let Some(id) = fetched.headers.get(SESSION) {
            self.id = Some(id.clone());
        }
        Ok(fetched)
    }

    /// Whether a request succeeded.
    async fn call(&mut self, method: &str, params: Value) -> Result<bool, Asked> {
        Ok(self.request(method, params).await?.is_some())
    }

    /// What a request answered, if it succeeded.
    async fn request(&mut self, method: &str, params: Value) -> Result<Option<Value>, Asked> {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let fetched = self.post(method, body).await?;
        let result = (fetched.status == 200)
            .then(|| result_of(&fetched.body))
            .flatten();
        if matches!(method, "initialize" | "server/discover")
            && let Some(result) = &result
        {
            self.instructions = result
                .get("instructions")
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
        Ok(result)
    }

    async fn end(&mut self) {
        if self.id.is_some() {
            let headers = self.headers();
            let request = self.s.outbound.send(
                Method::DELETE,
                self.url,
                self.allow_private,
                headers,
                None,
                LIMIT,
            );
            let _ = request.await;
        }
    }
}

/// A JSON-RPC result, plain or as one server-sent event.
fn result_of(body: &[u8]) -> Option<Value> {
    let result = |text: &[u8]| {
        serde_json::from_slice::<Value>(text)
            .ok()
            .and_then(|mut v| v.get_mut("result").map(Value::take))
    };
    result(body).or_else(|| {
        String::from_utf8_lossy(body)
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .find_map(|data| result(data.trim().as_bytes()))
    })
}

/// `server/discover`, else `initialize`, then `tools/list`: some servers
/// only refuse the listing.
async fn ask(s: &McpState, url: &Url, allow_private: bool) -> Asked {
    ask_with(s, url, allow_private, HeaderMap::new()).await.0
}

/// [`ask`] with `credentials` sent on every request, and what the server
/// said in `instructions` when it started the session.
pub(crate) async fn ask_with(
    s: &McpState,
    url: &Url,
    allow_private: bool,
    credentials: HeaderMap,
) -> (Asked, Option<String>) {
    let mut session = Session {
        s,
        url,
        allow_private,
        id: None,
        version: Some(PROTOCOL),
        credentials,
        instructions: None,
    };
    let asked = exchange(&mut session).await;
    session.end().await;
    (
        asked.unwrap_or_else(|refused| refused),
        session.instructions.take(),
    )
}

async fn exchange(session: &mut Session<'_>) -> Result<Asked, Asked> {
    let Some(listing) = begin(session).await? else {
        return Ok(Asked::Unclear);
    };
    Ok(if session.call("tools/list", listing).await? {
        Asked::Open
    } else {
        Asked::Unclear
    })
}

/// Starts the session: `server/discover`, else `initialize`. The parameters
/// every later request of the session carries, or none when the server
/// didn't answer either.
async fn begin(session: &mut Session<'_>) -> Result<Option<Value>, Asked> {
    let client = json!({ "name": "sekisho", "version": env!("CARGO_PKG_VERSION") });
    // 2026-07-28 says who is asking in each request.
    let meta = json!({ "_meta": {
        "io.modelcontextprotocol/protocolVersion": PROTOCOL,
        "io.modelcontextprotocol/clientInfo": client,
        "io.modelcontextprotocol/clientCapabilities": {},
    } });
    let listing = meta.clone();
    if session.call("server/discover", meta).await? {
        return Ok(Some(listing));
    }
    session.version = None;
    let params = json!({
        "protocolVersion": BEFORE,
        "capabilities": {},
        "clientInfo": client,
    });
    if !session.call("initialize", params).await? {
        return Ok(None);
    }
    session.version = Some(BEFORE);
    let notice = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    session.post("notifications/initialized", notice).await?;
    Ok(Some(json!({})))
}

/// The most pages of `tools/list` a probe follows.
pub const MAX_PAGES: usize = 20;

/// The most tools a probe keeps. A server with more fails the probe.
pub const MAX_TOOLS: usize = 2_000;

/// Why a probe of a server's tools kept nothing.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ToolsError {
    /// The server wants a sign-in; agents can't sign in, so it has no tools
    /// for them.
    #[error("the server asks for a sign-in")]
    SignIn,
    #[error("the server could not be asked for its tools")]
    Unreachable,
    #[error("more than {MAX_PAGES} pages of tools")]
    TooManyPages,
    #[error("more than {MAX_TOOLS} tools")]
    TooManyTools,
    #[error("a page of tools could not be read: {0}")]
    Unreadable(String),
}

impl ToolsError {
    /// The same in one word, without anything the server said.
    fn word(&self) -> &'static str {
        match self {
            ToolsError::SignIn => "sign_in",
            ToolsError::Unreachable => "unreachable",
            ToolsError::TooManyPages => "too_many_pages",
            ToolsError::TooManyTools => "too_many_tools",
            ToolsError::Unreadable(_) => "unreadable",
        }
    }
}

/// Every tool the server lists, page after page by `nextCursor`, asked
/// without a person's credential (the entry's own fixed `headers` are the
/// only ones sent). All or nothing: a server that is over the caps, a page
/// that is not understood, a repeated name or any failure is an error and
/// nothing is to be stored from it.
pub async fn list_tools(
    s: &McpState,
    url: &Url,
    allow_private: bool,
    headers: HeaderMap,
) -> Result<Vec<ToolDef>, ToolsError> {
    let mut session = Session {
        s,
        url,
        allow_private,
        id: None,
        version: Some(PROTOCOL),
        credentials: headers,
        instructions: None,
    };
    let listed = pages(&mut session).await;
    session.end().await;
    listed
}

async fn pages(session: &mut Session<'_>) -> Result<Vec<ToolDef>, ToolsError> {
    let refused = |asked: Asked| match asked {
        Asked::Refused(_) | Asked::Forbidden(_) => ToolsError::SignIn,
        Asked::Open | Asked::Unclear => ToolsError::Unreachable,
    };
    let Some(first) = begin(session).await.map_err(refused)? else {
        return Err(ToolsError::Unreachable);
    };
    let mut tools: Vec<ToolDef> = Vec::new();
    let mut names = std::collections::HashSet::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut params = first.clone();
        if let Some(cursor) = &cursor {
            params["cursor"] = Value::String(cursor.clone());
        }
        let result = session
            .request("tools/list", params)
            .await
            .map_err(refused)?
            .ok_or(ToolsError::Unreachable)?;
        let page = result
            .get("tools")
            .and_then(Value::as_array)
            .ok_or_else(|| ToolsError::Unreadable("no list of tools".into()))?;
        for tool in page {
            let tool = ToolDef::from_json(tool).map_err(ToolsError::Unreadable)?;
            if !names.insert(tool.name.clone()) {
                return Err(ToolsError::Unreadable(format!(
                    "{:?} is listed twice",
                    tool.name
                )));
            }
            tools.push(tool);
            if tools.len() > MAX_TOOLS {
                return Err(ToolsError::TooManyTools);
            }
        }
        match result.get("nextCursor") {
            None | Some(Value::Null) => return Ok(tools),
            Some(Value::String(next)) if !next.is_empty() => cursor = Some(next.clone()),
            Some(_) => return Err(ToolsError::Unreadable("a cursor that is no text".into())),
        }
    }
    Err(ToolsError::TooManyPages)
}
