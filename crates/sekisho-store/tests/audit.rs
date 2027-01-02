//! The audit store: append-only tables, monthly partitions and the writer
//! (plan 6, Task 3; D357, D358, D359).

mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use sekisho_core::audit::{
    Actor, AuditContext, AuditEvent, Credential, CredentialKind, EnvRef, Outcome, Target,
};
use sekisho_core::coding_tool::{ToolInfo, ToolName};
use sekisho_core::semconv::{SCHEMA_VERSION, field_name};
use sekisho_store::audit::{self, AuditWriter, CallKind, ToolCall, WriterOptions, mcp_outcome};
use sekisho_store::{Store, StoreOptions};
use serde_json::json;
use sqlx::Row;
use time::{Date, Month, OffsetDateTime};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use uuid::Uuid;

fn utc(year: i32, month: Month, day: u8, h: u8, m: u8, s: u8, micro: u32) -> OffsetDateTime {
    Date::from_calendar_date(year, month, day)
        .unwrap()
        .with_hms_micro(h, m, s, micro)
        .unwrap()
        .assume_utc()
}

/// A time with whole microseconds, as PostgreSQL keeps them.
fn now() -> OffsetDateTime {
    let now = OffsetDateTime::now_utc();
    now.replace_nanosecond(now.nanosecond() / 1000 * 1000)
        .unwrap()
}

fn refusal(address: &str, at: OffsetDateTime) -> AuditEvent {
    AuditEvent::new("access.refused", Outcome::Failure, Actor::anonymous(), at)
        .with_reason("wrong_environment")
        .with_credential(Credential {
            kind: CredentialKind::Key,
            id: "k1".into(),
        })
        .with_client_address(address.parse().unwrap())
        .with_route("model")
}

