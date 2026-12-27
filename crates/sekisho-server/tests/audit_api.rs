//! Reading and exporting the audit through the API (D360, D361, D381): what
//! can be asked for, who reads what, and an export that is whole or says so.

mod common;

use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::*;
use sekisho_core::delegated_token::{DelegatedClaims, issue};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::format_description::well_known::Rfc3339;
use time::{Duration as Span, OffsetDateTime};
use uuid::Uuid;

const EVENTS: &str = "/api/v1/audit/events";
const CALLS: &str = "/api/v1/audit/calls";

async fn audit_app() -> TestApp {
    app_for_audit(settings(), 20).await
}

fn rfc(at: OffsetDateTime) -> String {
    at.to_offset(time::UtcOffset::UTC).format(&Rfc3339).unwrap()
}

/// Now, in whole microseconds, less `ago`.
fn before_now(ago: Span) -> OffsetDateTime {
    let at = OffsetDateTime::now_utc() - ago;
    at.replace_nanosecond(at.nanosecond() / 1000 * 1000)
        .unwrap()
}

fn with(path: &str, params: &[(&str, &str)]) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.extend_pairs(params);
    format!("{path}?{}", query.finish())
}

/// The whole hour before `to`, as an export's window.
fn hour(to: OffsetDateTime) -> [(&'static str, String); 2] {
    [
        ("from", rfc(to - Span::hours(1))),
        ("to", rfc(to - Span::seconds(30))),
    ]
}

fn export(path: &str, format: &str, more: &[(&str, &str)]) -> String {
    let window = hour(OffsetDateTime::now_utc());
    let mut params = vec![("format", format)];
    params.extend(window.iter().map(|(name, at)| (*name, at.as_str())));
    params.extend(more);
    with(path, &params)
}

/// One row as a test wants it, with what every row needs beside it. It
/// happened a minute ago and was recorded then, unless it says.
async fn put(app: &TestApp, table: &str, row: Value) -> Uuid {
    let id = Uuid::now_v7();
    let at = before_now(Span::minutes(1));
    let mut whole = json!({
        "id": id,
        "occurred_at": rfc(at),
        "schema_version": 1,
        "actor_kind": "person",
    });
    let rest = match table {
        "audit_events" => json!({
            "event": "audit.started", "outcome": "success", "details": {}, "count": 1,
            "first_seen": rfc(at), "last_seen": rfc(at),
        }),
        "tool_calls" => json!({
            "kind": "mcp", "environment_id": Uuid::from_u128(77), "environment_name": "elsewhere",
            "tool_error": false, "outcome": "success",
        }),
        "model_calls" => json!({
            "request_id": id, "environment_id": Uuid::from_u128(77),
            "environment_name": "elsewhere", "labels": {}, "provider": "anthropic",
            "model": "other-model", "input_tokens": 1, "output_tokens": 1,
            "priced_by": "unpriced", "estimated": false, "tool_name": "other",
        }),
        other => panic!("no table {other}"),
    };
    let whole = whole.as_object_mut().unwrap();
    whole.extend(rest.as_object().unwrap().clone());
    whole.extend(row.as_object().unwrap().clone());
    if !whole.contains_key("recorded_at") {
        whole.insert("recorded_at".into(), whole["occurred_at"].clone());
    }
    let at = OffsetDateTime::parse(whole["occurred_at"].as_str().unwrap(), &Rfc3339).unwrap();
    app.store.ensure_partition_for(at).await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "insert into {table} select * from jsonb_populate_record(null::{table}, $1)"
    )))
    .bind(Value::Object(whole.clone()))
    .execute(app.store.pool())
    .await
    .unwrap();
    whole["id"].as_str().unwrap().parse().unwrap()
}

/// `n` calls with so much in them that no buffer on the way holds a page.
async fn put_large(app: &TestApp, n: i32) {
    sqlx::query(
        "insert into model_calls (id, occurred_at, recorded_at, schema_version, request_id, \
         actor_kind, environment_id, environment_name, labels, provider, model, input_tokens, \
         output_tokens, priced_by, estimated, tool_name) \
         select uuidv7(), at, at, 1, gen_random_uuid()::text, 'person', $3, 'team', \
         jsonb_build_object('x', repeat('y', 14000)), 'anthropic', 'claude', 1, 1, 'unpriced', \
         false, 'other' \
         from (select $1 + n * interval '1 microsecond' as at from generate_series(1, $2) n) r",
    )
    .bind(before_now(Span::minutes(2)))
    .bind(n)
    .bind(Uuid::from_u128(77))
    .execute(app.store.pool())
    .await
    .unwrap();
}

fn ids_in(list: &Value) -> Vec<Uuid> {
    let list = list.as_array().unwrap_or_else(|| panic!("no list: {list}"));
    list.iter()
        .map(|r| r["sekisho.id"].as_str().unwrap().parse().unwrap())
        .collect()
}

fn ids(reply: &Reply) -> Vec<Uuid> {
    assert_eq!(reply.status, 200, "{}", reply.text);
    ids_in(&reply.body["records"])
}

fn cursor(reply: &Reply) -> String {
    let cursor = reply.body["next_cursor"].as_str();
    cursor
        .unwrap_or_else(|| panic!("no cursor: {}", reply.text))
        .to_owned()
}

fn lines(text: &str) -> Vec<Value> {
    assert!(text.is_empty() || text.ends_with('\n'));
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// RFC 4180, for reading back what was written.
fn csv(text: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut cell) = (Vec::new(), Vec::new(), String::new());
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' if quoted => {
                quoted = false;
                assert!(matches!(chars.peek(), Some(',' | '\r')), "after a quote");
            }
            '"' => {
                assert!(cell.is_empty(), "a quote inside a bare cell");
                quoted = true;
            }
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {
                assert_eq!(chars.next(), Some('\n'), "CRLF ends a row");
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            '\n' if !quoted => panic!("a bare LF"),
            c => cell.push(c),
        }
    }
    assert!(!quoted && cell.is_empty() && row.is_empty(), "a cut row");
    rows
}

/// The CSV's rows, each by the header's names.
fn by_name(text: &str) -> Vec<BTreeMap<String, String>> {
    let mut rows = csv(text).into_iter();
    let header = rows.next().expect("a header");
    rows.map(|row| {
        assert_eq!(row.len(), header.len());
        header.iter().cloned().zip(row).collect()
    })
    .collect()
}

fn column(rows: &[BTreeMap<String, String>], name: &str) -> Vec<String> {
    rows.iter().map(|row| row[name].clone()).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The filters' table: each selects its rows, and is refused where the kind
/// doesn't record it.
#[tokio::test]
async fn each_filter_selects_and_only_where_it_exists() {
    let app = audit_app().await;
    let [actor, other, env] = [1, 2, 3].map(Uuid::from_u128);
    let common = json!({
        "actor_id": actor, "on_behalf_of_id": other, "environment_id": env,
        "environment_name": "team-x", "request_id": "req-1", "tool_name": "claude-code",
    });
    let row = |more: Value| {
        let mut row = common.clone();
        row.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        row
    };
    let events = json!({
        "credential_id": "k1", "event": "key.revoked", "reason": "revoked",
        "details": { "key_id": "k9" }, "outcome": "failure",
        "target_kind": "mcp_server", "target_id": "srv:1",
    });
    let call = |kind: &str| {
        json!({
            "credential_id": "k1", "kind": kind, "outcome": "failure",
            "target_kind": "mcp_server", "target_id": "srv:1", "mcp_tool": "search",
        })
    };
    let mut of_agent = events.clone();
    of_agent["target_kind"] = json!("agent");
    let event = put(&app, "audit_events", row(events)).await;
    let of_agent = put(&app, "audit_events", row(of_agent)).await;
    let mcp = put(&app, "tool_calls", row(call("mcp"))).await;
    let agent = put(&app, "tool_calls", row(call("agent"))).await;
    let model = json!({ "key_id": "k1", "model": "claude-opus" });
    let model = put(&app, "model_calls", row(model)).await;
    // None of these is ever found, and each differs in what is filtered.
    let mut others = HashSet::new();
    let different = json!({ "event": "agent_key.revoked", "tool_name": "codex" });
    others.insert(put(&app, "audit_events", different).await);
    for kind in ["mcp", "agent"] {
        let different = json!({ "kind": kind, "mcp_tool": "Search", "target_kind": "mcp_server",
            "target_id": "srv" });
        others.insert(put(&app, "tool_calls", different).await);
    }
    others.insert(put(&app, "model_calls", json!({})).await);

    let (actor, other, env) = (actor.to_string(), other.to_string(), env.to_string());
    // The filter, its value, and whether events, MCP, agent and model calls
    // have it.
    let table: &[(&str, &str, [bool; 4])] = &[
        ("actor", &actor, [true; 4]),
        ("on_behalf_of", &other, [true; 4]),
        ("environment", &env, [true; 4]),
        ("environment", "team-x", [true; 4]),
        ("credential", "k1", [true; 4]),
        ("request_id", "req-1", [true; 4]),
        ("coding_tool", "claude-code", [true; 4]),
        ("event", "key.revoked", [true, false, false, false]),
        ("event", "key.", [true, false, false, false]),
        ("reason", "revoked", [true, false, false, false]),
        ("key", "k9", [true, false, false, false]),
        ("outcome", "failure", [true, true, true, false]),
        ("target", "mcp_server:srv:1", [true, true, true, false]),
        ("tool", "search", [false, true, false, false]),
        ("model", "claude-opus", [false, false, false, true]),
    ];
    let mine = HashSet::from([event, of_agent, mcp, agent, model]);
    let refused = |r: &Reply, name: &str| {
        assert_eq!(r.status, 400, "{name}: {}", r.text);
        assert_eq!(r.body["error"], "bad_request", "{name}");
        let message = r.body["message"].as_str().unwrap().to_owned();
        assert!(message.contains(name), "{name}: {message}");
        message
    };
    for (name, value, has) in table {
        let filter = (*name, *value);
        let routes = [
            (EVENTS, None, event),
            (CALLS, Some("mcp"), mcp),
            (CALLS, Some("agent"), agent),
            (CALLS, Some("model"), model),
        ];
        for ((route, kind, row), has) in routes.into_iter().zip(has) {
            let mut params = vec![filter];
            params.extend(kind.map(|kind| ("kind", kind)));
            let r = app.admin("GET", &with(route, &params), None).await;
            if *has {
                let found: HashSet<Uuid> = ids(&r).into_iter().collect();
                assert!(found.contains(&row), "{name}={value} {kind:?}");
                assert!(found.is_disjoint(&others), "{name}={value} {kind:?}");
                assert!(found.is_subset(&mine) || kind.is_none(), "{name} {kind:?}");
            } else {
                refused(&r, name);
            }
        }
        // Without a kind, only what every kind has.
        let r = app.admin("GET", &with(CALLS, &[filter]), None).await;
        match has[1..] {
            [true, true, true] => {
                assert_eq!(
                    ids(&r).into_iter().collect::<HashSet<_>>(),
                    HashSet::from([mcp, agent, model]),
                    "{name}"
                );
            }
            [true, true, false] => {
                let message = refused(&r, name);
                assert!(message.contains("kind=mcp"), "{message}");
                assert!(message.contains("kind=agent"), "{message}");
            }
            [true, false, false] => assert!(refused(&r, name).contains("kind=mcp")),
            [false, false, true] => assert!(refused(&r, name).contains("kind=model")),
            _ => assert!(!refused(&r, name).contains("kind="), "no kind has {name}"),
        }
    }

    // The kind of a target counts as much as its ID.
    let target = with(EVENTS, &[("target", "mcp_server:srv:1")]);
    assert_eq!(ids(&app.admin("GET", &target, None).await), [event]);

    // All that is given must match.
    let both = [("actor", actor.as_str()), ("event", "agent_key.revoked")];
    let r = app.admin("GET", &with(EVENTS, &both), None).await;
    assert_eq!(ids(&r), Vec::<Uuid>::new());

    // A model call records a key and never a session or a token.
    let session = Uuid::from_u128(5).to_string();
    let call = json!({ "credential_id": session, "credential_kind": "delegated" });
    let by_session = put(&app, "tool_calls", call).await;
    let session = ("credential", session.as_str());
    let r = app
        .admin("GET", &with(CALLS, &[session, ("kind", "mcp")]), None)
        .await;
    assert_eq!(ids(&r), [by_session]);
    for kind in [None, Some(("kind", "model"))] {
        let params: Vec<_> = [session].into_iter().chain(kind).collect();
        let r = app.admin("GET", &with(CALLS, &params), None).await;
        refused(&r, "credential");
    }
}

/// A route, its parameters, and what the message or the field at fault holds.
type Refused<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);

