//! Reading the audit records back: pages, the pull and its watermark
//! (D360, D361).

mod common;

use std::collections::HashSet;
use std::time::Duration;

use common::log::Log;
use sekisho_core::audit::{
    Actor, AuditContext, AuditEvent, Credential, CredentialKind, EnvRef, Outcome,
};
use sekisho_core::coding_tool::{ToolInfo, ToolName};
use sekisho_core::money::MicroUsd;
use sekisho_core::names::{AgentName, EnvName};
use sekisho_core::window::{BudgetWindow, WindowKind};
use sekisho_store::audit::query::{
    AuditFilter, AuditPosition, AuditQuery, AuditReader, AuditRecord, AuditSource, Cell, RecordKind,
};
use sekisho_store::audit::{self, AuditWriter, WriterOptions};
use sekisho_store::model_calls::{ModelCall, PartSpend, PricedBy, Tokens};
use sekisho_store::{BudgetScope, EnvironmentSpec, NewBudget, Store, StoreOptions};
use sekisho_testkit::keys::in_a_month;
use serde_json::json;
use sqlx::Row;
use time::OffsetDateTime;
use time::macros::datetime;
use uuid::Uuid;

const NIL: Uuid = Uuid::nil();

/// A time with whole microseconds, as PostgreSQL keeps them.
fn now() -> OffsetDateTime {
    let now = OffsetDateTime::now_utc();
    now.replace_nanosecond(now.nanosecond() / 1000 * 1000)
        .unwrap()
}

fn micros(n: i64) -> time::Duration {
    time::Duration::microseconds(n)
}

fn all(source: AuditSource) -> AuditQuery {
    AuditQuery {
        source,
        filter: AuditFilter::default(),
        reader: AuditReader::Everything,
    }
}

fn events() -> AuditQuery {
    all(AuditSource::Events)
}

fn ids(records: &[AuditRecord]) -> Vec<Uuid> {
    records.iter().map(|r| r.id).collect()
}

fn text(record: &AuditRecord, column: &str) -> Option<String> {
    match record.cell(column) {
        Cell::Text(text) => Some(text.clone()),
        Cell::Null => None,
        other => panic!("{column} is {other:?}"),
    }
}

/// One event, with the times a test chose: the only way to a `recorded_at` in
/// the past, since a row can't be changed.
async fn event_at(store: &Store, id: Uuid, occurred: OffsetDateTime, recorded: OffsetDateTime) {
    store.ensure_partition_for(occurred).await.unwrap();
    sqlx::query(
        "insert into audit_events (id, occurred_at, recorded_at, schema_version, event, outcome, \
         actor_kind, first_seen, last_seen) \
         values ($1, $2, $3, 1, 'audit.started', 'success', 'system', $2, $2)",
    )
    .bind(id)
    .bind(occurred)
    .bind(recorded)
    .execute(store.pool())
    .await
    .unwrap();
}

/// One tool or agent call, likewise.
async fn tool_call_at(store: &Store, id: Uuid, kind: &str, at: OffsetDateTime) {
    store.ensure_partition_for(at).await.unwrap();
    sqlx::query(
        "insert into tool_calls (id, occurred_at, recorded_at, schema_version, kind, actor_kind, \
         environment_id, environment_name, outcome) \
         values ($1, $2, $2, 1, $3, 'person', $4, 'team', 'success')",
    )
    .bind(id)
    .bind(at)
    .bind(kind)
    .bind(Uuid::from_u128(2))
    .execute(store.pool())
    .await
    .unwrap();
}

/// One model call, likewise.
async fn model_call_at(store: &Store, id: Uuid, at: OffsetDateTime) {
    store.ensure_partition_for(at).await.unwrap();
    sqlx::query(
        "insert into model_calls (id, occurred_at, recorded_at, schema_version, request_id, \
         actor_kind, environment_id, environment_name, labels, provider, model, input_tokens, \
         output_tokens, priced_by, estimated, tool_name) \
         values ($1, $2, $2, 1, $3, 'person', $4, 'team', '{}', 'anthropic', 'claude', 1, 1, \
         'unpriced', false, 'other')",
    )
    .bind(id)
    .bind(at)
    .bind(id.to_string())
    .bind(Uuid::from_u128(2))
    .execute(store.pool())
    .await
    .unwrap();
}

