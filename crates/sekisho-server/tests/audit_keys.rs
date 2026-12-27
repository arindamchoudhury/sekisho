//! Audit keys (D383): who makes them, what one reads, that it opens nothing
//! else, and what the audit says of it.

mod common;

use std::collections::{BTreeSet, HashSet};
use std::io::Write;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use common::audit::*;
use common::*;
use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;
use time::{Duration as Span, OffsetDateTime};
use tracing_subscriber::util::SubscriberInitExt as _;
use uuid::Uuid;

const KEYS: &str = "/api/v1/audit-keys";

async fn audit_app() -> TestApp {
    app_for_audit(settings(), 20).await
}

/// An audit key of this name, made by the owner: its ID and its token.
async fn make(app: &TestApp, name: &str) -> (String, String) {
    made(&app.admin("POST", KEYS, Some(json!({ "name": name }))).await)
}

fn made(reply: &Reply) -> (String, String) {
    assert_eq!(reply.status, 201, "{}", reply.text);
    let field = |name: &str| reply.body[name].as_str().unwrap().to_owned();
    (field("id"), field("token"))
}

async fn revoke(app: &TestApp, id: &str) {
    let r = app
        .admin("POST", &format!("{KEYS}/{id}/revoke"), None)
        .await;
    assert_eq!(r.status, 204, "{}", r.text);
}

/// The key's time is up.
async fn expire(app: &TestApp, id: &str) {
    let done = sqlx::query("update audit_keys set expires_at = $2 where id = $1")
        .bind(id)
        .bind(OffsetDateTime::now_utc())
        .execute(app.store.pool())
        .await
        .unwrap();
    assert_eq!(done.rows_affected(), 1);
}

#[tokio::test]
async fn an_audit_key_reads_everything() {
    let app = audit_app().await;
    let (ada, _) = app.sign_in("ada@example.com", &["eng"]).await;
    let row = |more: Value| {
        let mut row = json!({ "actor_id": ada, "request_id": "req-1" });
        row.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        row
    };
    let address = json!({ "client_address": "192.0.2.1" });
    let event = put(&app, "audit_events", row(address)).await;
    let tool = put(&app, "tool_calls", row(json!({}))).await;
    let model = put(&app, "model_calls", row(json!({}))).await;
    let (id, token) = make(&app, "siem").await;
    let (second, seconds) = make(&app, "siem").await;
    let get = async |token: &str, path: &str| {
        let r = app.by(token, "GET", path, None).await;
        assert_eq!(r.status, 200, "{path}: {}", r.text);
        r
    };

    let adas = ada.to_string();
    let about_ada = [("actor", adas.as_str())];
    let r = get(&token, &with(EVENTS, &about_ada)).await;
    assert!(ids(&r).contains(&event));
    let mut found = r.body["records"].as_array().unwrap().iter();
    let hers = found.find(|r| r["sekisho.id"] == json!(event)).unwrap();
    assert_eq!(hers["client.address"], "192.0.2.1", "{hers}");
    let calls: HashSet<_> = ids(&get(&token, CALLS).await).into_iter().collect();
    assert_eq!(calls, HashSet::from([tool, model]));
    let r = get(&token, &format!("{CALLS}/req-1")).await;
    assert_eq!(ids_in(&r.body["events"]), [event]);
    assert_eq!(ids_in(&r.body["calls"]).len(), 2);
    for (route, expected) in [(EVENTS, event), (CALLS, tool)] {
        for format in ["ndjson", "csv"] {
            let r = get(&token, &export(route, format, &[])).await;
            assert!(r.text.contains(&expected.to_string()), "{route} {format}");
        }
    }

    // Who read: the key, which is nobody.
    exported(&app, 4).await;
    for (name, n) in [("audit.viewed", 3), ("audit.exported", 4)] {
        let rows = app.events(name).await;
        assert_eq!(rows.len(), n, "{name}: {rows:#?}");
        for row in rows {
            assert_eq!(row.outcome, "success");
            assert_eq!(row.actor_kind, "audit_key");
            assert_eq!(row.actor_name.as_deref(), Some("siem"));
            assert_eq!((row.actor_id, row.on_behalf_of_id), (None, None));
            assert_eq!(row.credential_kind.as_deref(), Some("audit_key"));
            assert_eq!(row.credential_id.as_deref(), Some(id.as_str()));
        }
    }

    // One read with two keys of one name is two records, and the same key's
    // again only counts.
    let team = with(EVENTS, &[("environment", "team")]);
    for token in [&token, &seconds, &token] {
        get(token, &team).await;
    }
    let mut rows = app.events("audit.viewed").await;
    rows.retain(|row| row.detail()["filter"]["environment"] == "team");
    let mut keys: Vec<_> = rows
        .iter()
        .map(|row| (row.credential_id.clone().unwrap(), row.count))
        .collect();
    keys.sort();
    let mut expected = [(id, 2), (second, 1)];
    expected.sort();
    assert_eq!(keys, expected);

    // An administrator finds both by the filters.
    let by_key = with(EVENTS, &[("credential", &expected[0].0)]);
    assert!(!ids(&app.admin("GET", &by_key, None).await).is_empty());
    let of_key = with(
        EVENTS,
        &[("key", &expected[0].0), ("event", "audit_key.created")],
    );
    assert_eq!(ids(&app.admin("GET", &of_key, None).await).len(), 1);
}