#[tokio::test]
async fn bad_parameters_are_refused() {
    let app = audit_app().await;
    let now = OffsetDateTime::now_utc();
    let at = rfc(now - Span::hours(2));
    let later = rfc(now - Span::hours(1));
    let soon = rfc(now + Span::hours(1));
    let (long, id) = ("x".repeat(257), Uuid::from_u128(1).to_string());
    let bad: &[Refused] = &[
        (EVENTS, &[("colour", "red")], "colour"),
        (EVENTS, &[("kind", "mcp")], "kind"),
        (
            EVENTS,
            &[("reason", "revoked"), ("reason", "revoked")],
            "reason",
        ),
        (EVENTS, &[("key", "")], "key"),
        (EVENTS, &[("key", &long)], "key"),
        (EVENTS, &[("key", "a\u{7}b")], "key"),
        (EVENTS, &[("key", "a\0b")], "key"),
        (EVENTS, &[("actor", "ada")], "actor"),
        (EVENTS, &[("on_behalf_of", "ada")], "on_behalf_of"),
        (EVENTS, &[("target", "person")], "target"),
        (EVENTS, &[("target", ":x")], "target"),
        (EVENTS, &[("target", "key:")], "target"),
        (EVENTS, &[("target", "person:ada")], "target"),
        (EVENTS, &[("limit", "ten")], "limit"),
        (EVENTS, &[("limit", "-1")], "limit"),
        (EVENTS, &[("limit", "1.5")], "limit"),
        (EVENTS, &[("from", "yesterday")], "from"),
        (EVENTS, &[("from", "2026-12-01T00:00:00")], "from"),
        (EVENTS, &[("to", "2026-12-01")], "to"),
        // A pull says where it starts, and never where it ends.
        (EVENTS, &[("order", "recorded")], "from"),
        (
            EVENTS,
            &[("order", "recorded"), ("from", &at), ("to", &later)],
            "to",
        ),
        // An export is its window, whole.
        (EVENTS, &[("format", "csv"), ("from", &at)], "to"),
        (EVENTS, &[("format", "csv"), ("to", &later)], "from"),
        (
            CALLS,
            &[
                ("format", "csv"),
                ("from", &at),
                ("to", &later),
                ("limit", "5"),
            ],
            "limit",
        ),
        (
            CALLS,
            &[
                ("format", "csv"),
                ("from", &at),
                ("to", &later),
                ("cursor", "x"),
            ],
            "cursor",
        ),
        (
            CALLS,
            &[
                ("format", "csv"),
                ("from", &at),
                ("to", &later),
                ("order", "recorded"),
            ],
            "order",
        ),
    ];
    for (route, params, name) in bad {
        let r = app.admin("GET", &with(route, params), None).await;
        assert_eq!(r.status, 400, "{params:?}: {}", r.text);
        assert_eq!(r.body["error"], "bad_request", "{params:?}");
        let message = r.body["message"].as_str().unwrap();
        assert!(message.contains(name), "{params:?}: {message}");
    }
    let month = Span::days(31);
    let whole = rfc(now - Span::hours(1) - month);
    let over = rfc(now - Span::hours(1) - month - Span::seconds(1));
    let invalid: &[Refused] = &[
        (EVENTS, &[("limit", "0")], "limit"),
        (EVENTS, &[("limit", "1001")], "limit"),
        (EVENTS, &[("limit", "99999999999999999999999")], "limit"),
        (EVENTS, &[("order", "newest")], "order"),
        (EVENTS, &[("format", "xml")], "format"),
        (CALLS, &[("kind", "tool")], "kind"),
        (EVENTS, &[("event", "key.eaten")], "event"),
        (EVENTS, &[("event", "nothing.")], "event"),
        (EVENTS, &[("event", ".")], "event"),
        (EVENTS, &[("event", "key")], "event"),
        (EVENTS, &[("reason", "bored")], "reason"),
        (EVENTS, &[("outcome", "Success")], "outcome"),
        (EVENTS, &[("coding_tool", "Claude-Code")], "coding_tool"),
        (EVENTS, &[("from", &later), ("to", &at)], "to"),
        (EVENTS, &[("from", &at), ("to", &at)], "to"),
        (
            EVENTS,
            &[("format", "csv"), ("from", &over), ("to", &later)],
            "to",
        ),
        (
            EVENTS,
            &[("format", "csv"), ("from", &at), ("to", &soon)],
            "to",
        ),
    ];
    for (route, params, field) in invalid {
        let r = app.admin("GET", &with(route, params), None).await;
        assert_eq!(r.status, 422, "{params:?}: {}", r.text);
        assert_eq!(r.body["error"], "validation", "{params:?}");
        assert_eq!(r.body["fields"][0]["field"], *field, "{params:?}");
    }
    // At the bounds.
    let good: &[(&str, &[(&str, &str)])] = &[
        (EVENTS, &[("limit", "1")]),
        (EVENTS, &[("limit", "1000")]),
        (EVENTS, &[("key", &long[..256])]),
        (EVENTS, &[("target", &format!("person:{id}"))]),
        (
            EVENTS,
            &[("format", "csv"), ("from", &whole), ("to", &later)],
        ),
        (EVENTS, &[("from", "2026-12-01T00:00:00+05:30")]),
    ];
    for (route, params) in good {
        let r = app.admin("GET", &with(route, params), None).await;
        assert_eq!(r.status, 200, "{params:?}: {}", r.text);
    }
    // One request's records take no parameter.
    let r = app
        .admin("GET", &format!("{CALLS}/req-1?limit=5"), None)
        .await;
    assert_eq!((r.status, &r.body["error"]), (400, &json!("bad_request")));
    let r = app.admin("GET", &format!("{CALLS}/{long}"), None).await;
    assert_eq!((r.status, &r.body["error"]), (400, &json!("bad_request")));
}

/// The rows that are written while an export is asked for: with the real
/// delay, one whose end isn't 5 s past is refused, and one that a running
/// write holds back is told to come again.
#[tokio::test]
async fn an_export_waits_for_what_is_being_written() {
    let app = audit_app().await;
    let now = app.store.database_time().await.unwrap();
    let (from, to) = (rfc(now - Span::hours(1)), rfc(now));
    let path = with(EVENTS, &[("format", "csv"), ("from", &from), ("to", &to)]);
    let mut writing = app.store.pool().begin().await.unwrap();
    sqlx::query("lock table tool_calls in row exclusive mode")
        .execute(&mut *writing)
        .await
        .unwrap();
    // It began after `to`, so it can write nothing from before.
    assert_eq!(app.admin("GET", &path, None).await.status, 200);
    // That export's own record is written too, so only the lock holds back.
    exported(&app, 1).await;
    let later = rfc(app.store.database_time().await.unwrap());
    let path = with(
        EVENTS,
        &[("format", "csv"), ("from", &from), ("to", &later)],
    );
    let r = app.admin("GET", &path, None).await;
    assert_eq!((r.status, &r.body["error"]), (503, &json!("unavailable")));
    writing.rollback().await.unwrap();
    assert_eq!(app.admin("GET", &path, None).await.status, 200);

    // The server as it runs, 5 s behind.
    let app = common::app().await;
    let now = app.store.database_time().await.unwrap();
    for (ago, status) in [(1, 422), (30, 200)] {
        let to = rfc(now - Span::seconds(ago));
        let path = with(EVENTS, &[("format", "csv"), ("from", &from), ("to", &to)]);
        let r = app.admin("GET", &path, None).await;
        assert_eq!(r.status, status, "{ago} s: {}", r.text);
    }
}