async fn count(store: &Store, event: &str) -> i64 {
    sqlx::query_scalar("select count(*) from audit_events where event = $1")
        .bind(event)
        .fetch_one(store.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_recorded_event_reads_back_whole() {
    let (store, _) = common::store().await;
    let at = now();
    store.ensure_partitions(at).await.unwrap();
    let (agent, creator, env) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    let event = AuditEvent::new(
        "key.created",
        Outcome::Success,
        Actor {
            kind: sekisho_core::audit::ActorKind::Agent,
            id: Some(agent),
            name: Some("report-bot".into()),
            on_behalf_of: Some((creator, "Ada".into())),
        },
        at,
    )
    .with_credential(Credential {
        kind: CredentialKind::Session,
        id: "sess-1".into(),
    })
    .with_environment(EnvRef {
        id: env,
        name: "prod".into(),
    })
    .with_client_address("203.0.113.9".parse().unwrap())
    .with_user_agent("claude-cli/2.1.0 (external, cli)")
    .with_tool(ToolInfo {
        name: ToolName::ClaudeCode,
        version: Some("2.1.0".into()),
        session: Some("s-1".into()),
    })
    .with_request_id("req-1")
    .with_trace_id("4bf92f3577b34da6a3ce929d0e0e4736")
    .with_route("model")
    .with_target(Target {
        kind: "key",
        id: Some("abc".into()),
        name: Some("laptop".into()),
    })
    .with_before(json!({"name": "old"}))
    .with_after(json!({"name": "new"}))
    .with_details(json!({"personal_connections": true}));

    let mut conn = store.pool().acquire().await.unwrap();
    let id = audit::record(&mut conn, &event).await.unwrap();
    drop(conn);

    let row = sqlx::query(
        "select id, occurred_at, recorded_at, schema_version, event, outcome, reason, \
         actor_kind, actor_id, actor_name, on_behalf_of_id, on_behalf_of_name, \
         credential_kind, credential_id, environment_id, environment_name, \
         host(client_address) as address, user_agent, tool_name, tool_version, tool_session, \
         request_id, trace_id, route, target_kind, target_id, target_name, \
         before::text as before, after::text as after, details::text as details, \
         count, first_seen, last_seen from audit_events where id = $1",
    )
    .bind(id)
    .fetch_one(store.pool())
    .await
    .unwrap();
    let text = |column: &str| row.get::<Option<String>, _>(column);
    assert_eq!(row.get::<OffsetDateTime, _>("occurred_at"), at);
    assert!(row.get::<OffsetDateTime, _>("recorded_at") >= at);
    assert_eq!(
        i32::from(row.get::<i16, _>("schema_version")),
        i32::from(SCHEMA_VERSION)
    );
    assert_eq!(text("event").as_deref(), Some("key.created"));
    assert_eq!(text("outcome").as_deref(), Some("success"));
    assert_eq!(text("reason"), None);
    assert_eq!(text("actor_kind").as_deref(), Some("agent"));
    assert_eq!(row.get::<Option<Uuid>, _>("actor_id"), Some(agent));
    assert_eq!(text("actor_name").as_deref(), Some("report-bot"));
    assert_eq!(row.get::<Option<Uuid>, _>("on_behalf_of_id"), Some(creator));
    assert_eq!(text("on_behalf_of_name").as_deref(), Some("Ada"));
    assert_eq!(text("credential_kind").as_deref(), Some("session"));
    assert_eq!(text("credential_id").as_deref(), Some("sess-1"));
    assert_eq!(row.get::<Option<Uuid>, _>("environment_id"), Some(env));
    assert_eq!(text("environment_name").as_deref(), Some("prod"));
    assert_eq!(text("address").as_deref(), Some("203.0.113.9"));
    assert_eq!(
        text("user_agent").as_deref(),
        Some("claude-cli/2.1.0 (external, cli)")
    );
    assert_eq!(text("tool_name").as_deref(), Some("claude-code"));
    assert_eq!(text("tool_version").as_deref(), Some("2.1.0"));
    assert_eq!(text("tool_session").as_deref(), Some("s-1"));
    assert_eq!(text("request_id").as_deref(), Some("req-1"));
    assert_eq!(
        text("trace_id").as_deref(),
        Some("4bf92f3577b34da6a3ce929d0e0e4736")
    );
    assert_eq!(text("route").as_deref(), Some("model"));
    assert_eq!(text("target_kind").as_deref(), Some("key"));
    assert_eq!(text("target_id").as_deref(), Some("abc"));
    assert_eq!(text("target_name").as_deref(), Some("laptop"));
    let json = |column: &str| -> serde_json::Value {
        serde_json::from_str(&text(column).unwrap()).unwrap()
    };
    assert_eq!(json("before"), json!({"name": "old"}));
    assert_eq!(json("after"), json!({"name": "new"}));
    assert_eq!(json("details"), json!({"personal_connections": true}));
    assert_eq!(row.get::<i32, _>("count"), 1);
    assert_eq!(row.get::<OffsetDateTime, _>("first_seen"), at);
    assert_eq!(row.get::<OffsetDateTime, _>("last_seen"), at);

    // The id is a version 7 UUID, the one `record` bound.
    assert_eq!(id.get_version_num(), 7);
}

#[tokio::test]
async fn audit_rows_refuse_update_and_delete() {
    let (store, _) = common::store().await;
    let at = now();
    store.ensure_partitions(at).await.unwrap();
    // A partition made later gets the trigger too.
    let later = utc(2031, Month::March, 10, 12, 0, 0, 0);
    store.ensure_partitions(later).await.unwrap();
    let mut conn = store.pool().acquire().await.unwrap();
    for when in [at, utc(2031, Month::March, 11, 0, 0, 0, 0)] {
        let event = AuditEvent::new("auth.succeeded", Outcome::Success, Actor::system(), when);
        audit::record(&mut conn, &event).await.unwrap();
    }
    drop(conn);
    let partitions: Vec<String> = sqlx::query_scalar(
        "select c.relname::text from pg_inherits i join pg_class c on c.oid = i.inhrelid \
         where i.inhparent = 'audit_events'::regclass and c.relname like '%_y2031m03'",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert_eq!(partitions, ["audit_events_y2031m03"]);

    for statement in [
        "update audit_events set reason = 'x'",
        "delete from audit_events",
        // Straight on a partition, around the parent.
        "update audit_events_y2031m03 set reason = 'x'",
        "delete from audit_events_y2031m03",
    ] {
        let error = sqlx::query(statement)
            .execute(store.pool())
            .await
            .expect_err(statement);
        assert!(
            error.to_string().contains("audit records are append-only"),
            "{statement}: {error}"
        );
    }
    // Neither the rows nor the count changed.
    assert_eq!(count(&store, "auth.succeeded").await, 2);
    // The same for the tool calls' table, on a partition made at migration.
    let error = sqlx::query("delete from tool_calls")
        .execute(store.pool())
        .await;
    // No row to delete is no error; a row is refused (Task 7 writes them).
    assert!(error.is_ok());
    sqlx::query(
        "insert into tool_calls (occurred_at, schema_version, kind, actor_kind, \
         environment_id, environment_name, outcome) \
         values ($1, 1, 'mcp', 'person', $2, 'prod', 'success')",
    )
    .bind(at)
    .bind(Uuid::from_u128(9))
    .execute(store.pool())
    .await
    .unwrap();
    let error = sqlx::query("update tool_calls set outcome = 'failure'")
        .execute(store.pool())
        .await
        .expect_err("update");
    assert!(error.to_string().contains("audit records are append-only"));
}

#[tokio::test]
async fn month_edges_land_in_the_right_partition() {
    let (store, _) = common::store().await;
    store
        .ensure_partitions(utc(2026, Month::December, 15, 9, 0, 0, 0))
        .await
        .unwrap();
    let last = utc(2026, Month::December, 31, 23, 59, 59, 999_999);
    let first = utc(2027, Month::January, 1, 0, 0, 0, 0);
    let mut conn = store.pool().acquire().await.unwrap();
    for at in [last, first] {
        let event = AuditEvent::new("auth.succeeded", Outcome::Success, Actor::system(), at);
        audit::record(&mut conn, &event).await.unwrap();
    }
    drop(conn);
    let rows: Vec<(OffsetDateTime, String)> = sqlx::query_as(
        "select occurred_at, tableoid::regclass::text from audit_events \
         where event = 'auth.succeeded' order by occurred_at",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert_eq!(
        rows,
        [
            (last, "audit_events_y2026m12".to_owned()),
            (first, "audit_events_y2027m01".to_owned()),
        ]
    );
    // A month with no partition has no catch-all: the insert fails.
    let mut conn = store.pool().acquire().await.unwrap();
    let event = AuditEvent::new(
        "auth.succeeded",
        Outcome::Success,
        Actor::system(),
        utc(2026, Month::March, 3, 0, 0, 0, 0),
    );
    assert!(audit::record(&mut conn, &event).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ensure_partitions_is_idempotent_and_safe_at_once() {
    let (store, _) = common::store().await;
    let at = utc(2030, Month::May, 20, 8, 0, 0, 0);
    let tasks: Vec<_> = (0..4)
        .map(|_| {
            let store = store.clone();
            tokio::spawn(async move { store.ensure_partitions(at).await })
        })
        .collect();
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    store.ensure_partitions(at).await.unwrap();
    // The month and two ahead, for each partitioned table.
    let names: Vec<String> = sqlx::query_scalar(
        "select c.relname::text from pg_inherits i join pg_class c on c.oid = i.inhrelid \
         where c.relname ~ '_y2030m0[5-9]$' order by 1",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert_eq!(
        names,
        [
            "audit_events_y2030m05",
            "audit_events_y2030m06",
            "audit_events_y2030m07",
            "model_calls_y2030m05",
            "model_calls_y2030m06",
            "model_calls_y2030m07",
            "tool_calls_y2030m05",
            "tool_calls_y2030m06",
            "tool_calls_y2030m07",
        ]
    );
    // A migrated database already holds the current month's.
    let this_month: i64 = sqlx::query_scalar(
        "select count(*) from pg_inherits i join pg_class c on c.oid = i.inhrelid \
         where i.inhparent = 'audit_events'::regclass and c.relname = $1",
    )
    .bind(format!(
        "audit_events_y{}m{:02}",
        OffsetDateTime::now_utc().year(),
        u8::from(OffsetDateTime::now_utc().month())
    ))
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(this_month, 1);
}

#[tokio::test]
async fn the_writer_collapses_identical_refusals() {
    let (store, _) = common::store().await;
    let base = now();
    store.ensure_partitions(base).await.unwrap();
    let (writer, handle) = AuditWriter::start(store.clone(), 10_000);
    let started = Instant::now();
    for i in 0..100 {
        writer.submit(refusal(
            "198.51.100.7",
            base + time::Duration::milliseconds(i),
        ));
    }
    // Another address is another row.
    writer.submit(refusal("198.51.100.8", base));
    // A success is never collapsed.
    for _ in 0..3 {
        writer.submit(
            AuditEvent::new("auth.succeeded", Outcome::Success, Actor::system(), base)
                .with_credential(Credential {
                    kind: CredentialKind::Key,
                    id: "k1".into(),
                })
                .with_client_address("198.51.100.7".parse().unwrap())
                .with_route("model"),
        );
    }
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "submit never waits"
    );
    writer.flush().await;

    let rows = sqlx::query(
        "select host(client_address) as address, count, first_seen, last_seen, occurred_at \
         from audit_events where event = 'access.refused' order by client_address",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert_eq!(rows.len(), 2, "one row for each address");
    assert_eq!(
        rows[0].get::<Option<String>, _>("address").as_deref(),
        Some("198.51.100.7")
    );
    assert_eq!(rows[0].get::<i32, _>("count"), 100);
    assert_eq!(rows[0].get::<OffsetDateTime, _>("first_seen"), base);
    assert_eq!(
        rows[0].get::<OffsetDateTime, _>("last_seen"),
        base + time::Duration::milliseconds(99)
    );
    assert_eq!(rows[0].get::<OffsetDateTime, _>("occurred_at"), base);
    assert_eq!(rows[1].get::<i32, _>("count"), 1);
    assert_eq!(count(&store, "auth.succeeded").await, 3);
    let singles: i64 = sqlx::query_scalar(
        "select count(*) from audit_events where event = 'auth.succeeded' and count = 1",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(singles, 3);

    // After a flush the same refusal starts a new row.
    writer.submit(refusal("198.51.100.7", base));
    writer.flush().await;
    assert_eq!(count(&store, "access.refused").await, 3);
    assert_eq!(writer.lost(), 0);
    drop(writer);
    handle.await.unwrap();
}

/// Some refusals name a person and show no credential (a code redeemed for a
/// disabled person, say): two people at one address stay apart, while
/// refusals that name nobody are still one record (D359).
#[tokio::test]
async fn a_collapsed_record_names_only_its_own_person() {
    let (store, _) = common::store().await;
    let base = now();
    store.ensure_partitions(base).await.unwrap();
    let (writer, handle) = AuditWriter::start(store.clone(), 10_000);
    let refused = |actor: Actor| {
        AuditEvent::new("access.refused", Outcome::Failure, actor, base)
            .with_reason("user_disabled")
            .with_client_address("198.51.100.7".parse().unwrap())
            .with_route("oauth")
    };
    let (ada, bob) = (Uuid::now_v7(), Uuid::now_v7());
    for _ in 0..3 {
        writer.submit(refused(Actor::person(ada, "ada")));
        writer.submit(refused(Actor::person(bob, "bob")));
        writer.submit(refused(Actor::anonymous()));
        writer.submit(refused(Actor::anonymous()));
    }
    writer.flush().await;

    let rows: Vec<(String, Option<Uuid>, Option<String>, i32)> = sqlx::query_as(
        "select actor_kind, actor_id, actor_name, count from audit_events \
         where event = 'access.refused' order by actor_kind, actor_name",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert_eq!(
        rows,
        [
            ("anonymous".into(), None, None, 6),
            ("person".into(), Some(ada), Some("ada".into()), 3),
            ("person".into(), Some(bob), Some("bob".into()), 3),
        ]
    );
    drop(writer);
    handle.await.unwrap();
}

/// What someone tries in a second environment within the minute isn't counted
/// in the first one's record, where a search for the second wouldn't find it
/// (D359). A refusal in no known environment is apart from both.
#[tokio::test]
async fn refusals_in_two_environments_are_two_rows() {
    let (store, _) = common::store().await;
    let base = now();
    store.ensure_partitions(base).await.unwrap();
    let (writer, handle) = AuditWriter::start(store.clone(), 10_000);
    let env = |id: u128, name: &str| EnvRef {
        id: Uuid::from_u128(id),
        name: name.into(),
    };
    for _ in 0..3 {
        writer.submit(refusal("198.51.100.7", base).with_environment(env(1, "staging")));
        writer.submit(refusal("198.51.100.7", base).with_environment(env(2, "prod")));
        writer.submit(refusal("198.51.100.7", base));
    }
    writer.flush().await;

    let rows: Vec<(Option<String>, i32)> = sqlx::query_as(
        "select environment_name, count from audit_events \
         where event = 'access.refused' order by environment_name nulls last",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert_eq!(
        rows,
        [
            (Some("prod".into()), 3),
            (Some("staging".into()), 3),
            (None, 3)
        ]
    );
    drop(writer);
    handle.await.unwrap();
}

/// A refused connection names whose account it was for: one record never counts
/// another person's. What other refusals are about doesn't part them.
#[tokio::test]
async fn refusals_about_two_people_are_two_rows() {
    let (store, _) = common::store().await;
    let base = now();
    store.ensure_partitions(base).await.unwrap();
    let (writer, handle) = AuditWriter::start(store.clone(), 10_000);
    let about = |event, reason, id: &str| {
        AuditEvent::new(event, Outcome::Failure, Actor::anonymous(), base)
            .with_reason(reason)
            .with_client_address("198.51.100.7".parse().unwrap())
            .with_target(Target {
                kind: "person",
                id: Some(id.into()),
                name: None,
            })
    };
    for id in ["ada", "bob", "ada"] {
        writer.submit(about("account.connect_refused", "other_browser", id));
        writer.submit(about("access.refused", "no_access", id));
    }
    writer.flush().await;

    let rows: Vec<(String, String, i32)> = sqlx::query_as(
        "select event, target_id, count from audit_events order by event, target_id",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert_eq!(
        rows,
        [
            ("access.refused".into(), "ada".into(), 3),
            ("account.connect_refused".into(), "ada".into(), 2),
            ("account.connect_refused".into(), "bob".into(), 1),
        ]
    );
    drop(writer);
    handle.await.unwrap();
}

/// The rows of `access.refused`, as (address, count), in address order.
async fn refused_by_address(store: &Store) -> Vec<(String, i32)> {
    sqlx::query_as(
        "select host(client_address), count from audit_events \
         where event = 'access.refused' order by client_address",
    )
    .fetch_all(store.pool())
    .await
    .unwrap()
}

/// One machine can hold a whole IPv6 /64, and several can share one (a LAN,
/// or `fe80::/64`): all its addresses are one client to the collapse key,
/// and the row keeps the first one in full (D359).
#[tokio::test]
async fn ipv6_addresses_collapse_by_their_64_prefix() {
    let (store, _) = common::store().await;
    let base = now();
    store.ensure_partitions(base).await.unwrap();
    let (writer, handle) = AuditWriter::start(store.clone(), 10_000);
    for host in 1..=20 {
        writer.submit(refusal(&format!("2001:db8:1:1::{host:x}"), base));
    }
    // The far end of the same /64.
    writer.submit(refusal("2001:db8:1:1:ffff:ffff:ffff:ffff", base));
    // The next /64 is another client.
    writer.submit(refusal("2001:db8:1:2::1", base));
    writer.submit(refusal("2001:db8:1:2::2", base));
    writer.flush().await;

    assert_eq!(
        refused_by_address(&store).await,
        [
            ("2001:db8:1:1::1".into(), 21),
            ("2001:db8:1:2::1".into(), 2),
        ]
    );
    drop(writer);
    handle.await.unwrap();
}

/// An IPv4-mapped IPv6 address is that IPv4 address: every one of them is in
/// `::ffff:0:0/96`, so a /64 would make all IPv4 clients one.
#[tokio::test]
async fn ipv4_addresses_stay_apart_mapped_or_not() {
    let (store, _) = common::store().await;
    let base = now();
    store.ensure_partitions(base).await.unwrap();
    let (writer, handle) = AuditWriter::start(store.clone(), 10_000);
    writer.submit(refusal("::ffff:198.51.100.7", base));
    writer.submit(refusal("198.51.100.7", base));
    writer.submit(refusal("::ffff:198.51.100.8", base));
    writer.submit(refusal("198.51.100.9", base));
    writer.flush().await;

    let rows = refused_by_address(&store).await;
    let mut counts: Vec<(&str, i32)> = rows.iter().map(|(a, n)| (a.as_str(), *n)).collect();
    counts.sort_unstable();
    assert_eq!(
        counts,
        [
            ("198.51.100.9", 1),
            ("::ffff:198.51.100.7", 2),
            ("::ffff:198.51.100.8", 1),
        ]
    );
    drop(writer);
    handle.await.unwrap();
}

/// A collapsed group is written 60 s after it began without a flush; the
/// window is short here.
#[tokio::test]
async fn a_collapsed_group_is_written_when_its_window_ends() {
    let (store, _) = common::store().await;
    let base = now();
    store.ensure_partitions(base).await.unwrap();
    let options = WriterOptions {
        collapse_window: Duration::from_millis(300),
        ..WriterOptions::default()
    };
    let (writer, handle) = AuditWriter::start_with(store.clone(), 100, options);
    for _ in 0..5 {
        writer.submit(refusal("198.51.100.7", base));
    }
    assert_eq!(count(&store, "access.refused").await, 0, "held back");
    let deadline = Instant::now() + Duration::from_secs(10);
    while count(&store, "access.refused").await == 0 {
        assert!(Instant::now() < deadline, "the group was never written");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let n: i32 =
        sqlx::query_scalar("select count from audit_events where event = 'access.refused'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(n, 5);
    drop(writer);
    handle.await.unwrap();
}

/// Passes connections to the database until told to stop, so a test can take
/// the database away and bring it back at the same address.
struct Proxy {
    address: SocketAddr,
    up: Arc<AtomicBool>,
    cut: Arc<tokio::sync::Notify>,
}

impl Proxy {
    async fn start(target: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let up = Arc::new(AtomicBool::new(true));
        let cut = Arc::new(tokio::sync::Notify::new());
        let (up2, cut2) = (up.clone(), cut.clone());
        tokio::spawn(async move {
            loop {
                let Ok((mut client, _)) = listener.accept().await else {
                    return;
                };
                if !up2.load(Ordering::SeqCst) {
                    let _ = client.shutdown().await;
                    continue;
                }
                let cut = cut2.clone();
                tokio::spawn(async move {
                    let Ok(mut server) = TcpStream::connect(target).await else {
                        return;
                    };
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut client, &mut server) => {}
                        () = cut.notified() => {}
                    }
                });
            }
        });
        Self { address, up, cut }
    }

    fn down(&self) {
        self.up.store(false, Ordering::SeqCst);
        self.cut.notify_waiters();
    }

    fn up(&self) {
        self.up.store(true, Ordering::SeqCst);
    }
}

/// A store that reaches `db` through a proxy that can be cut.
async fn through_proxy(db: &common::TestStore) -> (Proxy, Store) {
    let target: SocketAddr = db
        .database_url()
        .split('@')
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .unwrap()
        .parse()
        .unwrap();
    let proxy = Proxy::start(target).await;
    let mut url: url::Url = db.database_url().parse().unwrap();
    url.set_ip_host(proxy.address.ip()).unwrap();
    url.set_port(Some(proxy.address.port())).unwrap();
    let store = Store::connect(url.as_str(), StoreOptions::default())
        .await
        .unwrap();
    (proxy, store)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_writer_never_blocks_and_counts_losses() {
    let (db, _) = common::store().await;
    let (proxy, store) = through_proxy(&db).await;
    let base = now();
    store.ensure_partitions(base).await.unwrap();

    // The 30 s of a real writer's retries, shortened to 2 s.
    let options = WriterOptions {
        batch: 5,
        retry_for: Duration::from_secs(2),
        attempt_timeout: Duration::from_millis(500),
        ..WriterOptions::default()
    };
    let (writer, handle) = AuditWriter::start_with(store.clone(), 10, options);
    proxy.down();

    let submitted: u32 = 60;
    let started = Instant::now();
    for i in 0..submitted {
        writer.submit(
            AuditEvent::new("auth.succeeded", Outcome::Success, Actor::system(), base)
                .with_request_id(format!("req-{i}")),
        );
    }
    assert!(
        started.elapsed() < Duration::from_millis(250),
        "submit returned at once with the database gone: {:?}",
        started.elapsed()
    );
    // The queue holds 10 and the writer one batch of 5: the rest is lost, and
    // counted.
    assert!(
        writer.lost() >= u64::from(submitted - 10 - 5),
        "lost {}",
        writer.lost()
    );

    // Past the retry window the stuck batch is dropped too.
    tokio::time::sleep(Duration::from_millis(3500)).await;
    let lost_while_down = writer.lost();
    assert!(lost_while_down >= u64::from(submitted - 10 - 5) + 5);

    proxy.up();
    writer.flush().await;
    assert!(writer.lost() >= lost_while_down, "the count never falls");

    // Everything is accounted for: written or counted.
    let written = count(&db, "auth.succeeded").await;
    assert_eq!(
        u64::try_from(written).unwrap() + writer.lost(),
        u64::from(submitted)
    );
    // And the loss is on record, once the database was back.
    let reported: i64 = sqlx::query_scalar(
        "select coalesce(sum((details->>'lost')::bigint), 0)::bigint \
         from audit_events where event = 'audit.records_lost'",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(u64::try_from(reported).unwrap(), writer.lost());
    let outcome: String = sqlx::query_scalar(
        "select outcome from audit_events where event = 'audit.records_lost' limit 1",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(outcome, "failure");
    drop(writer);
    handle.await.unwrap();
}

#[tokio::test]
async fn a_record_in_a_rolled_back_transaction_is_gone() {
    let (store, _) = common::store().await;
    let at = now();
    store.ensure_partitions(at).await.unwrap();
    let event = AuditEvent::new("key.created", Outcome::Success, Actor::system(), at);

    let mut tx = store.pool().begin().await.unwrap();
    audit::record(&mut tx, &event).await.unwrap();
    tx.rollback().await.unwrap();
    assert_eq!(count(&store, "key.created").await, 0);

    let mut tx = store.pool().begin().await.unwrap();
    audit::record(&mut tx, &event).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(count(&store, "key.created").await, 1);
}

/// Every column of the audit tables has a field name in the one mapping
/// module, so an export never invents one.
#[tokio::test]
async fn every_audit_column_has_a_field_name() {
    let (store, _) = common::store().await;
    let columns: Vec<String> = sqlx::query_scalar(
        "select distinct column_name::text from information_schema.columns \
         where table_schema = 'public' and table_name in \
         ('audit_events', 'tool_calls', 'model_calls', 'spend_daily') \
         order by 1",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert!(columns.len() > 40);
    for column in &columns {
        let name = field_name(column);
        assert!(!name.is_empty() && !name.contains(' '), "{column}: {name}");
    }
    assert_eq!(field_name("client_address"), "client.address");
}

/// The stored length of every user agent in the table, in characters.
async fn user_agent_lengths(store: &Store) -> Vec<i32> {
    sqlx::query_scalar(
        "select length(user_agent) from audit_events where user_agent is not null order by 1",
    )
    .fetch_all(store.pool())
    .await
    .unwrap()
}

/// A User-Agent of any length neither aborts the transaction of an admin
/// change nor gets a refusal dropped (fix round 1, Important 1).
#[tokio::test]
async fn a_very_long_user_agent_is_cut_and_never_refused() {
    let (store, _) = common::store().await;
    let at = now();
    store.ensure_partitions(at).await.unwrap();
    let long = "é".repeat(5000);

    // Through the context, inside a change's own transaction, which commits.
    let context = AuditContext {
        user_agent: Some(long.clone()),
        ..AuditContext::system()
    };
    let mut tx = store.pool().begin().await.unwrap();
    audit::record(&mut tx, &context.event("key.created", Outcome::Success, at))
        .await
        .unwrap();
    // And an event whose public field was set around the setter.
    let mut raw = AuditEvent::new("key.revoked", Outcome::Success, Actor::system(), at);
    raw.user_agent = Some(long.clone());
    audit::record(&mut tx, &raw).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(user_agent_lengths(&store).await, [256, 256]);

    // Through the writer.
    let (writer, handle) = AuditWriter::start(store.clone(), 100);
    let mut raw = refusal("198.51.100.7", at);
    raw.user_agent = Some(long);
    writer.submit(raw);
    writer.flush().await;
    assert_eq!(writer.lost(), 0, "the record was not dropped");
    assert_eq!(count(&store, "access.refused").await, 1);
    assert_eq!(user_agent_lengths(&store).await, [256, 256, 256]);
    drop(writer);
    handle.await.unwrap();
}

/// TRUNCATE fires no row trigger, so it has its own (fix round 1, Minor 1).
#[tokio::test]
async fn truncate_is_refused_like_update_and_delete() {
    let (store, _) = common::store().await;
    let at = now();
    store.ensure_partitions(at).await.unwrap();
    let later = utc(2031, Month::March, 10, 12, 0, 0, 0);
    store.ensure_partitions(later).await.unwrap();
    let mut conn = store.pool().acquire().await.unwrap();
    let event = AuditEvent::new("auth.succeeded", Outcome::Success, Actor::system(), later);
    audit::record(&mut conn, &event).await.unwrap();
    drop(conn);
    for statement in [
        "truncate audit_events",
        "truncate audit_events_y2031m03",
        "truncate tool_calls",
        "truncate tool_calls_y2031m03",
        "truncate audit_events, tool_calls",
        "truncate model_calls",
        "truncate model_calls_y2031m03",
    ] {
        let error = sqlx::query(statement)
            .execute(store.pool())
            .await
            .expect_err(statement);
        assert!(
            error.to_string().contains("audit records are append-only"),
            "{statement}: {error}"
        );
    }
    assert_eq!(count(&store, "auth.succeeded").await, 1);
}

/// After a give-up a replica with nothing more to write still reports the
/// loss once the database is back (fix round 1, Minor 2).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_quiet_replica_reports_its_loss_when_the_database_returns() {
    let (db, _) = common::store().await;
    let (proxy, store) = through_proxy(&db).await;
    let base = now();
    store.ensure_partitions(base).await.unwrap();
    let options = WriterOptions {
        batch: 5,
        retry_for: Duration::from_millis(600),
        attempt_timeout: Duration::from_millis(300),
        report_every: Duration::from_millis(200),
        ..WriterOptions::default()
    };
    let (writer, handle) = AuditWriter::start_with(store.clone(), 10, options);
    proxy.down();
    for i in 0..3 {
        writer.submit(
            AuditEvent::new("auth.succeeded", Outcome::Success, Actor::system(), base)
                .with_request_id(format!("req-{i}")),
        );
    }
    tokio::time::sleep(Duration::from_millis(2000)).await;
    assert_eq!(writer.lost(), 3, "the batch was given up");

    // The database is back; nothing is submitted, nothing is flushed.
    proxy.up();
    let deadline = Instant::now() + Duration::from_secs(10);
    while count(&db, "audit.records_lost").await == 0 {
        assert!(Instant::now() < deadline, "the loss was never reported");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let lost: i64 = sqlx::query_scalar(
        "select coalesce(sum((details->>'lost')::bigint), 0)::bigint \
         from audit_events where event = 'audit.records_lost'",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(lost, 3);
    drop(writer);
    handle.await.unwrap();
}

/// With the database away, one give-up ends the round: the chunks after it
/// don't each wait out their own retries (fix round 1, Minor 5).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pass_with_the_database_away_does_not_wait_for_every_chunk() {
    let (db, _) = common::store().await;
    let (proxy, store) = through_proxy(&db).await;
    let base = now();
    store.ensure_partitions(base).await.unwrap();
    let options = WriterOptions {
        batch: 2,
        retry_for: Duration::from_millis(1500),
        attempt_timeout: Duration::from_millis(300),
        ..WriterOptions::default()
    };
    let (writer, handle) = AuditWriter::start_with(store.clone(), 100, options);
    proxy.down();
    // Six groups, so three chunks, held until the flush.
    for i in 0..6 {
        writer.submit(refusal(&format!("198.51.100.{i}"), base));
    }
    let started = Instant::now();
    writer.flush().await;
    let took = started.elapsed();
    assert_eq!(writer.lost(), 6);
    // One round of retries and one for the report, not four.
    assert!(
        took < Duration::from_millis(4200),
        "the flush took {took:?}"
    );
    drop(writer);
    handle.abort();
}

/// Past the cap on groups a refusal is written on its own, and none is lost.
#[tokio::test]
async fn refusals_past_the_group_cap_are_written_alone() {
    let (store, _) = common::store().await;
    let base = now();
    store.ensure_partitions(base).await.unwrap();
    let options = WriterOptions {
        max_groups: 2,
        ..WriterOptions::default()
    };
    let (writer, handle) = AuditWriter::start_with(store.clone(), 100, options);
    for i in 0..5 {
        writer.submit(refusal(&format!("198.51.100.{i}"), base));
    }
    writer.submit(refusal("198.51.100.0", base));
    writer.flush().await;
    assert_eq!(writer.lost(), 0);
    let total: i64 = sqlx::query_scalar(
        "select sum(count)::bigint from audit_events where event = 'access.refused'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(total, 6, "every refusal is counted in some row");
    assert_eq!(count(&store, "access.refused").await, 5);
    drop(writer);
    handle.await.unwrap();
}

/// A transaction can be saved and only its answer lost. Queued again under
/// the same ID, its record is still one row; one that wasn't saved is added.
#[tokio::test]
async fn a_record_queued_under_its_id_is_never_a_second_row() {
    let (store, _) = common::store().await;
    let at = now();
    store.ensure_partitions(at).await.unwrap();
    let (writer, handle) = AuditWriter::start(store.clone(), 10);
    let set = |outcome| AuditEvent::new("local_account.password_set", outcome, Actor::system(), at);
    let (saved, unsaved) = (Uuid::now_v7(), Uuid::now_v7());
    let mut conn = store.pool().acquire().await.unwrap();
    audit::record_with_id(&mut conn, saved, &set(Outcome::Success))
        .await
        .unwrap();
    writer.submit_as(saved, set(Outcome::Success));
    writer.submit_as(unsaved, set(Outcome::Success));
    writer.flush().await;
    let ids: Vec<Uuid> = sqlx::query_scalar("select id from audit_events order by id")
        .fetch_all(store.pool())
        .await
        .unwrap();
    assert_eq!(ids, [saved, unsaved]);
    assert_eq!(writer.lost(), 0);
    drop(writer);
    handle.await.unwrap();
}

/// A record written twice under one id is one row: a try that timed out after
/// the server committed it, then tried again (fix round 1, Important 2).
#[tokio::test]
async fn a_record_written_twice_under_one_id_is_one_row() {
    let (store, _) = common::store().await;
    let at = now();
    store.ensure_partitions(at).await.unwrap();
    let mut conn = store.pool().acquire().await.unwrap();

    let event = AuditEvent::new("key.created", Outcome::Success, Actor::system(), at);
    let id = Uuid::now_v7();
    audit::record_with_id(&mut conn, id, &event).await.unwrap();
    audit::record_with_id(&mut conn, id, &event).await.unwrap();
    assert_eq!(count(&store, "key.created").await, 1);

    // A collapsed row keeps its count, not twice it.
    let refused = refusal("198.51.100.7", at);
    let id = Uuid::now_v7();
    for _ in 0..2 {
        audit::record_collapsed_with_id(
            &mut conn,
            id,
            &refused,
            5,
            at,
            at + time::Duration::seconds(3),
        )
        .await
        .unwrap();
    }
    let counts: Vec<i32> =
        sqlx::query_scalar("select count from audit_events where event = 'access.refused'")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(counts, [5]);

    // The loss report, tried again, is not counted twice.
    let lost = AuditEvent::new("audit.records_lost", Outcome::Failure, Actor::system(), at)
        .with_details(json!({"lost": 7, "queue_full": 7, "write_failed": 0}));
    let id = Uuid::now_v7();
    for _ in 0..2 {
        audit::record_with_id(&mut conn, id, &lost).await.unwrap();
    }
    let sum: i64 = sqlx::query_scalar(
        "select coalesce(sum((details->>'lost')::bigint), 0)::bigint \
         from audit_events where event = 'audit.records_lost'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(sum, 7);

    // Two records with different ids are two rows, as ever.
    audit::record(&mut conn, &event).await.unwrap();
    audit::record(&mut conn, &event).await.unwrap();
    assert_eq!(count(&store, "key.created").await, 3);
}

/// A past month for a backfill, and a month that already has rows (fix round
/// 1, Minor 7).
#[tokio::test]
async fn one_month_can_be_made_for_a_backfill() {
    let (store, _) = common::store().await;
    let past = utc(2025, Month::March, 14, 10, 0, 0, 0);
    let event = AuditEvent::new(
        "catalog.entry_quarantined",
        Outcome::Success,
        Actor::system(),
        past,
    );
    let mut conn = store.pool().acquire().await.unwrap();
    assert!(
        audit::record(&mut conn, &event).await.is_err(),
        "no partition yet"
    );

    store.ensure_partition_for(past).await.unwrap();
    // Exactly the one month, for each table.
    let names: Vec<String> = sqlx::query_scalar(
        "select c.relname::text from pg_inherits i join pg_class c on c.oid = i.inhrelid \
         where c.relname like '%_y2025m%' and c.relkind = 'r' order by 1",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert_eq!(
        names,
        [
            "audit_events_y2025m03",
            "model_calls_y2025m03",
            "tool_calls_y2025m03"
        ]
    );
    let mut conn = store.pool().acquire().await.unwrap();
    audit::record(&mut conn, &event).await.unwrap();
    drop(conn);

    // Again, with a row in it: nothing changes, nothing is lost.
    store.ensure_partition_for(past).await.unwrap();
    assert_eq!(count(&store, "catalog.entry_quarantined").await, 1);
    // The partition has both triggers, as any other.
    for statement in [
        "delete from audit_events_y2025m03",
        "truncate audit_events_y2025m03",
    ] {
        let error = sqlx::query(statement)
            .execute(store.pool())
            .await
            .expect_err(statement);
        assert!(error.to_string().contains("append-only"), "{error}");
    }
}

/// A writer whose task has ended counts what it is given as lost, and says
/// what a stop would discard (fix round 1, Minor 3).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stopped_writer_counts_what_it_is_given_and_pending_is_known() {
    let (db, _) = common::store().await;
    let (proxy, store) = through_proxy(&db).await;
    let base = now();
    store.ensure_partitions(base).await.unwrap();
    let options = WriterOptions {
        retry_for: Duration::from_secs(30),
        attempt_timeout: Duration::from_millis(300),
        ..WriterOptions::default()
    };
    let (writer, handle) = AuditWriter::start_with(store.clone(), 100, options);
    proxy.down();
    // Two held groups and some rows that can't be written.
    writer.submit(refusal("198.51.100.1", base));
    writer.submit(refusal("198.51.100.2", base));
    for _ in 0..3 {
        writer.submit(AuditEvent::new(
            "auth.succeeded",
            Outcome::Success,
            Actor::system(),
            base,
        ));
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(writer.pending(), 5, "held, not written, not lost");
    assert_eq!(writer.lost(), 0);

    handle.abort();
    let _ = handle.await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    for _ in 0..4 {
        writer.submit(AuditEvent::new(
            "auth.succeeded",
            Outcome::Success,
            Actor::system(),
            base,
        ));
    }
    assert_eq!(writer.lost(), 4, "counted, though the queue isn't full");
}

/// A loss report whose try timed out after the server had committed it must
/// not be counted again when the counts have risen since (fix round 2): the
/// pending report is retried as it was, and the rest goes in a new row.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_loss_report_that_committed_late_is_not_counted_twice() {
    let (db, _) = common::store().await;
    let (proxy, store) = through_proxy(&db).await;
    let base = now();
    store.ensure_partitions(base).await.unwrap();
    // The server commits a loss report 1.5 s after it was sent, so the
    // writer's try (0.3 s) gives up on a row that is then written.
    for statement in [
        "create function slow_report() returns trigger language plpgsql as \
         $$ begin perform pg_sleep(1.5); return null; end $$",
        "create trigger slow_report after insert on audit_events for each row \
         when (new.event = 'audit.records_lost') execute function slow_report()",
    ] {
        sqlx::query(statement).execute(db.pool()).await.unwrap();
    }
    let options = WriterOptions {
        batch: 5,
        retry_for: Duration::from_millis(600),
        attempt_timeout: Duration::from_millis(300),
        report_every: Duration::from_millis(1500),
        ..WriterOptions::default()
    };
    let (writer, handle) = AuditWriter::start_with(store.clone(), 10, options);

    // Three records are given up while the database is away.
    proxy.down();
    for i in 0..3 {
        writer.submit(
            AuditEvent::new("auth.succeeded", Outcome::Success, Actor::system(), base)
                .with_request_id(format!("req-{i}")),
        );
    }
    // In one batch or two: the writer may take the first one alone.
    let deadline = Instant::now() + Duration::from_secs(20);
    while writer.lost() < 3 {
        assert!(Instant::now() < deadline, "the records were never given up");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(writer.lost(), 3);
    proxy.up();

    // The first report reaches the server, whose trigger holds it, so its try
    // times out. While it is pending, one more record is lost: its month has
    // no partition.
    let deadline = Instant::now() + Duration::from_secs(20);
    while !sqlx::query_scalar::<_, bool>(
        "select exists (select 1 from pg_stat_activity \
         where datname = current_database() and wait_event = 'PgSleep')",
    )
    .fetch_one(db.pool())
    .await
    .unwrap()
    {
        assert!(Instant::now() < deadline, "the loss was never reported");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    writer.submit(AuditEvent::new(
        "auth.succeeded",
        Outcome::Success,
        Actor::system(),
        utc(2020, Month::January, 5, 0, 0, 0, 0),
    ));

    let reported = || async {
        sqlx::query_scalar::<_, i64>(
            "select coalesce(sum((details->>'lost')::bigint), 0)::bigint \
             from audit_events where event = 'audit.records_lost'",
        )
        .fetch_one(db.pool())
        .await
        .unwrap()
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    while reported().await < 4 {
        assert!(Instant::now() < deadline, "the loss was never reported");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Let anything in flight commit, then count.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(writer.lost(), 4);
    assert_eq!(reported().await, 4, "each loss is reported once");
    drop(writer);
    handle.abort();
}

// ---- MCP tool calls and agent calls (Task 7) ----

fn tool_call(at: OffsetDateTime) -> ToolCall {
    ToolCall {
        kind: CallKind::Mcp,
        request_id: Some("0123456789abcdef0123456789abcdef".into()),
        parent_request_id: None,
        trace_id: Some("4bf92f3577b34da6a3ce929d0e0e4736".into()),
        occurred_at: at,
        actor: Actor {
            kind: sekisho_core::audit::ActorKind::Agent,
            id: Some(Uuid::from_u128(1)),
            name: Some("report-bot".into()),
            on_behalf_of: Some((Uuid::from_u128(2), "Ada".into())),
        },
        credential: Some(Credential {
            kind: CredentialKind::Key,
            id: "k1".into(),
        }),
        environment: EnvRef {
            id: Uuid::from_u128(3),
            name: "prod".into(),
        },
        entry: Target {
            kind: "mcp_server",
            id: Some(Uuid::from_u128(4).to_string()),
            name: Some("github".into()),
        },
        method: "tools/call".into(),
        tool_name: Some("create_issue".into()),
        client_status: Some(200),
        upstream_status: Some(401),
        jsonrpc_code: Some(-32602),
        tool_error: true,
        outcome: Outcome::Failure,
        error_type: Some("-32602".into()),
        duration_ms: Some(1234),
        a2a_task_id: None,
        grant_id: Some(Uuid::from_u128(5)),
        definition_sha256: Some([7; 32]),
        tool: ToolInfo {
            name: ToolName::ClaudeCode,
            version: Some("2.1.0".into()),
            session: Some("s-1".into()),
        },
        user_agent: Some("claude-cli/2.1.0".into()),
    }
}

#[tokio::test]
async fn a_recorded_call_reads_back_whole() {
    let (store, _) = common::store().await;
    let at = now();
    store.ensure_partitions(at).await.unwrap();
    let (writer, handle) = AuditWriter::start(store.clone(), 100);
    let mcp = tool_call(at);
    let agent = ToolCall {
        kind: CallKind::Agent,
        parent_request_id: mcp.request_id.clone(),
        request_id: Some("fedcba9876543210fedcba9876543210".into()),
        occurred_at: at + Duration::from_millis(1),
        method: "message/send".into(),
        tool_name: None,
        client_status: None,
        upstream_status: None,
        jsonrpc_code: None,
        tool_error: false,
        outcome: Outcome::Unknown,
        error_type: None,
        duration_ms: None,
        a2a_task_id: Some("t-1".into()),
        ..mcp.clone()
    };
    writer.call(mcp);
    writer.call(agent);
    // Both kinds of record share the queue and a batch.
    writer.submit(refusal("198.51.100.7", at));
    writer.flush().await;
    assert_eq!(writer.lost(), 0);
    assert_eq!(writer.pending(), 0);
    assert_eq!(count(&store, "access.refused").await, 1);

    let rows = sekisho_testkit::audit::calls(store.pool()).await;
    let [mcp, agent] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    let stored: serde_json::Value = serde_json::from_str(&mcp.text).unwrap();
    for (column, value) in [
        ("kind", json!("mcp")),
        ("schema_version", json!(SCHEMA_VERSION)),
        ("request_id", json!("0123456789abcdef0123456789abcdef")),
        ("parent_request_id", json!(null)),
        ("trace_id", json!("4bf92f3577b34da6a3ce929d0e0e4736")),
        ("actor_kind", json!("agent")),
        ("actor_id", json!(Uuid::from_u128(1))),
        ("actor_name", json!("report-bot")),
        ("on_behalf_of_id", json!(Uuid::from_u128(2))),
        ("on_behalf_of_name", json!("Ada")),
        ("credential_kind", json!("key")),
        ("credential_id", json!("k1")),
        ("environment_id", json!(Uuid::from_u128(3))),
        ("environment_name", json!("prod")),
        ("target_kind", json!("mcp_server")),
        ("target_id", json!(Uuid::from_u128(4))),
        ("target_name", json!("github")),
        ("mcp_method", json!("tools/call")),
        ("a2a_method", json!(null)),
        ("mcp_tool", json!("create_issue")),
        ("client_status", json!(200)),
        ("upstream_status", json!(401)),
        ("jsonrpc_code", json!(-32602)),
        ("tool_error", json!(true)),
        ("outcome", json!("failure")),
        ("error_type", json!("-32602")),
        ("duration_ms", json!(1234)),
        ("a2a_task_id", json!(null)),
        ("grant_id", json!(Uuid::from_u128(5))),
        (
            "definition_sha256",
            json!(format!("\\x{}", "07".repeat(32))),
        ),
        ("tool_name", json!("claude-code")),
        ("tool_version", json!("2.1.0")),
        ("tool_session", json!("s-1")),
        ("user_agent", json!("claude-cli/2.1.0")),
    ] {
        assert_eq!(stored[column], value, "{column}");
    }
    assert_eq!(agent.kind, "agent");
    assert_eq!(agent.parent_request_id, mcp.request_id);
    assert_eq!(agent.a2a_method.as_deref(), Some("message/send"));
    assert_eq!(agent.mcp_method, None);
    assert_eq!(agent.a2a_task_id.as_deref(), Some("t-1"));
    assert_eq!(agent.outcome, "unknown");
    drop(writer);
    handle.await.unwrap();
}

/// What a client chose is cut or cleaned, so its call is never left out: a
/// long name, and a NUL, which PostgreSQL takes in no text.
#[tokio::test]
async fn an_odd_name_never_loses_a_call() {
    let (store, _) = common::store().await;
    let at = now();
    store.ensure_partitions(at).await.unwrap();
    let (writer, handle) = AuditWriter::start(store.clone(), 100);
    writer.call(ToolCall {
        method: "m".repeat(5000),
        tool_name: Some(format!("a\0b{}", "é".repeat(5000))),
        a2a_task_id: Some("t\0".repeat(5000)),
        user_agent: Some("é".repeat(5000)),
        ..tool_call(at)
    });
    writer.flush().await;
    assert_eq!(writer.lost(), 0);
    let rows = sekisho_testkit::audit::calls(store.pool()).await;
    let row = &rows[0];
    let length = |text: &Option<String>| text.as_ref().unwrap().chars().count();
    assert_eq!(length(&row.mcp_method), 256);
    assert_eq!(length(&row.mcp_tool), 256);
    assert!(row.mcp_tool.as_ref().unwrap().starts_with("abé"));
    assert_eq!(length(&row.a2a_task_id), 128);
    assert_eq!(length(&row.user_agent), 256);
    drop(writer);
    handle.await.unwrap();
}

/// A call no partition takes is lost alone and counted, as an event is.
#[tokio::test]
async fn a_call_that_cannot_be_written_is_lost_alone() {
    let (store, _) = common::store().await;
    let at = now();
    store.ensure_partitions(at).await.unwrap();
    let (writer, handle) = AuditWriter::start(store.clone(), 100);
    writer.call(tool_call(at));
    writer.call(tool_call(utc(1999, Month::January, 1, 0, 0, 0, 0)));
    writer.submit(refusal("198.51.100.7", at));
    writer.flush().await;
    assert_eq!(writer.lost(), 1);
    assert_eq!(sekisho_testkit::audit::calls(store.pool()).await.len(), 1);
    assert_eq!(count(&store, "access.refused").await, 1);
    assert_eq!(count(&store, "audit.records_lost").await, 1);
    drop(writer);
    handle.await.unwrap();
}

/// OpenTelemetry's MCP rule: the JSON-RPC error's code, else the server's
/// status from 400, else `tool_error`.
#[test]
fn a_calls_outcome_follows_the_servers_answer() {
    let failure = |of: &str| (Outcome::Failure, Some(of.to_owned()));
    assert_eq!(
        mcp_outcome(Some(200), None, false),
        (Outcome::Success, None)
    );
    assert_eq!(mcp_outcome(None, None, false), (Outcome::Success, None));
    assert_eq!(
        mcp_outcome(Some(399), None, false),
        (Outcome::Success, None)
    );
    assert_eq!(mcp_outcome(Some(400), None, false), failure("400"));
    assert_eq!(mcp_outcome(Some(200), None, true), failure("tool_error"));
    assert_eq!(mcp_outcome(Some(401), None, true), failure("401"));
    assert_eq!(
        mcp_outcome(Some(200), Some(-32602), false),
        failure("-32602")
    );
    assert_eq!(
        mcp_outcome(Some(401), Some(-32001), true),
        failure("-32001")
    );
}
