//! What the tests that read the audit share: rows to read, the routes'
//! queries, and exports that are cut.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;
use time::{Duration as Span, OffsetDateTime};
use uuid::Uuid;

use super::{Reply, TestApp};

pub const EVENTS: &str = "/api/v1/audit/events";
pub const CALLS: &str = "/api/v1/audit/calls";

pub fn rfc(at: OffsetDateTime) -> String {
    at.to_offset(time::UtcOffset::UTC).format(&Rfc3339).unwrap()
}

/// Now, in whole microseconds, less `ago`.
pub fn before_now(ago: Span) -> OffsetDateTime {
    let at = OffsetDateTime::now_utc() - ago;
    at.replace_nanosecond(at.nanosecond() / 1000 * 1000)
        .unwrap()
}

pub fn with(path: &str, params: &[(&str, &str)]) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.extend_pairs(params);
    format!("{path}?{}", query.finish())
}

/// The whole hour before `to`, as an export's window.
pub fn hour(to: OffsetDateTime) -> [(&'static str, String); 2] {
    [
        ("from", rfc(to - Span::hours(1))),
        ("to", rfc(to - Span::seconds(30))),
    ]
}

pub fn export(path: &str, format: &str, more: &[(&str, &str)]) -> String {
    let window = hour(OffsetDateTime::now_utc());
    let mut params = vec![("format", format)];
    params.extend(window.iter().map(|(name, at)| (*name, at.as_str())));
    params.extend(more);
    with(path, &params)
}

/// One row as a test wants it, with what every row needs beside it. It
/// happened a minute ago and was recorded then, unless it says.
pub async fn put(app: &TestApp, table: &str, row: Value) -> Uuid {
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
pub async fn put_large(app: &TestApp, n: i32) {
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

pub fn ids_in(list: &Value) -> Vec<Uuid> {
    let list = list.as_array().unwrap_or_else(|| panic!("no list: {list}"));
    list.iter()
        .map(|r| r["sekisho.id"].as_str().unwrap().parse().unwrap())
        .collect()
}

pub fn ids(reply: &Reply) -> Vec<Uuid> {
    assert_eq!(reply.status, 200, "{}", reply.text);
    ids_in(&reply.body["records"])
}

pub fn cursor(reply: &Reply) -> String {
    let cursor = reply.body["next_cursor"].as_str();
    cursor
        .unwrap_or_else(|| panic!("no cursor: {}", reply.text))
        .to_owned()
}

pub fn lines(text: &str) -> Vec<Value> {
    assert!(text.is_empty() || text.ends_with('\n'));
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The last `audit.exported`, once there are `n`.
pub async fn exported(app: &TestApp, n: usize) -> sekisho_testkit::audit::AuditRow {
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

/// Reads `response` to its end: the bytes, and whether it ended well.
pub async fn rest(mut response: reqwest::Response) -> (Vec<u8>, bool) {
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
pub async fn begun(app: &TestApp, token: &str) -> (reqwest::Response, Vec<u8>) {
    let path = export(CALLS, "ndjson", &[("kind", "model")]);
    let r = app.http.get(format!("{}{path}", app.base));
    let mut r = r.bearer_auth(token).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let first = r.chunk().await.unwrap().expect("a first chunk");
    tokio::time::sleep(Duration::from_millis(300)).await;
    (r, first.to_vec())
}

/// The record of the `n`th export, of 2,500 rows, which `ended` cut.
pub async fn cut(app: &TestApp, n: usize, ended: &str) -> Value {
    let row = exported(app, n).await;
    assert_eq!(row.outcome, "failure", "{ended}");
    let details = row.detail();
    assert_eq!(details["ended"], ended, "{details}");
    assert_eq!(details["complete"], false, "{details}");
    assert!(details["rows"].as_u64().unwrap() < 2_500, "{details}");
    details
}