/// Over HTTP/1.0 an answer ends with its connection, however it ends, so a
/// cut export would look whole.
#[tokio::test]
async fn an_export_needs_http_1_1() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let app = audit_app().await;
    let host = app.base.strip_prefix("http://").unwrap();
    let get = async |path: &str| {
        let mut server = tokio::net::TcpStream::connect(host).await.unwrap();
        let request = format!(
            "GET {path} HTTP/1.0\r\nhost: {host}\r\nauthorization: Bearer {}\r\n\r\n",
            app.token
        );
        server.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        server.read_to_string(&mut answer).await.unwrap();
        answer
    };
    for route in [EVENTS, CALLS] {
        let page = get(route).await;
        assert!(page.starts_with("HTTP/1.0 200"), "{page}");
        for format in ["ndjson", "csv"] {
            let refused = get(&export(route, format, &[])).await;
            assert!(refused.starts_with("HTTP/1.0 400"), "{refused}");
            assert!(refused.contains("\"bad_request\""), "{refused}");
            assert!(refused.contains("HTTP/1.1"), "{refused}");
        }
    }
    assert_eq!(app.events("audit.exported").await.len(), 0);
}

#[tokio::test]
async fn a_cursor_belongs_to_its_query() {
    let app = audit_app().await;
    let actor = Uuid::from_u128(1).to_string();
    for _ in 0..5 {
        put(&app, "audit_events", json!({ "actor_id": actor })).await;
        put(&app, "tool_calls", json!({ "actor_id": actor })).await;
    }
    let from = rfc(OffsetDateTime::now_utc() - Span::hours(1));
    let to = rfc(OffsetDateTime::now_utc());
    let mine = [
        ("actor", actor.as_str()),
        ("from", from.as_str()),
        ("to", to.as_str()),
        ("limit", "2"),
    ];
    let first = app.admin("GET", &with(EVENTS, &mine), None).await;
    assert_eq!(ids(&first).len(), 2);
    let next = cursor(&first);
    // Only the filter and the cursor, with another page size.
    let c = ("cursor", next.as_str());
    let filter = ("actor", actor.as_str());
    let r = app
        .admin("GET", &with(EVENTS, &[filter, c, ("limit", "10")]), None)
        .await;
    assert_eq!(ids(&r).len(), 3);
    assert_eq!(r.body["next_cursor"], Value::Null);
    let all: HashSet<Uuid> = ids(&first).into_iter().chain(ids(&r)).collect();
    assert_eq!(all.len(), 5);
    // Its own window, spelled out.
    let whole = [
        filter,
        c,
        ("from", &from),
        ("to", &to),
        ("order", "occurred"),
    ];
    assert_eq!(
        app.admin("GET", &with(EVENTS, &whole), None).await.status,
        200
    );

    let elsewhere = rfc(OffsetDateTime::now_utc() - Span::hours(3));
    let decoded = URL_SAFE_NO_PAD.decode(&next).unwrap();
    let sealed: Value = serde_json::from_slice(&decoded).unwrap();
    let forged = |field: &str, value: Value| {
        let mut forged = sealed.clone();
        forged[field] = value;
        URL_SAFE_NO_PAD.encode(forged.to_string())
    };
    let bad = [
        forged("v", json!(2)),
        forged("at", json!("now")),
        forged("at", json!(i64::MAX)),
        forged("from", json!(i64::MIN)),
        forged("to", Value::Null),
        forged("id", json!("x")),
        forged("extra", json!(1)),
        forged("order", json!("sideways")),
        forged("order", json!("recorded")),
        "AAAA".to_owned(),
        "%%%".to_owned(),
        next[..next.len() - 4].to_owned(),
        format!("{next}="),
    ];
    let mut wrong: Vec<(&str, Vec<(&str, &str)>)> = vec![
        (EVENTS, vec![c]),
        (EVENTS, vec![filter, c, ("outcome", "success")]),
        (EVENTS, vec![filter, c, ("order", "recorded")]),
        (EVENTS, vec![filter, c, ("from", &elsewhere)]),
        (EVENTS, vec![filter, c, ("to", &elsewhere)]),
        (CALLS, vec![filter, c]),
    ];
    wrong.extend(
        bad.iter()
            .map(|b| (EVENTS, vec![filter, ("cursor", b.as_str())])),
    );
    for (route, params) in wrong {
        let r = app.admin("GET", &with(route, &params), None).await;
        assert_eq!(r.status, 400, "{params:?}: {}", r.text);
        assert_eq!(r.body["error"], "invalid_cursor", "{params:?}");
    }

    // The window that wasn't asked for is the first page's, not a new one:
    // what happens meanwhile isn't in it.
    let window = |cursor: &str| {
        let cursor = URL_SAFE_NO_PAD.decode(cursor).unwrap();
        let cursor: Value = serde_json::from_slice(&cursor).unwrap();
        assert!(cursor["from"].is_i64() && cursor["to"].is_i64(), "{cursor}");
        (cursor["from"].clone(), cursor["to"].clone())
    };
    let two = ("limit", "2");
    let first = app.admin("GET", &with(EVENTS, &[filter, two]), None).await;
    let now = json!({ "actor_id": actor, "occurred_at": rfc(OffsetDateTime::now_utc()) });
    let new = put(&app, "audit_events", now).await;
    let next = cursor(&first);
    let second = with(EVENTS, &[filter, two, ("cursor", &next)]);
    let second = app.admin("GET", &second, None).await;
    assert_eq!((ids(&first).len(), ids(&second).len()), (2, 2));
    assert!(!ids(&second).contains(&new));
    assert_eq!(window(&next), window(&cursor(&second)));
}

/// What a browse covers when only one end is given.
#[tokio::test]
async fn a_browse_covers_a_day() {
    let app = audit_app().await;
    let now = OffsetDateTime::now_utc();
    let actor = Uuid::from_u128(1).to_string();
    let mut rows = Vec::new();
    for hours in [1, 23, 25, 47, 49] {
        let at = rfc(now - Span::hours(hours));
        let row = json!({ "actor_id": actor, "occurred_at": at });
        rows.push(put(&app, "audit_events", row).await);
    }
    let read = async |params: &[(&str, &str)]| {
        let mut whole = vec![("actor", actor.as_str())];
        whole.extend(params);
        ids(&app.admin("GET", &with(EVENTS, &whole), None).await)
    };
    assert_eq!(read(&[]).await, rows[..2]);
    let day_ago = rfc(now - Span::hours(24));
    assert_eq!(read(&[("to", &day_ago)]).await, rows[2..4]);
    let two = rfc(now - Span::hours(48));
    assert_eq!(read(&[("from", &two)]).await, rows[..4]);
}

#[tokio::test]
async fn an_empty_pull_gives_its_cursor_back() {
    let app = audit_app().await;
    let actor = Uuid::from_u128(1).to_string();
    let filter = ("actor", actor.as_str());
    let from = rfc(before_now(Span::hours(1)));
    let first = with(EVENTS, &[filter, ("order", "recorded"), ("from", &from)]);
    let r = app.admin("GET", &first, None).await;
    assert_eq!(ids(&r), Vec::<Uuid>::new());
    let start = cursor(&r);
    let next = |cursor: &str| with(EVENTS, &[filter, ("order", "recorded"), ("cursor", cursor)]);
    let r = app.admin("GET", &next(&start), None).await;
    assert_eq!((ids(&r).len(), cursor(&r)), (0, start.clone()));
    // What comes later is after it, once.
    let row = put(&app, "audit_events", json!({ "actor_id": actor })).await;
    let r = app.admin("GET", &next(&start), None).await;
    assert_eq!(ids(&r), [row]);
    let after = cursor(&r);
    assert_ne!(after, start);
    let r = app.admin("GET", &next(&after), None).await;
    assert_eq!((ids(&r).len(), cursor(&r)), (0, after));
    // The cursor is a pull's, whether that is said again or not.
    let whole = app.admin("GET", &next(&start), None).await;
    let short = with(EVENTS, &[filter, ("cursor", &start)]);
    let short = app.admin("GET", &short, None).await;
    assert_eq!((short.status, &short.body), (200, &whole.body));
    // Which has no end, said or not.
    let to = with(EVENTS, &[filter, ("cursor", &start), ("to", &from)]);
    let r = app.admin("GET", &to, None).await;
    assert_eq!((r.status, &r.body["error"]), (400, &json!("bad_request")));
}

#[tokio::test]
async fn only_signed_in_people_read() {
    let app = audit_app().await;
    app.provider_and_model().await;
    assert_eq!(app.put_env("team", &["mock-model"]).await.status, 200);
    let key = app.owners_key("team", "laptop").await;
    let key = key.body["token"].as_str().unwrap().to_owned();
    let made = app
        .admin("POST", "/api/v1/agents", Some(json!({ "name": "bot" })))
        .await;
    assert_eq!(made.status, 201, "{}", made.text);
    let bot = made.body["id"].as_str().unwrap().to_owned();
    for (method, path, body) in [
        (
            "POST",
            "/api/v1/groups".to_owned(),
            Some(json!({ "name": "bots" })),
        ),
        ("PUT", format!("/api/v1/groups/bots/members/{bot}"), None),
        (
            "PUT",
            "/api/v1/environments/team".to_owned(),
            Some(
                json!({ "models": ["mock-model"], "access_groups": ["github/eng", "bots"],
                "owner": app.owner }),
            ),
        ),
        (
            "PUT",
            "/api/v1/agents/bot/access/run".to_owned(),
            Some(json!({ "user": app.owner })),
        ),
    ] {
        let r = app.admin(method, &path, body).await;
        assert!(r.status < 300, "{path}: {}", r.text);
    }
    let agents_key = app
        .admin(
            "POST",
            "/api/v1/agents/bot/keys",
            Some(json!({ "environment": "team", "name": "ci" })),
        )
        .await;
    assert_eq!(agents_key.status, 201, "{}", agents_key.text);
    let agents_key = agents_key.body["token"].as_str().unwrap().to_owned();
    let endpoint = format!("{ISSUER}/env/team/mcp");
    let mcp = sekisho_testkit::people::rebound(&app.store, &app.sb, &app.token, &endpoint).await;
    let now = OffsetDateTime::now_utc() + Span::seconds(1);
    let signing = app
        .store
        .active_signing_key(&app.sb, now)
        .await
        .unwrap()
        .unwrap();
    let delegated = issue(
        &signing,
        &DelegatedClaims::new(
            ISSUER,
            ISSUER,
            &bot,
            &app.owner.to_string(),
            &app.session_of(app.owner).await,
            "team",
            now - Span::seconds(1),
            now + Span::hours(1),
        ),
    );
    let request = format!("{CALLS}/req-1");
    for path in [EVENTS, CALLS, &request] {
        for (what, token) in [
            ("nobody", None),
            ("a key", Some(&key)),
            ("an agent's key", Some(&agents_key)),
            ("an MCP endpoint's token", Some(&mcp)),
            ("a delegated token", Some(&delegated)),
        ] {
            let r = app.call("GET", path, token.map(String::as_str), None).await;
            assert_eq!(r.status, 401, "{path} by {what}: {}", r.text);
        }
        // The same person, signed in.
        assert_ne!(app.admin("GET", path, None).await.status, 401);
    }
}