/// Every route of the API, from its router's source: one added later is here by
/// itself.
#[tokio::test]
async fn an_audit_key_opens_nothing_else() {
    let app = audit_app().await;
    let (id, token) = make(&app, "siem").await;
    let mut opened = BTreeSet::new();
    let mut refused = 0;
    for route in routes(ROUTER) {
        let r = app.by(&token, &route.method, &route.filled(), None).await;
        if r.status == 401 {
            refused += 1;
        } else {
            opened.insert(format!("{} {}", route.method, route.path));
        }
    }
    let expected = [
        format!("GET {CALLS}"),
        format!("GET {CALLS}/{{request_id}}"),
        format!("GET {EVENTS}"),
    ];
    assert_eq!(opened, BTreeSet::from(expected));
    assert!(refused > 100, "found only {refused} methods");

    // A leaked one that is tried out can be found by its ID.
    let rows = app.events("auth.refused").await;
    let on_the_api: Vec<_> = rows
        .iter()
        .filter(|row| row.route.as_deref() == Some("api"))
        .collect();
    assert_eq!(on_the_api.len(), 1, "one row a minute: {rows:#?}");
    let row = on_the_api[0];
    assert_eq!(row.reason.as_deref(), Some("invalid_token"));
    assert_eq!((row.actor_kind.as_str(), row.actor_id), ("anonymous", None));
    assert_eq!(row.actor_name, None);
    assert_eq!(row.credential_kind.as_deref(), Some("audit_key"));
    assert_eq!(row.credential_id.as_deref(), Some(id.as_str()));
    // The gateway agents' endpoint names no key.
    let internal: Vec<_> = rows
        .iter()
        .filter(|row| row.route.as_deref() == Some("internal"))
        .collect();
    assert_eq!(internal.len(), 1, "{rows:#?}");
    assert_eq!(internal[0].credential_id, None);

    // An ID that isn't there is the sender's own words.
    let secret = token.rsplit_once(&id).unwrap().1;
    let nobodys = format!("sekaudit_aaaaaaaaaaaa{secret}");
    let r = app.by(&nobodys, "GET", "/api/v1/me", None).await;
    assert_eq!(r.status, 401);
    let said = r.body["message"].as_str().unwrap();
    assert!(
        said.contains("audit keys only on /api/v1/audit"),
        "where each kind works: {said}"
    );
    let row = app.events("auth.refused").await.pop().unwrap();
    assert_eq!(row.reason.as_deref(), Some("invalid_token"));
    assert_eq!((row.credential_kind, row.credential_id), (None, None));
    assert!(!row.text.contains("aaaaaaaaaaaa"), "{}", row.text);
}