/// A pull from `after` to its end, in pages of `size`: the records, and where
/// it stopped.
async fn pull_all(
    store: &Store,
    query: &AuditQuery,
    mut after: AuditPosition,
    size: usize,
) -> (Vec<AuditRecord>, AuditPosition) {
    let mut all = Vec::new();
    loop {
        let page = store.pull_audit(query, after, size).await.unwrap();
        let Some(last) = page.last() else {
            return (all, after);
        };
        assert!(page.len() <= size);
        after = AuditPosition {
            at: last.recorded_at,
            id: last.id,
        };
        all.extend(page);
    }
}

fn from(at: OffsetDateTime) -> AuditPosition {
    AuditPosition { at, id: NIL }
}

/// A read of everyone's records is the one success whose repeats are one row, by its
/// filter (D359, D361).
#[tokio::test]
async fn only_a_view_collapses_on_success() {
    let success = |name| AuditEvent::new(name, Outcome::Success, Actor::system(), now());
    for name in sekisho_core::audit::EVENTS {
        assert_eq!(success(name).collapses(), *name == "audit.viewed", "{name}");
    }

    let (store, _) = common::store().await;
    let options = WriterOptions {
        collapse_window: Duration::from_millis(400),
        ..WriterOptions::default()
    };
    let (writer, handle) = AuditWriter::start_with(store.clone(), 100, options);
    let viewed = |filter: &str| {
        AuditEvent::new(
            "audit.viewed",
            Outcome::Success,
            Actor::person(Uuid::from_u128(1), "admin@example.com"),
            now(),
        )
        .with_details(json!({ "route": "/api/v1/audit/events", "filter": { "actor": filter } }))
    };
    let counts = async || -> Vec<(String, i32)> {
        sqlx::query_as(
            "select details->'filter'->>'actor', count from audit_events \
             where event = 'audit.viewed' order by 1, 2 desc",
        )
        .fetch_all(store.pool())
        .await
        .unwrap()
    };
    let written = async |rows: usize| {
        let started = std::time::Instant::now();
        while counts().await.len() < rows {
            assert!(started.elapsed() < Duration::from_secs(10), "not written");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    writer.submit(viewed("a"));
    writer.submit(viewed("a"));
    writer.submit(viewed("b"));
    written(2).await;
    assert_eq!(counts().await, [("a".into(), 2), ("b".into(), 1)]);
    // The window is over, so the third read of the same is a row of its own.
    writer.submit(viewed("a"));
    written(3).await;
    assert_eq!(
        counts().await,
        [("a".into(), 2), ("a".into(), 1), ("b".into(), 1)]
    );
    drop(writer);
    handle.await.unwrap();
}

/// 60 rows in ten groups of six: equal times, times 1 µs apart, both sides of
/// a month's end, and IDs that don't follow the times.
async fn sixty(store: &Store) -> Vec<(OffsetDateTime, Uuid)> {
    let month_end = datetime!(2026-11-01 00:00 UTC);
    let mut rows = Vec::new();
    for group in 0..10_i64 {
        let at = month_end + micros(group - 5);
        for n in 0..6_u128 {
            // Later groups have the smaller IDs, and none inserts in order.
            let id = Uuid::from_u128(((20 - u128::try_from(group).unwrap()) << 64) + (n * 5) % 6);
            rows.push((at, id));
        }
    }
    for (at, id) in &rows {
        event_at(store, *id, *at, *at).await;
    }
    rows.sort();
    rows
}

#[tokio::test]
async fn paging_never_skips_or_repeats() {
    let (store, _) = common::store().await;
    let store = store.clone().with_audit_delay(Duration::ZERO);
    let rows = sixty(&store).await;
    let oldest_first: Vec<Uuid> = rows.iter().map(|(_, id)| *id).collect();
    let newest_first: Vec<Uuid> = oldest_first.iter().rev().copied().collect();
    let (start, end) = (rows[0].0, rows[59].0 + micros(1));

    // A browse, newest first; `from` is included and `to` isn't.
    let browse = async |late: bool| {
        let mut seen = Vec::new();
        let mut after = None;
        let mut pages = 0;
        loop {
            let page = store
                .browse_audit(&events(), start, end, after, 7)
                .await
                .unwrap();
            let Some(last) = page.last() else { break };
            after = Some(AuditPosition {
                at: last.occurred_at,
                id: last.id,
            });
            seen.extend(ids(&page));
            pages += 1;
            if late && pages == 3 {
                // Before what was read, inside it, and after it.
                for (n, at) in [(1, start), (2, rows[30].0), (3, rows[59].0)] {
                    let recorded = store.database_time().await.unwrap();
                    event_at(&store, Uuid::from_u128(n), at, recorded).await;
                }
            }
        }
        seen
    };
    assert_eq!(browse(false).await, newest_first);
    let some = store
        .browse_audit(&events(), rows[6].0, rows[12].0, None, 100)
        .await
        .unwrap();
    assert_eq!(some.len(), 6, "from is included, to is not");

    // The same rows as a pull, oldest first.
    let (pulled, end_of_first) = pull_all(&store, &events(), from(start), 7).await;
    assert_eq!(ids(&pulled), oldest_first);

    // Rows that arrive between the pages repeat none, and skip none that was
    // there.
    let seen = browse(true).await;
    assert_eq!(seen.iter().collect::<HashSet<_>>().len(), seen.len());
    let old: Vec<Uuid> = seen
        .iter()
        .filter(|id| oldest_first.contains(id))
        .copied()
        .collect();
    assert_eq!(old, newest_first);
    // The pull has them later, wherever they are by their own time.
    let (later, _) = pull_all(&store, &events(), end_of_first, 7).await;
    let later: Vec<Uuid> = ids(&later);
    assert_eq!(later, [1, 2, 3].map(Uuid::from_u128));
}

#[tokio::test]
async fn calls_merge_both_tables() {
    let (store, _) = common::store().await;
    let store = store.clone().with_audit_delay(Duration::ZERO);
    let start = datetime!(2026-11-20 12:00 UTC);
    let id = |n: u128| Uuid::from_u128(n);
    // By time: a model call, then three at one time whose IDs alternate
    // between the tables, then an agent call and a model call.
    model_call_at(&store, id(90), start).await;
    tool_call_at(&store, id(10), "mcp", start + micros(1)).await;
    model_call_at(&store, id(11), start + micros(1)).await;
    tool_call_at(&store, id(12), "agent", start + micros(1)).await;
    tool_call_at(&store, id(8), "agent", start + micros(2)).await;
    model_call_at(&store, id(7), start + micros(3)).await;
    let order = [90, 10, 11, 12, 8, 7].map(id);
    let end = start + micros(10);

    let calls = |kind| all(AuditSource::Calls(kind));
    for size in 1..=7 {
        let (pulled, _) = pull_all(&store, &calls(None), from(start), size).await;
        assert_eq!(ids(&pulled), order, "a pull in pages of {size}");
        let mut seen = Vec::new();
        let mut after = None;
        loop {
            let page = store
                .browse_audit(&calls(None), start, end, after, size)
                .await
                .unwrap();
            let Some(last) = page.last() else { break };
            assert!(page.len() <= size);
            after = Some(AuditPosition {
                at: last.occurred_at,
                id: last.id,
            });
            seen.extend(ids(&page));
        }
        seen.reverse();
        assert_eq!(seen, order, "a browse in pages of {size}");
    }
    for (kind, of_it) in [
        (RecordKind::Model, vec![90, 11, 7]),
        (RecordKind::Mcp, vec![10]),
        (RecordKind::Agent, vec![12, 8]),
    ] {
        let (pulled, _) = pull_all(&store, &calls(Some(kind)), from(start), 2).await;
        let expected: Vec<Uuid> = of_it.into_iter().map(id).collect();
        assert_eq!(ids(&pulled), expected, "{kind:?}");
        assert!(pulled.iter().all(|r| r.kind == Some(kind)), "{kind:?}");
    }
}

/// A call can be reported a day after it began, and a copied record months
/// after: the pull goes by when a row was written.
#[tokio::test]
async fn a_late_row_is_pulled() {
    let (store, _) = common::store().await;
    let store = store.clone().with_audit_delay(Duration::ZERO);
    let started = store.database_time().await.unwrap();
    let a_day = Uuid::from_u128(1);
    let two_months = Uuid::from_u128(2);
    for (id, ago) in [
        (a_day, time::Duration::hours(25)),
        (two_months, time::Duration::days(61)),
    ] {
        let recorded = store.database_time().await.unwrap();
        event_at(&store, id, started - ago, recorded).await;
    }
    let (pulled, _) = pull_all(&store, &events(), from(started), 10).await;
    assert_eq!(ids(&pulled), [a_day, two_months]);
}

fn call(request: &str) -> ModelCall {
    ModelCall {
        request_id: request.into(),
        occurred_at: now(),
        actor: Actor::person(Uuid::from_u128(1), "ada@example.com"),
        key_id: Some("aaaaaaaaaaaa".into()),
        environment: EnvRef {
            id: Uuid::from_u128(2),
            name: "team".into(),
        },
        labels: json!({}),
        provider: "anthropic".into(),
        model: "claude".into(),
        tokens: Tokens {
            input: 10,
            output: 5,
            cache_read: None,
            cache_write: None,
        },
        spend: PartSpend {
            input: None,
            output: None,
            cache_read: None,
            cache_write: None,
        },
        total: MicroUsd(100),
        priced_by: PricedBy::Admin,
        estimated: false,
        status: Some(200),
        tool: ToolInfo {
            name: ToolName::ClaudeCode,
            version: None,
            session: None,
        },
        user_agent: None,
        trace_id: None,
    }
}

/// `recorded_at` is the time of the INSERT: a row whose transaction commits
/// late appears after rows with a later time, and must not be passed.
#[tokio::test]
async fn a_row_that_commits_late_is_not_skipped() {
    let (store, _) = common::store().await;
    let store = store.clone().with_audit_delay(Duration::ZERO);
    let started = store.database_time().await.unwrap();

    let mut open = store.pool().begin().await.unwrap();
    let event = |name| AuditEvent::new(name, Outcome::Success, Actor::system(), now());
    let first = audit::record(&mut open, &event("audit.started"))
        .await
        .unwrap();
    let mut conn = store.pool().acquire().await.unwrap();
    let second = audit::record(&mut conn, &event("audit.started"))
        .await
        .unwrap();
    let nothing = store.pull_audit(&events(), from(started), 10).await;
    assert_eq!(
        ids(&nothing.unwrap()),
        [NIL; 0],
        "neither before the commit"
    );
    open.commit().await.unwrap();
    let (pulled, _) = pull_all(&store, &events(), from(started), 1).await;
    assert_eq!(ids(&pulled), [first, second], "both after it, once");

    // A charge waits for its budget's row between its INSERT and its commit.
    let team = EnvName::parse("team").unwrap();
    store
        .upsert_environment(
            EnvironmentSpec::new(team.clone()),
            common::admin(&store).await,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let budget = NewBudget {
        name: "month".into(),
        scope: BudgetScope::Environment(team),
        limit: MicroUsd(1_000_000),
        window: BudgetWindow {
            kind: WindowKind::Month,
            calendar: true,
        },
    };
    let budget = store
        .create_budget(budget, &AuditContext::system())
        .await
        .unwrap();
    let started = store.database_time().await.unwrap();
    let mut lock = store.pool().begin().await.unwrap();
    sqlx::query("select 1 from budgets where id = $1 for update")
        .bind(budget.id)
        .execute(&mut *lock)
        .await
        .unwrap();
    let waiting = tokio::spawn({
        let store = store.clone();
        async move {
            store
                .record_model_call(&call("late"), &[budget.id], now())
                .await
        }
    });
    let waits = async || -> bool {
        sqlx::query_scalar(
            "select exists (select 1 from pg_locks l where not l.granted \
             and l.pid in (select pid from pg_stat_activity \
                 where datname = current_database()) \
             and exists (select 1 from pg_locks w where w.pid = l.pid \
                 and w.relation = 'model_calls'::regclass and w.mode = 'RowExclusiveLock'))",
        )
        .fetch_one(store.pool())
        .await
        .unwrap()
    };
    let asked = std::time::Instant::now();
    while !waits().await {
        assert!(asked.elapsed() < Duration::from_secs(10), "it never waited");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Another person's, whose total for the day no other call holds.
    let on_time = ModelCall {
        actor: Actor::person(Uuid::from_u128(3), "bob@example.com"),
        ..call("on time")
    };
    store.record_model_call(&on_time, &[], now()).await.unwrap();
    let calls = all(AuditSource::Calls(None));
    let page = store.pull_audit(&calls, from(started), 10).await.unwrap();
    assert!(page.is_empty(), "{page:?}");
    lock.rollback().await.unwrap();
    waiting.await.unwrap().unwrap();
    let (pulled, _) = pull_all(&store, &calls, from(started), 1).await;
    let requests: Vec<_> = pulled.iter().map(|r| text(r, "request_id")).collect();
    assert_eq!(requests, [Some("late".into()), Some("on time".into())]);
}

#[tokio::test]
async fn only_writers_of_the_audit_hold_a_pull_back() {
    let (store, _) = common::store_on_own_server().await;
    let zero = store.clone().with_audit_delay(Duration::ZERO);
    let started = store.database_time().await.unwrap();
    let mut conn = zero.pool().acquire().await.unwrap();
    let event = AuditEvent::new("audit.started", Outcome::Success, Actor::system(), now());

    // Reads the audit and writes something else: no writer of it.
    let mut other = zero.pool().begin().await.unwrap();
    sqlx::query("select count(*) from audit_events")
        .execute(&mut *other)
        .await
        .unwrap();
    sqlx::query("insert into model_call_ids (request_id, occurred_at) values ('x', now())")
        .execute(&mut *other)
        .await
        .unwrap();
    let id = audit::record(&mut conn, &event).await.unwrap();
    let page = zero.pull_audit(&events(), from(started), 10).await.unwrap();
    assert_eq!(ids(&page), [id]);
    other.rollback().await.unwrap();

    // Another role's writer, seen by a role that can't read when its
    // transaction began: nothing is served, rather than something skipped.
    for statement in [
        "create role reader login password 'reader'",
        "grant select on all tables in schema public to reader",
    ] {
        sqlx::query(statement).execute(&mut *conn).await.unwrap();
    }
    let mut url = url_of(store.database_url());
    url.set_username("reader").unwrap();
    url.set_password(Some("reader")).unwrap();
    let options = StoreOptions { max_connections: 2 };
    let reader = Store::connect(url.as_str(), options)
        .await
        .unwrap()
        .with_audit_delay(Duration::ZERO);
    let page = reader.pull_audit(&events(), from(started), 10).await;
    assert_eq!(ids(&page.unwrap()), [id], "the reader can read");

    let mut writer = zero.pool().begin().await.unwrap();
    let late = audit::record(&mut writer, &event).await.unwrap();
    let (log, _capture) = Log::capture();
    for _ in 0..3 {
        let page = reader.pull_audit(&events(), from(started), 10).await;
        assert_eq!(ids(&page.unwrap()), [NIL; 0]);
    }
    assert_eq!(
        log.of("audit.pull_held_back").len(),
        1,
        "warned once a minute at most"
    );
    writer.commit().await.unwrap();
    let page = reader.pull_audit(&events(), from(started), 10).await;
    assert_eq!(ids(&page.unwrap()), [id, late]);
}

fn url_of(url: &str) -> url::Url {
    url.parse().unwrap()
}

/// PostgreSQL goes on with a query whose caller has gone, on a connection of
/// the pool: that caller's place among the audit's reads isn't free either.
#[tokio::test]
async fn a_reader_who_leaves_keeps_its_place() {
    let (store, _) = common::store().await;
    // One read of the audit at a time.
    let options = StoreOptions { max_connections: 4 };
    let small = Store::connect(store.database_url(), options).await.unwrap();
    let now = store.database_time().await.unwrap();
    let day = now - time::Duration::days(1);
    let mut lock = store.pool().begin().await.unwrap();
    sqlx::query("lock table audit_events in access exclusive mode")
        .execute(&mut *lock)
        .await
        .unwrap();
    for _ in 0..6 {
        let query = events();
        let read = small.browse_audit(&query, day, now, None, 1);
        let left = tokio::time::timeout(Duration::from_millis(100), read).await;
        assert!(left.is_err(), "the table is locked");
    }
    tokio::time::timeout(Duration::from_secs(5), small.database_time())
        .await
        .expect("the readers who left hold the whole pool")
        .unwrap();
    lock.rollback().await.unwrap();
    let query = events();
    let read = small.browse_audit(&query, day, now, None, 1);
    tokio::time::timeout(Duration::from_secs(5), read)
        .await
        .expect("the place is free again")
        .unwrap();
}

/// A column added to a table is added to what is read of it.
#[tokio::test]
async fn every_column_is_read() {
    let (store, _) = common::store().await;
    for (tables, source) in [
        (vec!["audit_events"], AuditSource::Events),
        (vec!["tool_calls", "model_calls"], AuditSource::Calls(None)),
    ] {
        let recorded: Vec<String> = sqlx::query_scalar(
            "select distinct column_name::text from information_schema.columns \
             where table_schema = 'public' and table_name = any($1) \
               and column_name <> 'schema_version'",
        )
        .bind(&tables)
        .fetch_all(store.pool())
        .await
        .unwrap();
        let recorded: HashSet<&str> = recorded.iter().map(String::as_str).collect();
        let read: HashSet<&str> = source.columns().into_iter().collect();
        assert_eq!(recorded, read, "{tables:?}");
    }
}

#[tokio::test]
async fn the_delay_holds_new_rows_back() {
    let (store, _) = common::store().await;
    let started = store.database_time().await.unwrap();
    let mut conn = store.pool().acquire().await.unwrap();
    let event = AuditEvent::new("audit.started", Outcome::Success, Actor::system(), now());
    let id = audit::record(&mut conn, &event).await.unwrap();
    // Older than the delay, so a pull has something to pass.
    let old = Uuid::from_u128(1);
    let before = started - time::Duration::minutes(1);
    event_at(&store, old, before, before).await;

    let (pulled, end) = pull_all(&store, &events(), from(before), 10).await;
    assert_eq!(ids(&pulled), [old], "5 s is the store's own delay");
    assert!(end.at < started, "the end didn't pass the row held back");
    let zero = store.clone().with_audit_delay(Duration::ZERO);
    assert_eq!(ids(&pull_all(&zero, &events(), end, 10).await.0), [id]);

    // What an export asks: how far the audit is settled, and served.
    let mark = store.audit_watermark().await.unwrap();
    let now = store.database_time().await.unwrap();
    assert!(mark.settled <= now - time::Duration::seconds(4));
    assert_eq!(mark.served, Some(mark.settled));
}

#[tokio::test]
async fn a_deleted_month_is_left_out() {
    let (store, _) = common::store().await;
    let store = store.clone().with_audit_delay(Duration::ZERO);
    let months = [
        datetime!(2026-08-10 0:00 UTC),
        datetime!(2026-09-10 0:00 UTC),
        datetime!(2026-10-10 0:00 UTC),
    ];
    for (n, at) in (1..).zip(months) {
        event_at(&store, Uuid::from_u128(n), at, at).await;
    }
    let all = [1, 2, 3].map(Uuid::from_u128);
    let read = async || {
        let end = months[2] + time::Duration::days(1);
        let mut browsed = ids(&store
            .browse_audit(&events(), months[0], end, None, 10)
            .await
            .unwrap());
        browsed.reverse();
        let pulled = ids(&pull_all(&store, &events(), from(months[0]), 1).await.0);
        let exported = store
            .export_audit(&events(), from(months[0]), end, 10)
            .await
            .unwrap();
        assert_eq!((&pulled, &ids(&exported)), (&browsed, &browsed));
        browsed
    };
    assert_eq!(read().await, all);
    sqlx::query("drop table audit_events_y2026m09")
        .execute(store.pool())
        .await
        .unwrap();
    assert_eq!(read().await, [all[0], all[2]]);
}

#[tokio::test]
async fn a_new_month_has_both_indexes() {
    let (store, _) = common::store().await;
    store
        .ensure_partition_for(datetime!(2031-03-05 0:00 UTC))
        .await
        .unwrap();
    let definitions: Vec<String> = sqlx::query_scalar(
        "select indexdef from pg_indexes where tablename = 'audit_events_y2031m03'",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    for part in [
        "(target_id, occurred_at, id) WHERE (target_id IS NOT NULL)",
        "((details ->> 'key_id'::text)), occurred_at, id) WHERE",
    ] {
        assert!(
            definitions.iter().any(|d| d.contains(part)),
            "{part}: {definitions:#?}"
        );
    }
    // Both are of use to the two filters they are for.
    let mut conn = store.pool().acquire().await.unwrap();
    sqlx::query("set enable_seqscan = off")
        .execute(&mut *conn)
        .await
        .unwrap();
    for (index, filter) in [
        ("target_id", "target_kind = 'person' and target_id = 'x'"),
        ("expr", "details->>'key_id' = 'x'"),
    ] {
        let plan: Vec<String> = sqlx::query(sqlx::AssertSqlSafe(format!(
            "explain select id from audit_events where {filter}"
        )))
        .fetch_all(&mut *conn)
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
        let used = plan
            .iter()
            .any(|line| line.contains("Index Cond") && !line.contains("occurred_at"));
        assert!(used, "{index}: {plan:#?}");
    }
}

#[tokio::test]
async fn the_key_filter_finds_a_keys_whole_history() {
    let (store, _) = common::store().await;
    let store = store.clone().with_audit_delay(Duration::ZERO);
    let started = store.database_time().await.unwrap();
    let ctx = AuditContext::system();
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let bot = store
        .create_agent(&AgentName::parse("report-bot").unwrap(), "", ada, &ctx)
        .await
        .unwrap();
    let bots = sekisho_core::names::GroupName::parse("bots").unwrap();
    store.create_group(&bots, &ctx).await.unwrap();
    store.add_member(&bots, &bot.id, &ctx).await.unwrap();
    let team = EnvName::parse("team").unwrap();
    let spec = EnvironmentSpec {
        access_groups: vec!["github/eng".into(), "bots".into()],
        ..EnvironmentSpec::new(team.clone())
    };
    store.upsert_environment(spec, ada, &ctx).await.unwrap();

    let (mine, _) = store
        .create_key(&team, ada, "mine", in_a_month(), &ctx)
        .await
        .unwrap();
    let (another, _) = store
        .create_key(&team, ada, "another", in_a_month(), &ctx)
        .await
        .unwrap();
    let expires = now() + time::Duration::days(30);
    let (first, _) = store
        .create_agent_key(&bot.name, &team, ada, "ci", expires, &ctx)
        .await
        .unwrap();
    let (rotated, _) = store
        .rotate_agent_key(&first.id, ada, "ci-2", expires, now(), &ctx)
        .await
        .unwrap();
    for id in [&mine.id, &rotated.id] {
        store.set_suspended(id, true, &ctx).await.unwrap();
        store.set_suspended(id, false, &ctx).await.unwrap();
        store.revoke_key(id, &ctx).await.unwrap();
        // A call it was refused is about the call, not the key.
        let refused = AuditEvent::new("auth.refused", Outcome::Failure, Actor::anonymous(), now())
            .with_reason("revoked")
            .with_credential(Credential {
                kind: CredentialKind::Key,
                id: id.to_string(),
            });
        let mut conn = store.pool().acquire().await.unwrap();
        audit::record(&mut conn, &refused).await.unwrap();
    }

    let history = async |id: &str| -> Vec<String> {
        let query = AuditQuery {
            filter: AuditFilter {
                key: Some(id.to_owned()),
                ..AuditFilter::default()
            },
            ..events()
        };
        let (records, _) = pull_all(&store, &query, from(started), 2).await;
        records.iter().map(|r| text(r, "event").unwrap()).collect()
    };
    assert_eq!(
        history(mine.id.as_str()).await,
        ["key.created", "key.suspended", "key.resumed", "key.revoked"]
    );
    assert_eq!(history(another.id.as_str()).await, ["key.created"]);
    assert_eq!(history(first.id.as_str()).await, ["agent_key.created"]);
    assert_eq!(
        history(rotated.id.as_str()).await,
        [
            "agent_key.rotated",
            "agent_key.suspended",
            "agent_key.resumed",
            "agent_key.revoked"
        ]
    );
    // The refusals are there, under the credential.
    let query = AuditQuery {
        filter: AuditFilter {
            credential: Some(mine.id.to_string()),
            ..AuditFilter::default()
        },
        ..events()
    };
    let (refused, _) = pull_all(&store, &query, from(started), 2).await;
    assert_eq!(refused.len(), 1);
    assert_eq!(text(&refused[0], "event").as_deref(), Some("auth.refused"));
}