#[tokio::test]
async fn a_person_sees_only_their_records() {
    let app = audit_app().await;
    let (ada, token) = app.sign_in("ada@example.com", &["eng"]).await;
    let (bob, _) = app.sign_in("bob@example.com", &["eng"]).await;
    let mut agents = Vec::new();
    for name in ["hers", "managed"] {
        let made = app
            .admin("POST", "/api/v1/agents", Some(json!({ "name": name })))
            .await;
        assert_eq!(made.status, 201, "{}", made.text);
        agents.push(made.body["id"].as_str().unwrap().parse::<Uuid>().unwrap());
        let level = if name == "hers" { "run" } else { "manage" };
        let path = format!("/api/v1/agents/{name}/access/{level}");
        let r = app.admin("PUT", &path, Some(json!({ "user": ada }))).await;
        assert_eq!(r.status, 204, "{}", r.text);
    }
    let same = json!({ "credential_id": "k1", "details": { "key_id": "k9" },
        "environment_name": "team", "request_id": "r-bob" });
    let row = |table: &str, more: Value| {
        let mut row = more;
        if table == "audit_events" {
            let row = row.as_object_mut().unwrap();
            for (name, value) in same.as_object().unwrap() {
                row.entry(name.clone()).or_insert(value.clone());
            }
        }
        row
    };
    let mut hers = HashSet::new();
    let mut not_hers = HashSet::new();
    for table in ["audit_events", "tool_calls", "model_calls"] {
        let own = row(table, json!({ "actor_id": ada, "request_id": "r-ada" }));
        hers.insert(put(&app, table, own).await);
        let through = json!({ "actor_kind": "agent", "actor_id": agents[0],
            "on_behalf_of_id": ada, "request_id": "r-hers" });
        hers.insert(put(&app, table, row(table, through)).await);
        let bobs = json!({ "actor_id": bob, "request_id": "r-bob" });
        not_hers.insert(put(&app, table, row(table, bobs)).await);
        let managed = json!({ "actor_kind": "agent", "actor_id": agents[1],
            "on_behalf_of_id": bob, "request_id": "r-managed" });
        not_hers.insert(put(&app, table, row(table, managed)).await);
        // An agent and a key are named by their IDs: hers as a person isn't
        // any other target's.
        if table != "model_calls" {
            let other = json!({ "actor_id": bob, "target_kind": "agent", "target_id": ada });
            not_hers.insert(put(&app, table, row(table, other)).await);
        }
    }

    // Every record is there for an admin.
    let all = |list: Vec<Uuid>| list.into_iter().collect::<HashSet<_>>();
    let mut whole = all(ids(&app
        .admin("GET", &with(EVENTS, &[("limit", "1000")]), None)
        .await));
    whole.extend(ids(&app.admin("GET", CALLS, None).await));
    assert!(whole.is_superset(&hers) && whole.is_superset(&not_hers));

    // She gets hers, whichever way she asks.
    let window = [("limit", "1000")];
    let mut seen = HashSet::new();
    for route in [EVENTS, CALLS] {
        seen.extend(ids(&app
            .by(&token, "GET", &with(route, &window), None)
            .await));
        for format in ["ndjson", "csv"] {
            let r = app
                .by(&token, "GET", &export(route, format, &[]), None)
                .await;
            assert_eq!(r.status, 200, "{}", r.text);
            let exported: HashSet<Uuid> = if format == "csv" {
                let rows = column(&by_name(&r.text), "sekisho.id");
                rows.iter().map(|id| id.parse().unwrap()).collect()
            } else {
                all(ids_in(&Value::Array(lines(&r.text))))
            };
            assert!(exported.is_disjoint(&not_hers), "{route} {format}");
            assert_eq!(
                exported.intersection(&hers).count(),
                if route == EVENTS { 2 } else { 4 }
            );
        }
    }
    assert!(
        seen.is_superset(&hers),
        "hers, and those of her agent for her"
    );
    assert!(seen.is_disjoint(&not_hers), "nobody else's");

    // Filters for what is another's find nothing.
    for (route, name, value) in [
        (EVENTS, "credential", "k1"),
        (EVENTS, "key", "k9"),
        (EVENTS, "environment", "team"),
        (EVENTS, "request_id", "r-bob"),
        (CALLS, "environment", "elsewhere"),
        (CALLS, "request_id", "r-managed"),
    ] {
        let path = with(route, &[(name, value), ("limit", "1000")]);
        assert!(!all(ids(&app.admin("GET", &path, None).await)).is_disjoint(&not_hers));
        let found = all(ids(&app.by(&token, "GET", &path, None).await));
        assert!(found.is_disjoint(&not_hers), "{name}");
    }

    // An admin's cursor is no way past it.
    let path = with(EVENTS, &[("limit", "1")]);
    let next = cursor(&app.admin("GET", &path, None).await);
    let path = with(EVENTS, &[("cursor", &next), ("limit", "1000")]);
    assert!(!all(ids(&app.admin("GET", &path, None).await)).is_disjoint(&not_hers));
    let found = all(ids(&app.by(&token, "GET", &path, None).await));
    assert!(!found.is_empty() && found.is_disjoint(&not_hers));

    // Naming anyone else is refused, whoever they are.
    let nobody = Uuid::from_u128(404);
    app.audit_rows().await;
    let mut answers = HashSet::new();
    let mut asked = 0;
    for who in [bob, agents[0], agents[1], nobody] {
        for (name, value) in [
            ("actor", who.to_string()),
            ("on_behalf_of", who.to_string()),
            ("target", format!("person:{who}")),
        ] {
            for route in [EVENTS, CALLS] {
                let mut params = vec![(name, value.as_str())];
                // Not every call has a target.
                if (route, name) == (CALLS, "target") {
                    params.push(("kind", "mcp"));
                }
                for path in [with(route, &params), export(route, "csv", &params)] {
                    let r = app.by(&token, "GET", &path, None).await;
                    assert_eq!(r.status, 403, "{path}: {}", r.text);
                    answers.insert(r.text);
                    asked += 1;
                }
            }
        }
    }
    assert_eq!(answers.len(), 1, "{answers:?}");
    let mut refused = app.events("access.refused").await;
    refused.retain(|row| row.actor_id == Some(ada));
    assert_eq!(refused.len(), 1, "identical refusals are one row");
    assert_eq!(refused[0].count, asked, "each is counted once");
    assert_eq!(refused[0].reason.as_deref(), Some("forbidden"));

    // Her own ID is fine, however it is spelled, and so is any other target.
    for (name, value) in [
        ("actor", ada.to_string()),
        ("actor", ada.to_string().to_uppercase()),
        ("on_behalf_of", ada.to_string().to_uppercase()),
        (
            "target",
            format!("person:{ada}").replace(&ada.to_string(), &ada.to_string().to_uppercase()),
        ),
        ("target", format!("agent:{}", agents[1])),
    ] {
        let r = app
            .by(&token, "GET", &with(EVENTS, &[(name, &value)]), None)
            .await;
        assert!(all(ids(&r)).is_disjoint(&not_hers), "{name}={value}");
    }

    // One request: hers, and for any other the same answer as for none.
    let path = |id: &str| format!("{CALLS}/{id}");
    let r = app.by(&token, "GET", &path("r-hers"), None).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(ids_in(&r.body["calls"]).len(), 2);
    assert_eq!(ids_in(&r.body["events"]).len(), 1);
    assert_eq!(app.admin("GET", &path("r-bob"), None).await.status, 200);
    let bobs = app.by(&token, "GET", &path("r-bob"), None).await;
    let none = app.by(&token, "GET", &path("r-none"), None).await;
    assert_eq!((bobs.status, none.status), (404, 404));
    assert_eq!(bobs.text, none.text);
    assert_eq!(app.admin("GET", &path("r-none"), None).await.status, 404);

    // An admin whose mark goes is a person at the next request.
    let (eve, eves) = app.sign_in("eve@example.com", &["eng"]).await;
    let marked = async |admin: bool| {
        let path = format!("/api/v1/users/{eve}");
        let r = app
            .admin("PATCH", &path, Some(json!({ "admin": admin })))
            .await;
        assert_eq!(r.status, 200, "{}", r.text);
    };
    marked(true).await;
    let read = async || all(ids(&app.by(&eves, "GET", CALLS, None).await));
    assert!(!read().await.is_disjoint(&not_hers), "an admin reads all");
    marked(false).await;
    assert_eq!(read().await, HashSet::new());
}

/// The nine fields that say who acted, by their names in the answer.
const HIDDEN: [&str; 9] = [
    "client.address",
    "user_agent.original",
    "sekisho.credential_kind",
    "sekisho.credential_id",
    "user_agent.name",
    "user_agent.version",
    "gen_ai.conversation.id",
    "sekisho.request_id",
    "trace_id",
];