#[tokio::test]
async fn an_admin_lists_and_revokes_audit_keys() {
    let app = audit_app().await;
    let r = app.admin("GET", KEYS, None).await;
    assert_eq!((r.status, &r.body), (200, &json!([])), "{}", r.text);
    let now = OffsetDateTime::now_utc();
    let (first, _) = make(&app, "first").await;
    let (second, _) = make(&app, "second").await;
    let until = before_now(-Span::days(365)) - Span::minutes(1);
    let body = json!({ "name": "third", "expires_at": rfc(until) });
    let r = app.admin("POST", KEYS, Some(body)).await;
    let (third, _) = made(&r);
    assert_eq!(r.body["state"], "active");
    assert_eq!(r.body["expires_at"], rfc(until));
    revoke(&app, &first).await;
    expire(&app, &second).await;

    let r = app.admin("GET", KEYS, None).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let list = r.body.as_array().unwrap();
    let shown: Vec<_> = list
        .iter()
        .map(|key| (key["id"].as_str().unwrap(), key["state"].as_str().unwrap()))
        .collect();
    let expected = [
        (third.as_str(), "active"),
        (&second, "expired"),
        (&first, "revoked"),
    ];
    assert_eq!(shown, expected, "newest first");
    for key in list {
        let names: BTreeSet<_> = key.as_object().unwrap().keys().cloned().collect();
        let expected = [
            "id",
            "name",
            "state",
            "created_by",
            "created_by_email",
            "created_at",
            "expires_at",
            "revoked_at",
        ];
        assert_eq!(names, expected.map(str::to_owned).into(), "and no secret");
        assert_eq!(key["created_by"], json!(app.owner));
        assert_eq!(key["created_by_email"], "admin@example.com");
    }
    assert!(list[2]["revoked_at"].is_string() && list[0]["revoked_at"].is_null());
    // 90 days, when it isn't said.
    let ends = OffsetDateTime::parse(list[2]["expires_at"].as_str().unwrap(), &Rfc3339).unwrap();
    let life = ends - now;
    assert!(life >= Span::days(90) && life < Span::days(90) + Span::minutes(5));

    // Again is fine, and changes nothing; one that isn't there isn't found.
    let before = list[2]["revoked_at"].clone();
    revoke(&app, &first).await;
    let r = app.admin("GET", KEYS, None).await;
    assert_eq!(r.body[2]["revoked_at"], before);
    assert_eq!(app.events("audit_key.revoked").await.len(), 1);
    for id in ["aaaaaaaaaaaa", "not-an-id"] {
        let path = format!("{KEYS}/{id}/revoke");
        let r = app.admin("POST", &path, None).await;
        assert_eq!(r.status, 404, "{id}: {}", r.text);
    }

    let past = rfc(now - Span::hours(1));
    let far = rfc(now + Span::days(366));
    for (body, status, field) in [
        (json!({ "name": "x", "owner": app.owner }), 400, None),
        (json!({ "name": "x", "expires_at": "tomorrow" }), 400, None),
        (json!({}), 400, None),
        (json!({ "name": "" }), 422, Some("name")),
        (
            json!({ "name": "x", "expires_at": past }),
            422,
            Some("expires_at"),
        ),
        (
            json!({ "name": "x", "expires_at": far }),
            422,
            Some("expires_at"),
        ),
    ] {
        let r = app.admin("POST", KEYS, Some(body.clone())).await;
        assert_eq!(r.status, status, "{body}: {}", r.text);
        let named = r.body["fields"][0]["field"].as_str();
        assert_eq!(named, field, "{body}: {}", r.text);
    }
}

#[tokio::test]
async fn only_admins_manage_audit_keys() {
    let app = audit_app().await;
    app.provider_and_model().await;
    assert_eq!(app.put_env("team", &["mock-model"]).await.status, 200);
    let env_key = app.owners_key("team", "laptop").await;
    let env_key = env_key.body["token"].as_str().unwrap().to_owned();
    let (_, person) = app.sign_in("ada@example.com", &["eng"]).await;
    let (_, auditor) = app.sign_in("eve@example.com", &[AUDITOR_GROUP]).await;
    let (id, token) = make(&app, "siem").await;
    let act = format!("{KEYS}/{id}/revoke");
    for (what, who, status) in [
        ("a person", &person, 403),
        ("an auditor", &auditor, 403),
        ("an environment key", &env_key, 401),
        ("an audit key", &token, 401),
    ] {
        for (method, path, body) in [
            ("GET", KEYS, None),
            ("POST", KEYS, Some(json!({ "name": "mine" }))),
            ("POST", &act, None),
        ] {
            let r = app.by(who, method, path, body).await;
            assert_eq!(r.status, status, "{method} {path} by {what}: {}", r.text);
        }
    }
    let r = app.admin("GET", KEYS, None).await;
    assert_eq!(r.body.as_array().unwrap().len(), 1, "{}", r.text);
    assert_eq!(r.body[0]["state"], "active");
}

