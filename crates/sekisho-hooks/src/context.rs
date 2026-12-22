//! What the `extAuthz` hook reads about a request's client: the coding tool,
//! its User-Agent, address and trace (D227–D229, D277). agentgateway sends
//! the client's headers, and adds [`PEER_HEADER`] from the connection,
//! overwriting any copy of the client's. The tool's name, version and
//! session are the client's own words: they are for reports, and never
//! decide access, budgets or prices.

use std::net::IpAddr;

use axum::http::{HeaderMap, HeaderName};
use ipnet::IpNet;
use sekisho_core::client_address::client_address;
use sekisho_core::coding_tool::{ToolInfo, clean_user_agent, parse_tool};
use sekisho_core::{PEER_HEADER, TOOL_HEADER};

/// Claude Code's and Codex's own session headers.
const CLAUDE_SESSION: &str = "x-claude-code-session-id";
const CODEX_SESSION: &str = "session-id";

/// The log target of the hook's one `debug` line about each request: tool,
/// version, client address and route, and nothing else of the request.
pub const LOG_TARGET: &str = "sekisho_hooks::context";

/// What a request says about its client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestContext {
    pub tool: ToolInfo,
    /// The client's own, for the audit only (D229).
    pub user_agent: Option<String>,
    /// The connection's address, or the one a trusted proxy names.
    pub client_address: Option<IpAddr>,
    /// The trace's ID, from `traceparent`.
    pub trace_id: Option<String>,
    /// The route's kind: `model`, `mcp`, `a2a` or `a2a_card`.
    pub route: &'static str,
}

/// Reads `headers`, the hook request's. `trusted` are the proxies whose
/// `X-Forwarded-For` counts (`SEKISHO_TRUSTED_PROXIES`). Of a header the
/// client sent twice the gateway passes on the first line alone, and that is
/// what is read; `X-Forwarded-For`, which each proxy may add to, it passes on
/// with all its lines, joined by commas. A header that does hold two lines
/// here is not read, and a tool header then gives `other`.
pub fn request_context(
    headers: &HeaderMap,
    trusted: &[IpNet],
    route: &'static str,
) -> RequestContext {
    let user_agent = bytes(headers, "user-agent").map(String::from_utf8_lossy);
    // A tool header sent twice is a value Sekisho doesn't know.
    let tool_header = headers
        .contains_key(TOOL_HEADER)
        .then(|| text(headers, TOOL_HEADER).unwrap_or(""));
    let tool = parse_tool(
        tool_header,
        user_agent.as_deref(),
        text(headers, CLAUDE_SESSION),
        text(headers, CODEX_SESSION),
    );
    RequestContext {
        tool,
        user_agent: user_agent
            .map(|value| clean_user_agent(&value))
            .filter(|value| !value.is_empty()),
        client_address: address(headers, trusted),
        trace_id: text(headers, "traceparent")
            .and_then(trace_id)
            .map(str::to_owned),
        route,
    }
}

/// The value of exactly one header named `name`.
fn bytes<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a [u8]> {
    let name = HeaderName::from_bytes(name.as_bytes()).ok()?;
    let mut values = headers.get_all(name).iter();
    let value = values.next()?;
    values.next().is_none().then(|| value.as_bytes())
}

/// The value of exactly one header named `name`, if it is text.
fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    std::str::from_utf8(bytes(headers, name)?).ok()
}

/// The client's address: the gateway's peer, or what a trusted proxy before
/// it names (D277).
fn address(headers: &HeaderMap, trusted: &[IpNet]) -> Option<IpAddr> {
    let peer: IpAddr = text(headers, PEER_HEADER)?.parse().ok()?;
    // The gateway joins a request's lines into one value, so a byte that
    // isn't text must spoil its own entry alone. Read from the right, that
    // entry then ends the search, as a bad address does.
    let lines: Vec<_> = headers
        .get_all("x-forwarded-for")
        .iter()
        .map(|value| String::from_utf8_lossy(value.as_bytes()))
        .collect();
    let forwarded: Vec<&str> = lines.iter().map(AsRef::as_ref).collect();
    Some(client_address(peer, &forwarded, trusted))
}

/// The trace ID of a well-formed W3C `traceparent`:
/// `version-traceid-parentid-flags`, in lowercase hex, neither ID all zeros.
/// Version `00` has nothing after the flags; a later one may.
fn trace_id(value: &str) -> Option<&str> {
    let hex = |part: &str, len: usize| {
        part.len() == len
            && part
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    let mut parts = value.split('-');
    let version = parts.next().filter(|v| hex(v, 2) && *v != "ff")?;
    let trace = parts.next().filter(|t| hex(t, 32))?;
    let parent = parts.next().filter(|p| hex(p, 16))?;
    parts.next().filter(|f| hex(f, 2))?;
    let zero = |id: &str| id.bytes().all(|b| b == b'0');
    let extra = version == "00" && parts.next().is_some();
    (!extra && !zero(trace) && !zero(parent)).then_some(trace)
}