#[tokio::test]
async fn a_person_sees_what_an_admin_did() {
    let app = audit_app().await;
    app.provider_and_model().await;
    assert_eq!(app.put_env("team", &["mock-model"]).await.status, 200);
    let (ada, token) = app.sign_in("ada@example.com", &["eng"]).await;
    let (bob, bobs) = app.sign_in("bob@example.com", &["eng"]).await;
    let made = app
        .by(
            &token,
            "POST",
            "/api/v1/me/keys",
            Some(json!({ "environment": "team", "name": "laptop" })),
        )
        .await;
    assert_eq!(made.status, 201, "{}", made.text);
    let key = made.body["id"].as_str().unwrap().to_owned();
    for (method, path, body) in [
        ("POST", format!("/api/v1/keys/{key}/suspend"), None),
        ("POST", format!("/api/v1/keys/{key}/revoke"), None),
        (
            "POST",
            "/api/v1/groups".to_owned(),
            Some(json!({ "name": "crew" })),
        ),
        ("PUT", format!("/api/v1/groups/crew/members/{bob}"), None),
        ("PUT", format!("/api/v1/groups/crew/members/{ada}"), None),
        ("DELETE", format!("/api/v1/groups/crew/members/{ada}"), None),
        // Ends the session she signed in with.
        (
            "PATCH",
            format!("/api/v1/users/{ada}"),
            Some(json!({ "disabled": true })),
        ),
        (
            "PATCH",
            format!("/api/v1/users/{ada}"),
            Some(json!({ "disabled": false })),
        ),
    ] {
        let r = app.admin(method, &path, body).await;
        assert!(r.status < 300, "{method} {path}: {}", r.text);
    }
    // As disconnecting someone's account leaves it.
    let hidden = json!({
        "client_address": "192.0.2.7", "user_agent": "curl/8", "credential_kind": "session",
        "credential_id": "s-admin", "tool_name": "claude-code", "tool_version": "2.1",
        "tool_session": "chat-1", "request_id": "req-admin", "trace_id": "trace-1",
    });
    let mut row = json!({
        "event": "account.disconnected", "reason": "revoked", "actor_id": app.owner,
        "actor_name": "admin@example.com", "target_kind": "person", "target_id": ada,
        "target_name": "ada@example.com",
    });
    row.as_object_mut()
        .unwrap()
        .extend(hidden.as_object().unwrap().clone());
    put(&app, "audit_events", row).await;

    let (token, _) = sekisho_testkit::people::session_token(&app.store, &app.sb, ISSUER, ada).await;
    let about = format!("person:{ada}");
    let owner = app.owner.to_string();
    let done = [
        ("session.ended", 1),
        ("account.disconnected", 1),
        ("key.suspended", 1),
        ("key.revoked", 1),
        // Joined and left.
        ("group.members_changed", 2),
    ];
    let to = rfc(app.store.database_time().await.unwrap());
    let from = rfc(OffsetDateTime::now_utc() - Span::hours(1));
    for (event, count) in done {
        let filter = [("target", about.as_str()), ("event", event)];
        // An admin gets the whole of it.
        let r = app.admin("GET", &with(EVENTS, &filter), None).await;
        assert_eq!(r.status, 200, "{event}: {}", r.text);
        let mut expected = r.body["records"].as_array().unwrap().clone();
        assert_eq!(expected.len(), count, "{event}: {}", r.text);
        if event == "account.disconnected" {
            for name in HIDDEN {
                assert!(expected[0].get(name).is_some(), "{name}");
            }
        }
        // She gets the same without what is about the admin's own machine.
        for record in &mut expected {
            assert_eq!(record["sekisho.credential_kind"], "session", "{event}");
            assert_eq!(record["sekisho.actor_name"], "admin@example.com");
            assert_eq!(record["sekisho.actor_id"], owner.as_str());
            let fields = record.as_object_mut().unwrap();
            fields.retain(|name, _| !HIDDEN.contains(&name.as_str()));
        }
        let r = app.by(&token, "GET", &with(EVENTS, &filter), None).await;
        assert_eq!(r.body["records"], json!(expected), "{event}: {}", r.text);

        // An export is oldest first.
        expected.reverse();
        let mut params = vec![("from", from.as_str()), ("to", to.as_str())];
        params.extend(filter);
        let ndjson: Vec<_> = params
            .iter()
            .copied()
            .chain([("format", "ndjson")])
            .collect();
        let r = app.by(&token, "GET", &with(EVENTS, &ndjson), None).await;
        assert_eq!(lines(&r.text), expected, "{event}");
        params.push(("format", "csv"));
        let r = app.by(&token, "GET", &with(EVENTS, &params), None).await;
        let rows = by_name(&r.text);
        assert_eq!(rows.len(), count, "{event}: {}", r.text);
        for row in &rows {
            assert_eq!(row["sekisho.actor_name"], "admin@example.com");
            for name in HIDDEN {
                assert_eq!(row[name], "", "{event} {name}");
            }
        }
        let r = app.admin("GET", &with(EVENTS, &params), None).await;
        assert_eq!(by_name(&r.text)[0]["sekisho.credential_kind"], "session");

        // Another member of the group reads none of it.
        let only = [("event", event), ("limit", "1000")];
        let r = app.by(&bobs, "GET", &with(EVENTS, &only), None).await;
        for record in r.body["records"].as_array().unwrap() {
            assert_eq!(record["sekisho.target_id"], json!(bob), "{event}");
        }
    }
    // What she did herself has it all.
    let own = [("event", "key.created")];
    let r = app.by(&token, "GET", &with(EVENTS, &own), None).await;
    let own = &r.body["records"][0];
    assert_eq!(own["sekisho.credential_kind"], "session", "{}", r.text);
    assert!(own.get("client.address").is_some(), "{}", r.text);
}

/// A filter that found the row would confirm what the row leaves out.
#[tokio::test]
async fn a_hidden_field_cannot_be_guessed() {
    let app = audit_app().await;
    let (ada, token) = app.sign_in("ada@example.com", &["eng"]).await;
    let row = json!({
        "actor_id": app.owner, "target_kind": "person", "target_id": ada,
        "credential_id": "s-admin", "request_id": "req-admin", "tool_name": "claude-code",
    });
    let row = put(&app, "audit_events", row).await;
    let r = app.by(&token, "GET", EVENTS, None).await;
    assert!(ids(&r).contains(&row), "it is about her");
    for (name, value) in [
        ("credential", "s-admin"),
        ("request_id", "req-admin"),
        ("coding_tool", "claude-code"),
    ] {
        let path = with(EVENTS, &[(name, value)]);
        assert_eq!(ids(&app.admin("GET", &path, None).await), [row], "{name}");
        let found = ids(&app.by(&token, "GET", &path, None).await);
        assert_eq!(found, Vec::<Uuid>::new(), "{name}");
        let path = export(EVENTS, "ndjson", &[(name, value)]);
        assert_eq!(lines(&app.admin("GET", &path, None).await.text).len(), 1);
        assert_eq!(app.by(&token, "GET", &path, None).await.text, "", "{name}");
    }
    let path = format!("{CALLS}/req-admin");
    assert_eq!(app.admin("GET", &path, None).await.status, 200);
    assert_eq!(app.by(&token, "GET", &path, None).await.status, 404);
}

#[tokio::test]
async fn an_admin_read_is_recorded() {
    let app = audit_app().await;
    let (ada, token) = app.sign_in("ada@example.com", &["eng"]).await;
    let (eve, eves) = app.sign_in("eve@example.com", &[ADMIN_GROUP]).await;
    let ada = ada.to_string();
    for _ in 0..3 {
        let row = json!({ "actor_id": ada, "request_id": "req-1", "environment_name": "team" });
        put(&app, "audit_events", row).await;
    }
    let from = rfc(before_now(Span::hours(1)));

    // Pages of one filter, a kind, a pull, one that finds nothing, a request.
    let by_person = [("actor", ada.as_str()), ("from", &from), ("limit", "2")];
    let first = app.admin("GET", &with(EVENTS, &by_person), None).await;
    let next = cursor(&first);
    let next = [("actor", ada.as_str()), ("from", &from), ("cursor", &next)];
    assert_eq!(
        ids(&app.admin("GET", &with(EVENTS, &next), None).await).len(),
        1
    );
    let none = [("kind", "mcp"), ("environment", "none")];
    let pull = [("order", "recorded"), ("from", from.as_str())];
    let request = format!("{CALLS}/req-1");
    for path in [
        EVENTS,
        &with(CALLS, &none),
        &with(EVENTS, &[("environment", "team")]),
        &with(EVENTS, &pull),
        &request,
    ] {
        assert_eq!(app.admin("GET", path, None).await.status, 200, "{path}");
    }
    let mut viewed = app.events("audit.viewed").await;
    for row in &viewed {
        assert_eq!(row.outcome, "success");
        assert_eq!(row.actor_id, Some(app.owner));
        assert_eq!(row.credential_kind.as_deref(), Some("session"));
        assert_eq!((&row.target_kind, &row.target_id), (&None, &None));
    }
    let request_route = format!("{CALLS}/{{request_id}}");
    let expected = [
        (
            2,
            json!({ "route": EVENTS, "order": "occurred",
            "filter": { "actor": ada, "from": from } }),
        ),
        (
            1,
            json!({ "route": EVENTS, "order": "occurred", "filter": {} }),
        ),
        (
            1,
            json!({ "route": CALLS, "kind": "mcp", "order": "occurred",
            "filter": { "kind": "mcp", "environment": "none" } }),
        ),
        (
            1,
            json!({ "route": EVENTS, "order": "occurred",
            "filter": { "environment": "team" } }),
        ),
        (
            1,
            json!({ "route": EVENTS, "order": "recorded", "filter": { "from": from } }),
        ),
        (1, json!({ "route": request_route, "request_id": "req-1" })),
    ];
    for (count, details) in &expected {
        let at = viewed.iter().position(|row| row.detail() == *details);
        let row = viewed.remove(at.unwrap_or_else(|| panic!("no {details}: {viewed:#?}")));
        assert_eq!(row.count, *count, "{details}");
    }
    assert!(viewed.is_empty(), "{viewed:#?}");

    // A page asked for by its cursor alone is of the cursor's times.
    let team = ("environment", "team");
    let first = app
        .admin("GET", &with(EVENTS, &[team, ("limit", "2")]), None)
        .await;
    let next = cursor(&first);
    let window = URL_SAFE_NO_PAD.decode(&next).unwrap();
    let window: Value = serde_json::from_slice(&window).unwrap();
    let r = app
        .admin("GET", &with(EVENTS, &[team, ("cursor", &next)]), None)
        .await;
    assert_eq!(ids(&r).len(), 1);
    let viewed = app.events("audit.viewed").await;
    assert_eq!(viewed.len(), expected.len() + 2, "a record for each page");
    let details = viewed.last().unwrap().detail();
    assert_eq!(details["filter"]["environment"], "team");
    for name in ["from", "to"] {
        let at = details["filter"][name].as_str();
        let at = at.unwrap_or_else(|| panic!("no {name}: {details}"));
        let at = OffsetDateTime::parse(at, &Rfc3339).unwrap();
        assert_eq!(
            at.unix_timestamp_nanos() / 1000,
            i128::from(window[name].as_i64().unwrap())
        );
    }
    let before = viewed.len();

    // None for the admin's own records, for a person's reads, for a refused
    // one and for one that isn't there.
    let own = app.owner.to_string();
    let about = format!("person:{own}");
    let missing = format!("{CALLS}/req-none");
    for (path, status) in [
        (with(EVENTS, &[("actor", &own)]), 200),
        (with(EVENTS, &[("on_behalf_of", &own)]), 200),
        (with(EVENTS, &[("target", &about)]), 200),
        (with(EVENTS, &[("limit", "0")]), 422),
        (missing, 404),
    ] {
        assert_eq!(app.admin("GET", &path, None).await.status, status, "{path}");
    }
    assert_eq!(app.by(&token, "GET", EVENTS, None).await.status, 200);
    assert_eq!(app.events("audit.viewed").await.len(), before);

    // Each admin has their own.
    let path = with(CALLS, &[("kind", "agent")]);
    app.admin("GET", &path, None).await;
    assert_eq!(app.by(&eves, "GET", &path, None).await.status, 200);
    let viewed = app.events("audit.viewed").await;
    let who: HashSet<_> = viewed[before..]
        .iter()
        .map(|row| row.actor_id.unwrap())
        .collect();
    assert_eq!(viewed.len(), before + 2);
    assert_eq!(who, HashSet::from([app.owner, eve]));
}

