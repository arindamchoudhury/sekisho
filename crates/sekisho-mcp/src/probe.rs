//! Finding out whether a server signs people in (D261), by asking it
//! without a credential.

use http::Method;
use http::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderValue, WWW_AUTHENTICATE};
use sekisho_catalog::model::SignIn;
use sekisho_outbound::{Fetched, is_own_address};
use sekisho_store::{RemoteServer, ServerState, StoreError};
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
    for server in s.store.due_checks(OffsetDateTime::now_utc()).await? {
        // Only where the answer would be used.
        let spec = &server.spec;
        if spec.sign_in != SignIn::Auto || spec.static_oauth || spec.oauth_scopes.is_some() {
            continue;
        }
        let state = check(s, &server).await;
        s.store
            .record_check(server.entry, &server.url, &state, OffsetDateTime::now_utc())
            .await?;
    }
    Ok(())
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

/// One server, now.
async fn check(s: &McpState, server: &RemoteServer) -> ServerState {
    let Ok(url) = Url::parse(&server.url) else {
        return ServerState::Unsupported("its URL can't be read".into());
    };
    let (Some(host), Some(port)) = (url.host(), url.port_or_known_default()) else {
        return ServerState::Unsupported("its URL has no host".into());
    };
    let resolved =
        sekisho_store::address::resolve_checked(&host.to_owned(), port, server.allow_private).await;
    let addresses: Vec<_> = match resolved {
        Ok(found) => found.iter().map(|a| a.ip()).collect(),
        Err(e) => return ServerState::Unsupported(e),
    };
    if is_own_address(&url, &addresses, &s.own) {
        return ServerState::Unsupported("it is one of Sekisho's own addresses".into());
    }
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
        Ok(result.is_some())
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
    let client = json!({ "name": "sekisho", "version": env!("CARGO_PKG_VERSION") });
    // 2026-07-28 says who is asking in each request.
    let meta = json!({ "_meta": {
        "io.modelcontextprotocol/protocolVersion": PROTOCOL,
        "io.modelcontextprotocol/clientInfo": client,
        "io.modelcontextprotocol/clientCapabilities": {},
    } });
    let mut listing = meta.clone();
    if !session.call("server/discover", meta).await? {
        session.version = None;
        let params = json!({
            "protocolVersion": BEFORE,
            "capabilities": {},
            "clientInfo": client,
        });
        if !session.call("initialize", params).await? {
            return Ok(Asked::Unclear);
        }
        session.version = Some(BEFORE);
        let notice = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        session.post("notifications/initialized", notice).await?;
        listing = json!({});
    }
    Ok(if session.call("tools/list", listing).await? {
        Asked::Open
    } else {
        Asked::Unclear
    })
}