#[tokio::test]
async fn a_refused_audit_key_is_recorded() {
    let app = audit_app().await;
    let (good, token) = make(&app, "good").await;
    let (revoked, revokeds) = make(&app, "revoked").await;
    let (expired, expireds) = make(&app, "expired").await;
    revoke(&app, &revoked).await;
    expire(&app, &expired).await;
    let secret = token.rsplit_once(&good).unwrap().1;
    let unknown = format!("sekaudit_aaaaaaaaaaaa{secret}");
    // Another key's secret.
    let wrong = format!(
        "sekaudit_{good}{}",
        revokeds.rsplit_once(&revoked).unwrap().1
    );
    for (token, message, reason, actor, id) in [
        (&unknown, "unknown key", "unknown_key", None, None),
        (&wrong, "unknown key", "unknown_key", None, Some(&good)),
        (
            &revokeds,
            "this key was revoked",
            "revoked",
            Some("revoked"),
            Some(&revoked),
        ),
        (
            &expireds,
            "this key has expired",
            "expired",
            Some("expired"),
            Some(&expired),
        ),
    ] {
        let before = app.events("auth.refused").await.len();
        for path in [EVENTS, CALLS, &format!("{CALLS}/req-1")] {
            let r = app.by(token, "GET", path, None).await;
            assert_eq!(r.status, 401, "{path}: {}", r.text);
            assert_eq!(r.body["message"], message);
            assert!(r.headers.contains_key("www-authenticate"));
        }
        let rows = app.events("auth.refused").await;
        assert_eq!(rows.len(), before + 1, "{rows:#?}");
        let row = &rows[before];
        assert_eq!(row.reason.as_deref(), Some(reason));
        let kind = actor.map_or("anonymous", |_| "audit_key");
        assert_eq!((row.actor_kind.as_str(), row.actor_id), (kind, None));
        assert_eq!(row.actor_name.as_deref(), actor);
        assert_eq!(row.credential_id.as_ref(), id);
        let kind = id.map(|_| "audit_key");
        assert_eq!(row.credential_kind.as_deref(), kind);
    }
    // The good one still reads.
    assert_eq!(app.by(&token, "GET", EVENTS, None).await.status, 200);
}

#[tokio::test]
async fn a_revoked_audit_key_ends_its_export() {
    let app = audit_app().await;
    put_large(&app, 2_500).await;
    let (id, token) = make(&app, "revoked").await;
    let (r, _) = begun(&app, &token).await;
    revoke(&app, &id).await;
    assert!(!rest(r).await.1, "revoked");
    cut(&app, 1, "not_allowed").await;

    let (id, token) = make(&app, "expires").await;
    let (r, _) = begun(&app, &token).await;
    expire(&app, &id).await;
    assert!(!rest(r).await.1, "expired");
    cut(&app, 2, "not_allowed").await;
    let row = exported(&app, 2).await;
    assert_eq!(row.actor_name.as_deref(), Some("expires"));
    assert_eq!(row.credential_id.as_deref(), Some(id.as_str()));

    // One that goes on has it all.
    let (_, token) = make(&app, "good").await;
    let (r, _) = begun(&app, &token).await;
    assert!(rest(r).await.1);
    assert_eq!(exported(&app, 3).await.outcome, "success");
}