#[tokio::test]
async fn a_request_has_its_calls_and_events() {
    let app = audit_app().await;
    let ago = |minutes: i64| rfc(before_now(Span::minutes(minutes)));
    let model = put(&app, "model_calls", json!({ "request_id": "m-1" })).await;
    // The agent call came of an MCP call to Sekisho's own tools.
    let mcp = json!({ "request_id": "t-1", "occurred_at": ago(9) });
    let mcp = put(&app, "tool_calls", mcp).await;
    let agent = json!({ "kind": "agent", "request_id": "a-1", "parent_request_id": "t-1",
        "occurred_at": ago(8) });
    let agent = put(&app, "tool_calls", agent).await;
    let refused = json!({ "event": "access.refused", "outcome": "failure",
        "reason": "budget_exhausted", "request_id": "x-1" });
    let refused = put(&app, "audit_events", refused).await;
    let read = async |id: &str| {
        let r = app.admin("GET", &format!("{CALLS}/{id}"), None).await;
        assert_eq!(r.status, 200, "{}", r.text);
        assert_eq!(r.body.as_object().unwrap().len(), 2, "{}", r.text);
        (ids_in(&r.body["calls"]), ids_in(&r.body["events"]))
    };
    assert_eq!(read("m-1").await, (vec![model], vec![]));
    assert_eq!(read("t-1").await, (vec![mcp, agent], vec![]));
    assert_eq!(read("a-1").await, (vec![agent], vec![]));
    assert_eq!(read("x-1").await, (vec![], vec![refused]));
}

/// The columns of the two exports, in their order.
const EVENTS_HEADER: &str = "sekisho.id,sekisho.occurred_at,sekisho.recorded_at,sekisho.event,\
sekisho.outcome,sekisho.reason,sekisho.actor_kind,sekisho.actor_id,sekisho.actor_name,\
sekisho.on_behalf_of_id,sekisho.on_behalf_of_name,sekisho.credential_kind,\
sekisho.credential_id,sekisho.environment_id,sekisho.environment_name,client.address,\
user_agent.original,user_agent.name,user_agent.version,gen_ai.conversation.id,\
sekisho.request_id,trace_id,sekisho.route,sekisho.target_kind,sekisho.target_id,\
sekisho.target_name,sekisho.before,sekisho.after,sekisho.details,sekisho.count,\
sekisho.first_seen,sekisho.last_seen,sekisho.schema_version";
const CALLS_HEADER: &str = "sekisho.id,sekisho.occurred_at,sekisho.recorded_at,sekisho.kind,\
sekisho.request_id,sekisho.parent_request_id,sekisho.actor_kind,sekisho.actor_id,\
sekisho.actor_name,sekisho.on_behalf_of_id,sekisho.on_behalf_of_name,\
sekisho.credential_kind,sekisho.credential_id,sekisho.environment_id,\
sekisho.environment_name,sekisho.target_kind,sekisho.target_id,sekisho.target_name,\
mcp.method.name,sekisho.a2a_method,gen_ai.tool.name,sekisho.client_status,\
sekisho.upstream_status,sekisho.jsonrpc_code,sekisho.tool_error,sekisho.outcome,error.type,\
sekisho.duration_ms,sekisho.a2a_task_id,sekisho.grant_id,sekisho.definition_sha256,\
user_agent.name,user_agent.version,gen_ai.conversation.id,user_agent.original,trace_id,\
sekisho.key_id,sekisho.labels,gen_ai.provider.name,gen_ai.request.model,\
gen_ai.usage.input_tokens,gen_ai.usage.output_tokens,\
gen_ai.usage.cache_read.input_tokens,gen_ai.usage.cache_write.input_tokens,\
sekisho.cost.input_usd,sekisho.cost.output_usd,sekisho.cost.cache_read_usd,\
sekisho.cost.cache_write_usd,sekisho.cost.total_usd,sekisho.priced_by,sekisho.estimated,\
sekisho.status,sekisho.schema_version";

#[tokio::test]
async fn fields_are_opentelemetrys() {
    let app = audit_app().await;
    let [id, actor, person, env, grant] = [1, 2, 3, 4, 5].map(Uuid::from_u128);
    // In this month, and with a zero in front in the microseconds.
    let at = before_now(Span::minutes(1)).replace_microsecond(7).unwrap();
    let whole = rfc(at);
    assert!(whole.ends_with(".000007Z"), "{whole}");
    let who = json!({
        "id": id, "occurred_at": whole, "actor_kind": "agent", "actor_id": actor,
        "actor_name": "bot", "on_behalf_of_id": person, "on_behalf_of_name": "ada@example.com",
        "environment_id": env, "environment_name": "team", "tool_name": "claude-code",
        "tool_version": "2.1.0", "tool_session": "chat-1", "user_agent": "claude-cli/2.1.0",
        "trace_id": "4bf92f3577b34da6a3ce929d0e0e4736", "request_id": "req-1",
        // The names are made now, whatever the row was written with.
        "schema_version": 7,
    });
    let names = json!({
        "sekisho.id": id, "sekisho.occurred_at": whole, "sekisho.recorded_at": whole,
        "sekisho.actor_kind": "agent", "sekisho.actor_id": actor, "sekisho.actor_name": "bot",
        "sekisho.on_behalf_of_id": person, "sekisho.on_behalf_of_name": "ada@example.com",
        "sekisho.environment_id": env, "sekisho.environment_name": "team",
        "user_agent.name": "claude-code", "user_agent.version": "2.1.0",
        "gen_ai.conversation.id": "chat-1", "user_agent.original": "claude-cli/2.1.0",
        "trace_id": "4bf92f3577b34da6a3ce929d0e0e4736", "sekisho.request_id": "req-1",
        "sekisho.schema_version": 1,
    });
    let and = |base: &Value, more: Value| {
        let mut whole = base.clone();
        whole
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        whole
    };
    let event = and(
        &who,
        json!({
            "event": "key.updated", "outcome": "success", "reason": "revoked",
            "credential_kind": "key", "credential_id": "k1", "client_address": "2001:db8::1/128",
            "route": "api", "target_kind": "person", "target_id": "t", "target_name": "T",
            "before": { "b": 1, "a": [true] }, "after": { "c": "d" }, "details": { "key_id": "k" },
            "count": 3, "first_seen": whole, "last_seen": whole,
        }),
    );
    let event_names = and(
        &names,
        json!({
            "sekisho.event": "key.updated", "sekisho.outcome": "success",
            "sekisho.reason": "revoked", "sekisho.credential_kind": "key",
            "sekisho.credential_id": "k1", "client.address": "2001:db8::1", "sekisho.route": "api",
            "sekisho.target_kind": "person", "sekisho.target_id": "t", "sekisho.target_name": "T",
            "sekisho.before": { "b": 1, "a": [true] }, "sekisho.after": { "c": "d" },
            "sekisho.details": { "key_id": "k" }, "sekisho.count": 3,
            "sekisho.first_seen": whole, "sekisho.last_seen": whole,
        }),
    );
    let digest = "0aff".repeat(16);
    let call = and(
        &who,
        json!({
            "kind": "mcp", "parent_request_id": "req-0", "credential_kind": "key",
            "credential_id": "k1", "target_kind": "mcp_server", "target_id": "t",
            "target_name": "T", "mcp_method": "tools/call", "a2a_method": "SendMessage",
            "mcp_tool": "search", "client_status": 200, "upstream_status": 502,
            "jsonrpc_code": -32601, "tool_error": true, "outcome": "failure",
            "error_type": "-32601", "duration_ms": 12, "a2a_task_id": "task-1", "grant_id": grant,
            "definition_sha256": format!("\\x{digest}"),
        }),
    );
    let call_names = and(
        &names,
        json!({
            "sekisho.kind": "mcp", "sekisho.parent_request_id": "req-0",
            "sekisho.credential_kind": "key", "sekisho.credential_id": "k1",
            "sekisho.target_kind": "mcp_server", "sekisho.target_id": "t",
            "sekisho.target_name": "T", "mcp.method.name": "tools/call",
            "sekisho.a2a_method": "SendMessage", "gen_ai.tool.name": "search",
            "sekisho.client_status": 200, "sekisho.upstream_status": 502,
            "sekisho.jsonrpc_code": -32601, "sekisho.tool_error": true,
            "sekisho.outcome": "failure", "error.type": "-32601", "sekisho.duration_ms": 12,
            "sekisho.a2a_task_id": "task-1", "sekisho.grant_id": grant,
            "sekisho.definition_sha256": digest,
        }),
    );
    let model = and(
        &who,
        json!({
            "key_id": "k1", "labels": { "team": "x" }, "provider": "anthropic", "model": "claude",
            "input_tokens": 100, "output_tokens": 50, "cache_read_tokens": 20,
            "cache_write_tokens": 5, "cost_input": 1_234_567, "cost_output": 3_000_000,
            "cost_cache_read": 0, "cost_cache_write": 1, "cost_total": 4_234_568,
            "priced_by": "admin", "estimated": false, "status": 200,
        }),
    );
    let model_names = and(
        &names,
        json!({
            "sekisho.kind": "model", "sekisho.key_id": "k1", "sekisho.labels": { "team": "x" },
            "gen_ai.provider.name": "anthropic", "gen_ai.request.model": "claude",
            "gen_ai.usage.input_tokens": 125, "gen_ai.usage.output_tokens": 50,
            "gen_ai.usage.cache_read.input_tokens": 20, "gen_ai.usage.cache_write.input_tokens": 5,
            "sekisho.cost.input_usd": "1.234567", "sekisho.cost.output_usd": "3",
            "sekisho.cost.cache_read_usd": "0", "sekisho.cost.cache_write_usd": "0.000001",
            "sekisho.cost.total_usd": "4.234568", "sekisho.priced_by": "admin",
            "sekisho.estimated": false, "sekisho.status": 200,
        }),
    );
    for (table, row, route, kind, header, expected) in [
        (
            "audit_events",
            event,
            EVENTS,
            None,
            EVENTS_HEADER,
            event_names,
        ),
        (
            "tool_calls",
            call,
            CALLS,
            Some("mcp"),
            CALLS_HEADER,
            call_names,
        ),
        (
            "model_calls",
            model,
            CALLS,
            Some("model"),
            CALLS_HEADER,
            model_names,
        ),
    ] {
        put(&app, table, row).await;
        let actor = actor.to_string();
        let mut filter = vec![("actor", actor.as_str())];
        filter.extend(kind.map(|kind| ("kind", kind)));
        let r = app.admin("GET", &with(route, &filter), None).await;
        assert_eq!(r.body["records"], json!([expected]), "{table}");
        let r = app
            .admin("GET", &export(route, "ndjson", &filter), None)
            .await;
        assert_eq!(lines(&r.text), std::slice::from_ref(&expected), "{table}");

        let r = app.admin("GET", &export(route, "csv", &filter), None).await;
        let first = r.text.split("\r\n").next().unwrap();
        assert_eq!(first, header, "{table}");
        let unique: HashSet<&str> = header.split(',').collect();
        assert_eq!(unique.len(), header.split(',').count(), "no name twice");
        let rows = by_name(&r.text);
        assert_eq!(rows.len(), 1);
        for (name, cell) in &rows[0] {
            let expected = match expected.get(name) {
                None => String::new(),
                Some(Value::String(text)) => text.clone(),
                Some(Value::Object(object)) => {
                    // Compact, whatever the order of its names.
                    let read: Value = serde_json::from_str(cell).unwrap();
                    assert_eq!(read, Value::Object(object.clone()), "{name}");
                    assert!(!cell.contains(' '), "{cell}");
                    continue;
                }
                Some(other) => other.to_string(),
            };
            assert_eq!(cell, &expected, "{table} {name}");
        }
    }
    // An IPv4 address, and a call of a provider without a cache or a price.
    let row = json!({ "actor_id": person, "client_address": "192.0.2.1" });
    put(&app, "audit_events", row).await;
    let row = json!({ "actor_id": person, "input_tokens": 100, "output_tokens": 1 });
    put(&app, "model_calls", row).await;
    let person = person.to_string();
    let filter = [("actor", person.as_str())];
    let r = app.admin("GET", &with(EVENTS, &filter), None).await;
    assert_eq!(r.body["records"][0]["client.address"], "192.0.2.1");
    let r = app.admin("GET", &with(CALLS, &filter), None).await;
    let record = &r.body["records"][0];
    assert_eq!(record["gen_ai.usage.input_tokens"], 100);
    assert!(record.get("gen_ai.usage.cache_read.input_tokens").is_none());
    assert!(record.get("sekisho.cost.total_usd").is_none());
    let nulls = record.as_object().unwrap().values().any(Value::is_null);
    assert!(!nulls, "{record}");

    // The header is the route's, whatever is asked for and by whom.
    let (_, token) = app.sign_in("ada@example.com", &["eng"]).await;
    let path = export(CALLS, "csv", &[("kind", "model")]);
    let r = app.by(&token, "GET", &path, None).await;
    assert_eq!(r.text, format!("{CALLS_HEADER}\r\n"));
}

