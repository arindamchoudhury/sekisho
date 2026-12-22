//! What the `extAuthz` hook reads about a request's client (D227–D229, D277).

use std::net::IpAddr;

use axum::http::{HeaderMap, HeaderName, HeaderValue};
use ipnet::IpNet;
use sekisho_core::coding_tool::ToolName;
use sekisho_hooks::context::{RequestContext, request_context};

const PARENT: &str = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";

fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in pairs {
        headers.append(
            HeaderName::from_bytes(name.as_bytes()).unwrap(),
            HeaderValue::from_bytes(value.as_bytes()).unwrap(),
        );
    }
    headers
}

fn context(pairs: &[(&str, &str)], trusted: &[&str]) -> RequestContext {
    let trusted: Vec<IpNet> = trusted.iter().map(|t| t.parse().unwrap()).collect();
    request_context(&headers(pairs), &trusted, "model")
}

fn address(pairs: &[(&str, &str)], trusted: &[&str]) -> Option<IpAddr> {
    context(pairs, trusted).client_address
}

fn ip(value: &str) -> Option<IpAddr> {
    Some(value.parse().unwrap())
}

#[test]
fn it_reads_the_tool_its_session_and_the_user_agent() {
    let context = context(
        &[
            ("user-agent", "claude-cli/2.1.341 (external, cli)"),
            ("x-sekisho-tool", "claude-code"),
            ("x-claude-code-session-id", "s-1"),
        ],
        &[],
    );
    assert_eq!(context.tool.name, ToolName::ClaudeCode);
    assert_eq!(context.tool.version.as_deref(), Some("2.1.341"));
    assert_eq!(context.tool.session.as_deref(), Some("s-1"));
    assert_eq!(
        context.user_agent.as_deref(),
        Some("claude-cli/2.1.341 (external, cli)")
    );
    assert_eq!(context.route, "model");
}

#[test]
fn a_codex_session_and_a_request_that_says_nothing() {
    let codex = context(&[("x-sekisho-tool", "codex"), ("session-id", "s-2")], &[]);
    assert_eq!(codex.tool.session.as_deref(), Some("s-2"));
    let none = context(&[], &[]);
    assert_eq!(none.tool.name, ToolName::Unknown);
    assert_eq!(
        (none.user_agent, none.client_address, none.trace_id),
        (None, None, None)
    );
}

/// A header sent twice says nothing: which one is meant?
#[test]
fn a_header_sent_twice_is_not_read() {
    let context = context(
        &[
            ("x-sekisho-tool", "codex"),
            ("x-sekisho-tool", "claude-code"),
            ("user-agent", "a"),
            ("user-agent", "b"),
            ("session-id", "s-1"),
            ("session-id", "s-2"),
        ],
        &[],
    );
    assert_eq!(context.tool.name, ToolName::Other);
    assert_eq!(context.tool.session, None);
    assert_eq!(context.user_agent, None);
}

/// A User-Agent that isn't text is cut to its printable characters.
#[test]
fn a_user_agent_is_cleaned() {
    let mut headers = HeaderMap::new();
    headers.insert("user-agent", HeaderValue::from_bytes(b"a\tb\x80c").unwrap());
    let context = request_context(&headers, &[], "mcp");
    assert_eq!(context.user_agent.as_deref(), Some("abc"));
    let long = "u".repeat(400);
    let context = context_of_user_agent(&long);
    assert_eq!(context.user_agent, Some("u".repeat(256)));
}

fn context_of_user_agent(value: &str) -> RequestContext {
    context(&[("user-agent", value)], &[])
}

#[test]
fn the_peer_is_the_gateways_connection_and_a_trusted_proxys_word_counts() {
    let proxies = &["10.0.0.0/8"];
    let chain = [
        ("x-sekisho-peer", "10.0.0.1"),
        ("x-forwarded-for", "203.0.113.9"),
    ];
    assert_eq!(address(&chain, proxies), ip("203.0.113.9"));
    // An untrusted peer's X-Forwarded-For is the client's own words.
    assert_eq!(address(&chain, &[]), ip("10.0.0.1"));
    let client = [
        ("x-sekisho-peer", "198.51.100.7"),
        ("x-forwarded-for", "203.0.113.9"),
    ];
    assert_eq!(address(&client, proxies), ip("198.51.100.7"));
    // Each proxy may add a line of its own.
    let lines = [
        ("x-sekisho-peer", "10.0.0.1"),
        ("x-forwarded-for", "203.0.113.9"),
        ("x-forwarded-for", "10.0.0.2"),
    ];
    assert_eq!(address(&lines, proxies), ip("203.0.113.9"));
    // The gateway joins the lines into one: what a client wrote before the
    // proxy's address doesn't hide it, ASCII or not.
    let mut joined = headers(&[("x-sekisho-peer", "10.0.0.1")]);
    joined.append(
        "x-forwarded-for",
        HeaderValue::from_bytes("caf\u{e9},203.0.113.9".as_bytes()).unwrap(),
    );
    let trusted: Vec<IpNet> = vec!["10.0.0.0/8".parse().unwrap()];
    assert_eq!(
        request_context(&joined, &trusted, "model").client_address,
        ip("203.0.113.9")
    );
    // A line that isn't text ends the search where it was.
    let mut headers = headers(&[("x-sekisho-peer", "10.0.0.1")]);
    headers.append(
        "x-forwarded-for",
        HeaderValue::from_bytes(b"203.0.113.9").unwrap(),
    );
    headers.append("x-forwarded-for", HeaderValue::from_bytes(b"\xff").unwrap());
    let trusted: Vec<IpNet> = vec!["10.0.0.0/8".parse().unwrap()];
    assert_eq!(
        request_context(&headers, &trusted, "model").client_address,
        ip("10.0.0.1")
    );
}

#[test]
fn without_one_readable_peer_there_is_no_client_address() {
    for pairs in [
        &[][..],
        &[("x-forwarded-for", "203.0.113.9")][..],
        &[("x-sekisho-peer", "not-an-address")][..],
        &[("x-sekisho-peer", "")][..],
        &[("x-sekisho-peer", "10.0.0.1:443")][..],
        &[
            ("x-sekisho-peer", "10.0.0.1"),
            ("x-sekisho-peer", "10.0.0.2"),
        ][..],
    ] {
        assert_eq!(address(pairs, &["10.0.0.0/8"]), None, "{pairs:?}");
    }
    assert_eq!(address(&[("x-sekisho-peer", "::1")], &[]), ip("::1"));
}

#[test]
fn the_trace_id_comes_from_a_well_formed_traceparent() {
    let trace = |value: &str| context(&[("traceparent", value)], &[]).trace_id;
    assert_eq!(
        trace(PARENT).as_deref(),
        Some("4bf92f3577b34da6a3ce929d0e0e4736")
    );
    // A later version may add fields.
    assert_eq!(
        trace(&format!("cc{}-more", &PARENT[2..])).as_deref(),
        Some("4bf92f3577b34da6a3ce929d0e0e4736")
    );
    for bad in [
        "",
        "junk",
        &PARENT[..54],
        &format!("{PARENT}-more"),
        &format!("ff{}", &PARENT[2..]),
        &PARENT.to_uppercase(),
        "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
        "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
        "00_4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
        "00-4bf92f3577b34da6a3ce929d0e0e473g-00f067aa0ba902b7-01",
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-0g",
    ] {
        assert_eq!(trace(bad), None, "{bad:?}");
    }
    let two = [("traceparent", PARENT), ("traceparent", PARENT)];
    assert_eq!(context(&two, &[]).trace_id, None);
}