/// A pull goes on with another key: the cursor belongs to the query, not to
/// who asks.
#[tokio::test]
async fn replacing_a_key_misses_nothing() {
    let app = audit_app().await;
    let (old, olds) = make(&app, "siem").await;
    let from = rfc(before_now(Span::hours(1)));
    let write = async |n: usize| {
        let mut written = Vec::new();
        for _ in 0..n {
            written.push(put(&app, "tool_calls", json!({})).await);
        }
        written
    };
    let mut written = write(3).await;
    let start = [("order", "recorded"), ("from", from.as_str())];
    let mut path = with(CALLS, &[start[0], start[1], ("limit", "2")]);
    let mut pulled: Vec<Uuid> = Vec::new();
    let mut pull = async |token: &str| {
        let r = app.by(token, "GET", &path, None).await;
        let found = ids(&r);
        let next = cursor(&r);
        path = with(
            CALLS,
            &[("order", "recorded"), ("limit", "2"), ("cursor", &next)],
        );
        pulled.extend(&found);
        found.len()
    };
    assert_eq!(pull(&olds).await, 2);
    written.extend(write(2).await);
    let (_, news) = make(&app, "siem").await;
    assert_eq!(pull(&news).await, 2);
    written.extend(write(2).await);
    // Both work until the old one is revoked.
    assert_eq!(pull(&olds).await, 2);
    revoke(&app, &old).await;
    assert_eq!(pull(&news).await, 1);
    written.extend(write(1).await);
    assert_eq!(pull(&news).await, 1);
    assert_eq!(pull(&news).await, 0);
    assert_eq!(
        pulled, written,
        "each once, in the order they were recorded"
    );
}

#[tokio::test]
async fn an_audit_key_outlives_its_maker() {
    let app = audit_app().await;
    let (eve, eves) = app.sign_in("eve@example.com", &[ADMIN_GROUP]).await;
    let body = json!({ "name": "siem" });
    let r = app.by(&eves, "POST", KEYS, Some(body)).await;
    let (id, token) = made(&r);
    let ends = r.body["expires_at"].clone();
    // Not hers, so not in the answer.
    make(&app, "another").await;
    let path = format!("/api/v1/users/{eve}/offboard");
    let r = app.admin("POST", &path, Some(json!({}))).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let expected = json!([{ "id": id, "name": "siem", "expires_at": ends }]);
    assert_eq!(r.body["audit_keys_made"], expected, "{}", r.text);
    assert_eq!(app.by(&eves, "GET", EVENTS, None).await.status, 401);
    assert_eq!(app.by(&token, "GET", EVENTS, None).await.status, 200);
    // The list still says who made it.
    let r = app.admin("GET", KEYS, None).await;
    let list = r.body.as_array().unwrap();
    let key = list.iter().find(|key| key["id"] == json!(id)).unwrap();
    assert_eq!(key["created_by_email"], "eve@example.com");
    assert_eq!(key["state"], "active");
}

/// All that this process logs, at every level: other tests' lines are here
/// too, and hold other tokens.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

static LOGGED: LazyLock<Lines> = LazyLock::new(|| {
    let lines = Lines::default();
    let to = lines.clone();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || to.clone())
        .finish()
        .init();
    lines
});

#[tokio::test]
async fn the_token_is_shown_once() {
    LazyLock::force(&LOGGED);
    let app = audit_app().await;
    let r = app
        .admin("POST", KEYS, Some(json!({ "name": "siem" })))
        .await;
    let (id, token) = made(&r);
    let secret = &token.rsplit_once(&id).unwrap().1[1..];
    assert_eq!(secret.len(), 43);
    // Used where it works and where it doesn't, then listed and revoked.
    assert_eq!(app.by(&token, "GET", EVENTS, None).await.status, 200);
    let r = app
        .by(&token, "GET", &export(EVENTS, "csv", &[]), None)
        .await;
    assert_eq!(r.status, 200);
    exported(&app, 1).await;
    assert_eq!(app.by(&token, "GET", "/api/v1/me", None).await.status, 401);
    revoke(&app, &id).await;
    assert_eq!(app.by(&token, "GET", EVENTS, None).await.status, 401);
    let list = app.admin("GET", KEYS, None).await.text;
    let every = with(EVENTS, &[("limit", "1000")]);
    let read = app.admin("GET", &every, None).await.text;
    let rows: Vec<String> = app
        .audit_rows()
        .await
        .into_iter()
        .map(|row| row.text)
        .collect();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let logged = String::from_utf8_lossy(&LOGGED.0.lock().unwrap()).into_owned();
    assert!(logged.contains("made an audit key"), "the log is captured");
    for (what, text) in [
        ("the list", list),
        ("the audit's answer", read),
        ("the records", rows.join("\n")),
        ("the log", logged),
    ] {
        assert!(text.contains(&id), "{what} names the key");
        assert!(!text.contains(secret), "{what} holds the secret");
    }
}