#[tokio::test]
async fn csv_cells_are_guarded() {
    let app = audit_app().await;
    let actor = Uuid::from_u128(1).to_string();
    let filter = [("actor", actor.as_str())];
    let starts = ["=", "+", "-", "@", "\t", "\r", "\n"];
    let mut expected = HashSet::new();
    for start in starts {
        let text = format!("{start}HYPERLINK(1)");
        // A client's name is one it chose itself.
        let row = json!({ "actor_id": actor, "user_agent": text, "target_kind": "mcp_client",
            "target_name": text });
        put(&app, "audit_events", row).await;
        put(
            &app,
            "tool_calls",
            json!({ "actor_id": actor, "mcp_tool": text }),
        )
        .await;
        expected.insert(text);
    }
    let guarded: HashSet<String> = expected.iter().map(|text| format!("'{text}")).collect();
    for (route, names) in [
        (EVENTS, &["user_agent.original", "sekisho.target_name"][..]),
        (CALLS, &["gen_ai.tool.name"]),
    ] {
        let r = app.admin("GET", &export(route, "csv", &filter), None).await;
        let rows = by_name(&r.text);
        assert_eq!(rows.len(), starts.len());
        for name in names {
            let cells: HashSet<String> = column(&rows, name).into_iter().collect();
            assert_eq!(cells, guarded, "{name}");
        }
        // The NDJSON says what the record says.
        let r = app
            .admin("GET", &export(route, "ndjson", &filter), None)
            .await;
        for name in names {
            let cells: HashSet<String> = lines(&r.text)
                .iter()
                .map(|line| line[name].as_str().unwrap().to_owned())
                .collect();
            assert_eq!(cells, expected, "{name}");
        }
    }

    // A number isn't a formula, and the sum of two is; what needs quotes
    // comes back whole.
    let other = Uuid::from_u128(2).to_string();
    let filter = [("actor", other.as_str())];
    let awkward = "a, \"b\"\r\nc\nd";
    for (error, tool) in [("-32601", awkward), ("-1+1", "-"), ("-32601", "plain 'x'")] {
        let row = json!({ "actor_id": other, "jsonrpc_code": -32601, "error_type": error,
            "mcp_tool": tool });
        put(&app, "tool_calls", row).await;
    }
    let r = app.admin("GET", &export(CALLS, "csv", &filter), None).await;
    let rows = by_name(&r.text);
    assert_eq!(column(&rows, "sekisho.jsonrpc_code"), ["-32601"; 3]);
    assert_eq!(column(&rows, "error.type"), ["-32601", "'-1+1", "-32601"]);
    let tools = [awkward, "'-", "plain 'x'"];
    assert_eq!(column(&rows, "gen_ai.tool.name"), tools);
}

/// The last `audit.exported`, once there are `n`.
async fn exported(app: &TestApp, n: usize) -> sekisho_testkit::audit::AuditRow {
    let started = Instant::now();
    loop {
        let mut rows = app.events("audit.exported").await;
        if rows.len() >= n {
            assert_eq!(rows.len(), n, "{rows:#?}");
            return rows.pop().unwrap();
        }
        assert!(started.elapsed() < Duration::from_secs(20), "not recorded");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn the_export_hash_matches_the_bytes() {
    let app = audit_app().await;
    let (ada, token) = app.sign_in("ada@example.com", &["eng"]).await;
    // More than two pages, all recorded at one time: only their IDs order them.
    sqlx::query(
        "insert into tool_calls (id, occurred_at, recorded_at, schema_version, kind, \
         actor_kind, actor_id, environment_id, environment_name, outcome, mcp_tool) \
         select gen_random_uuid(), $1, $1, 1, 'mcp', 'person', $2, $2, 'team', 'success', \
         'tool-' || n from generate_series(1, 2345) n",
    )
    .bind(before_now(Span::minutes(2)))
    .bind(ada)
    .execute(app.store.pool())
    .await
    .unwrap();
    let person = ada.to_string();
    let mut n = 0;
    for (format, content_type, by, path_format) in [
        ("ndjson", "application/x-ndjson", &app.token, true),
        ("csv", "text/csv", &token, true),
        // Asked for by what is accepted.
        ("csv", "text/csv", &app.token, false),
        ("ndjson", "application/x-ndjson", &app.token, false),
    ] {
        let window = hour(OffsetDateTime::now_utc());
        let mut params = vec![("kind", "mcp"), ("actor", person.as_str())];
        params.extend(window.iter().map(|(name, at)| (*name, at.as_str())));
        let mut filter = serde_json::Map::new();
        for (name, value) in &params {
            filter.insert((*name).to_owned(), json!(value));
        }
        if path_format {
            params.push(("format", format));
        }
        let mut request = app
            .http
            .get(format!("{}{}", app.base, with(CALLS, &params)))
            .bearer_auth(by);
        if !path_format {
            request = request.header("accept", content_type);
        }
        let r = request.send().await.unwrap();
        assert_eq!(r.status(), 200);
        let header = |name: &str| r.headers()[name].to_str().unwrap().to_owned();
        assert!(header("content-type").starts_with(content_type));
        assert_eq!(
            header("content-disposition"),
            format!("attachment; filename=\"sekisho-audit-calls.{format}\"")
        );
        let bytes = r.bytes().await.unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        let tools: HashSet<String> = if format == "csv" {
            column(&by_name(text), "gen_ai.tool.name")
                .into_iter()
                .collect()
        } else {
            let rows = lines(text);
            rows.iter()
                .map(|row| row["gen_ai.tool.name"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(tools.len(), 2345, "each once");
        let rows = text.lines().count() - usize::from(format == "csv");
        assert_eq!(rows, 2345);
        n += 1;
        let row = exported(&app, n).await;
        assert_eq!(row.outcome, "success");
        assert_eq!((&row.target_kind, &row.target_id), (&None, &None));
        assert_eq!(
            row.detail(),
            json!({
                "route": CALLS, "kind": "mcp", "format": format, "filter": filter,
                "rows": 2345, "bytes": bytes.len(), "sha256": hex(&Sha256::digest(&bytes)),
                "complete": true,
            })
        );
        let own = by.as_str() == token;
        assert_eq!(row.actor_id, Some(if own { ada } else { app.owner }));
    }
    // `format` wins over what is accepted, and any other type is the answer.
    let accepting = async |path: String, accept: &str| {
        let request = app.http.get(format!("{}{path}", app.base));
        let r = request.bearer_auth(&token).header("accept", accept);
        let r = r.send().await.unwrap();
        r.headers()["content-type"].to_str().unwrap().to_owned()
    };
    let path = export(EVENTS, "csv", &[]);
    let got = accepting(path, "application/x-ndjson").await;
    assert!(got.starts_with("text/csv"), "{got}");
    for accept in ["application/json", "*/*", "text/html,application/xml;q=0.9"] {
        let got = accepting(EVENTS.to_owned(), accept).await;
        assert!(got.starts_with("application/json"), "{accept}: {got}");
    }
    exported(&app, 5).await;

    // Nothing to give.
    let nobody = Uuid::from_u128(404).to_string();
    let filter = [("actor", nobody.as_str())];
    let r = app
        .admin("GET", &export(EVENTS, "csv", &filter), None)
        .await;
    assert_eq!(
        (r.status, r.text.as_str()),
        (200, &*format!("{EVENTS_HEADER}\r\n"))
    );
    let row = exported(&app, 6).await.detail();
    assert_eq!((&row["rows"], &row["complete"]), (&json!(0), &json!(true)));
    assert_eq!(row["bytes"], EVENTS_HEADER.len() + 2);
    let r = app
        .admin("GET", &export(EVENTS, "ndjson", &filter), None)
        .await;
    assert_eq!((r.status, r.text.as_str()), (200, ""));
    let row = exported(&app, 7).await.detail();
    assert_eq!((&row["rows"], &row["bytes"]), (&json!(0), &json!(0)));
    assert_eq!(row["sha256"], hex(&Sha256::digest(b"")));
    assert_eq!(app.events("audit.viewed").await.len(), 0);
}

/// Reads `response` to its end: the bytes, and whether it ended well.
async fn rest(mut response: reqwest::Response) -> (Vec<u8>, bool) {
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => bytes.extend_from_slice(&chunk),
            Ok(None) => return (bytes, true),
            Err(_) => return (bytes, false),
        }
    }
}

/// An export whose first page is on its way, and no more than that: its
/// reader has only begun. With the bytes it has taken.
async fn begun(app: &TestApp, token: &str) -> (reqwest::Response, Vec<u8>) {
    let path = export(CALLS, "ndjson", &[("kind", "model")]);
    let r = app.http.get(format!("{}{path}", app.base));
    let mut r = r.bearer_auth(token).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let first = r.chunk().await.unwrap().expect("a first chunk");
    tokio::time::sleep(Duration::from_millis(300)).await;
    (r, first.to_vec())
}

/// The record of the `n`th export, of 2,500 rows, which `ended` cut.
async fn cut(app: &TestApp, n: usize, ended: &str) -> Value {
    let row = exported(app, n).await;
    assert_eq!(row.outcome, "failure", "{ended}");
    let details = row.detail();
    assert_eq!(details["ended"], ended, "{details}");
    assert_eq!(details["complete"], false, "{details}");
    assert!(details["rows"].as_u64().unwrap() < 2_500, "{details}");
    details
}

/// It takes nothing any more, and comes back too late.
#[tokio::test]
async fn a_stalled_export_never_looks_whole() {
    let mut settings = settings();
    settings.export_stall = Duration::from_secs(2);
    let app = app_for_audit(settings, 20).await;
    put_large(&app, 2_500).await;
    let (slow, first) = begun(&app, &app.token).await;
    let details = cut(&app, 1, "stalled").await;
    let (bytes, whole) = rest(slow).await;
    assert!(!whole, "a stalled export ends in an error");
    let taken = (first.len() + bytes.len()) as u64;
    assert!(
        taken <= details["bytes"].as_u64().unwrap(),
        "{taken}: {details}"
    );
}

#[tokio::test]
async fn a_cut_export_never_looks_whole() {
    let app = audit_app().await;
    put_large(&app, 2_500).await;
    let (eve, eves) = app.sign_in("eve@example.com", &["eng"]).await;
    let marked = async |admin: bool| {
        let path = format!("/api/v1/users/{eve}");
        let r = app
            .admin("PATCH", &path, Some(json!({ "admin": admin })))
            .await;
        assert_eq!(r.status, 200, "{}", r.text);
    };
    marked(true).await;
    // The client goes away with the whole first page, while the second is
    // read: the record is of just what it has.
    let (mut r, mut taken) = begun(&app, &app.token).await;
    let mut lock = app.store.pool().begin().await.unwrap();
    sqlx::query("lock table model_calls in access exclusive mode")
        .execute(&mut *lock)
        .await
        .unwrap();
    while taken.iter().filter(|b| **b == b'\n').count() < 1_000 {
        taken.extend_from_slice(&r.chunk().await.unwrap().expect("more of the page"));
    }
    drop(r);
    let details = cut(&app, 1, "client_gone").await;
    lock.rollback().await.unwrap();
    assert_eq!(details["rows"], 1_000, "{details}");
    assert_eq!(details["bytes"], taken.len(), "{details}");
    assert_eq!(details["sha256"], hex(&Sha256::digest(&taken)));

    // The person isn't an admin any more, before the second page.
    let (r, _) = begun(&app, &eves).await;
    marked(false).await;
    assert!(!rest(r).await.1, "not allowed any more");
    cut(&app, 2, "not_allowed").await;

    // Their session ended.
    marked(true).await;
    let (r, _) = begun(&app, &eves).await;
    let session: Uuid = app.session_of(eve).await.parse().unwrap();
    let ctx = sekisho_core::audit::AuditContext::system();
    let now = OffsetDateTime::now_utc();
    let ended = app.store.end_session(&session, "revoked", now, &ctx).await;
    assert!(ended.unwrap());
    app.eventually(Duration::from_secs(3), "the session's end", || {
        app.state.auth().cache.session_ended(&session)
    })
    .await;
    assert!(!rest(r).await.1, "the session ended");
    cut(&app, 3, "not_allowed").await;

    // The database fails after the first page.
    let (r, _) = begun(&app, &app.token).await;
    let rename =
        |from: &str, to: &str| sqlx::AssertSqlSafe(format!("alter table {from} rename to {to}"));
    sqlx::query(rename("model_calls", "model_calls_away"))
        .execute(app.store.pool())
        .await
        .unwrap();
    assert!(!rest(r).await.1, "the database failed");
    cut(&app, 4, "error").await;
    sqlx::query(rename("model_calls_away", "model_calls"))
        .execute(app.store.pool())
        .await
        .unwrap();

    // Sekisho stops, and the record is there before the stop goes on.
    let (r, _) = begun(&app, &app.token).await;
    app.state.stop();
    let ended = app.state.exports_ended();
    tokio::time::timeout(Duration::from_secs(1), ended)
        .await
        .expect("a stop ends the exports");
    assert!(!rest(r).await.1, "stopped");
    cut(&app, 5, "stopped").await;
}

/// An export that nobody reads holds no connection and no place among the
/// audit's reads.
#[tokio::test]
async fn stalled_exports_leave_the_pool_free() {
    let connections = 4;
    let app = app_for_audit(settings(), connections).await;
    put_large(&app, 1_000).await;
    let mut stalled = Vec::new();
    for _ in 0..connections + 2 {
        let path = export(CALLS, "csv", &[("kind", "model")]);
        let r = app.http.get(format!("{}{path}", app.base));
        let mut r = r.bearer_auth(&app.token).send().await.unwrap();
        assert_eq!(r.status(), 200);
        assert!(r.chunk().await.unwrap().is_some());
        stalled.push(r);
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(app.events("audit.exported").await.len(), 0, "all still run");
    let small = with(EVENTS, &[("limit", "1")]);
    for path in ["/api/v1/me", &small] {
        let answer = app.admin("GET", path, None);
        let r = tokio::time::timeout(Duration::from_secs(5), answer)
            .await
            .unwrap_or_else(|_| panic!("{path} waits for the exports"));
        assert_eq!(r.status, 200, "{}", r.text);
    }
    drop(stalled);
}

/// What a filter may be fits in the record of its read.
#[tokio::test]
async fn the_longest_filter_fits_its_record() {
    let app = audit_app().await;
    // A quote is two bytes in JSON.
    let long = "\"".repeat(256);
    let target = format!("{}:{}", "\"".repeat(127), "\"".repeat(128));
    let longest = |names: &[&'static str]| {
        let name = names.iter().max_by_key(|name| name.len());
        (*name.unwrap()).to_owned()
    };
    let event = longest(sekisho_core::audit::EVENTS);
    let reason = longest(sekisho_core::audit::REASONS);
    let id = Uuid::from_u128(1).to_string();
    let now = OffsetDateTime::now_utc();
    // As many digits as fit in a time.
    let time = |ago: i64| {
        let at = (now - Span::minutes(ago)).replace_nanosecond(0).unwrap();
        let text = rfc(at).replace('Z', ".");
        format!("{text}{}Z", "0".repeat(255 - text.len()))
    };
    let (from, to) = (time(60), time(1));
    let common = [
        ("actor", id.as_str()),
        ("on_behalf_of", &id),
        ("environment", &long),
        ("credential", &long),
        ("request_id", &long),
        ("coding_tool", "claude-code"),
        ("from", &from),
        ("to", &to),
    ];
    let events = [
        ("event", event.as_str()),
        ("reason", &reason),
        ("key", &long),
        ("outcome", "success"),
        ("target", &target),
    ];
    let calls = [
        ("kind", "mcp"),
        ("tool", long.as_str()),
        ("target", &target),
    ];
    for (route, own) in [(EVENTS, &events[..]), (CALLS, &calls)] {
        let params: Vec<_> = common.iter().chain(own).copied().collect();
        let mut filter = serde_json::Map::new();
        for (name, value) in &params {
            filter.insert((*name).to_owned(), json!(value));
        }
        let r = app.admin("GET", &with(route, &params), None).await;
        assert_eq!(r.status, 200, "{}", r.text);
        let whole: Vec<_> = params
            .iter()
            .copied()
            .chain([("format", "ndjson")])
            .collect();
        let r = app.admin("GET", &with(route, &whole), None).await;
        assert_eq!(r.status, 200, "{}", r.text);
        for name in ["audit.viewed", "audit.exported"] {
            let rows = app.events(name).await;
            let found = rows
                .iter()
                .map(|row| row.detail())
                .find(|d| d["route"] == route);
            let details = found.unwrap_or_else(|| panic!("{name}: {rows:#?}"));
            assert_eq!(details["filter"], Value::Object(filter.clone()), "{name}");
        }
    }
}
