//! How long records are kept: each class for its own days, a whole month at a
//! time, and nothing deleted under a legal hold (D351, D360).
//!
//! `now` is always in 2025, so the partitions that migrating makes, today's
//! and the next months', are newer than every month here.

mod common;

use std::time::{Duration, Instant};

use sekisho_core::audit::{Actor, AuditContext, AuditEvent, EnvRef, Outcome};
use sekisho_core::coding_tool::{ToolInfo, ToolName};
use sekisho_core::money::MicroUsd;
use sekisho_core::names::EnvName;
use sekisho_core::window::{BudgetWindow, WindowKind};
use sekisho_store::model_calls::{ModelCall, PartSpend, PricedBy, Tokens};
use sekisho_store::webhooks::{Alert, EventType, NewWebhook, WebhookFormat, enqueue};
use sekisho_store::{BudgetScope, EnvironmentSpec, NewBudget, Retention, RetentionReport, Store};
use sekisho_testkit::audit::of;
use serde_json::{Value, json};
use time::macros::datetime;
use time::{Date, OffsetDateTime};
use url::Url;
use uuid::Uuid;

const TABLES: [&str; 3] = ["audit_events", "tool_calls", "model_calls"];

const APRIL: OffsetDateTime = datetime!(2025-04-01 00:00 UTC);

const DEFAULTS: Retention = Retention {
    security_days: 365,
    usage_days: 90,
    spend_days: 400,
};

fn system() -> AuditContext {
    AuditContext::system()
}

/// The last moment of a month, as PostgreSQL keeps it.
fn end_of(month: &str) -> OffsetDateTime {
    let (year, number) = month.split_once('-').unwrap();
    let number: u8 = number.parse().unwrap();
    let month = time::Month::try_from(number).unwrap();
    let year = year.parse().unwrap();
    Date::from_calendar_date(year, month, month.length(year))
        .unwrap()
        .with_hms_micro(23, 59, 59, 999_999)
        .unwrap()
        .assume_utc()
}

async fn run(store: &Store, sql: &str) {
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql.to_owned()))
        .execute(store.pool())
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

async fn one(store: &Store, sql: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_one(store.pool())
        .await
        .unwrap()
}

async fn add_tool_call(store: &Store, at: OffsetDateTime) {
    sqlx::query(
        "insert into tool_calls (occurred_at, schema_version, kind, actor_kind, \
         environment_id, environment_name, outcome) \
         values ($1, 1, 'mcp', 'system', gen_random_uuid(), 'team', 'success')",
    )
    .bind(at)
    .execute(store.pool())
    .await
    .unwrap();
}

/// A row in each of the three tables at the last moment of each month.
async fn fill(store: &Store, months: &[&str]) {
    for month in months {
        let at = end_of(month);
        store.ensure_partition_for(at).await.unwrap();
        let event = AuditEvent::new("session.opened", Outcome::Success, Actor::system(), at);
        let mut conn = store.pool().acquire().await.unwrap();
        sekisho_store::audit::record(&mut conn, &event)
            .await
            .unwrap();
        drop(conn);
        add_tool_call(store, at).await;
        sqlx::query(
            "insert into model_calls (occurred_at, schema_version, request_id, actor_kind, \
             environment_id, environment_name, labels, provider, model, input_tokens, \
             output_tokens, priced_by, estimated, tool_name) \
             values ($1, 1, $2, 'system', gen_random_uuid(), 'team', '{}', 'p', 'm', 1, 1, \
             'unpriced', false, 'claude-code')",
        )
        .bind(at)
        .bind(*month)
        .execute(store.pool())
        .await
        .unwrap();
    }
}

/// The day's total of one payer.
async fn add_total(store: &Store, day: &str) {
    run(
        store,
        &format!(
            "insert into spend_daily (day, payer_id, environment_id, key_id, model, tool_name, \
             labels_sha256, labels, environment_name, calls, input_tokens, output_tokens) \
             values ('{day}', gen_random_uuid(), gen_random_uuid(), '', 'm', 'claude-code', \
             sha256(''), '{{}}', 'team', 1, 1, 1)"
        ),
    )
    .await;
}

async fn add_id(store: &Store, id: &str, at: OffsetDateTime) {
    sqlx::query("insert into model_call_ids (request_id, occurred_at) values ($1, $2)")
        .bind(id)
        .bind(at)
        .execute(store.pool())
        .await
        .unwrap();
}

async fn texts(store: &Store, sql: &str) -> Vec<String> {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_all(store.pool())
        .await
        .unwrap()
}

/// The months of `table` still attached, today's left out. The rows of
/// [`fill`] are those of exactly these.
async fn left(store: &Store, table: &str) -> Vec<String> {
    let attached = texts(
        store,
        &format!(
            "select replace(replace(inhrelid::regclass::text, '{table}_y', ''), 'm', '-') \
             from pg_inherits where inhparent = '{table}'::regclass order by 1"
        ),
    )
    .await;
    let mut attached = attached;
    attached.retain(|month| month.as_str() < "2026");
    let own = match table {
        "audit_events" => "and event = 'session.opened'",
        _ => "",
    };
    let rows = texts(
        store,
        &format!(
            "select distinct to_char(occurred_at at time zone 'UTC', 'YYYY-MM') from {table} \
             where occurred_at < '2026-01-01' {own} order by 1"
        ),
    )
    .await;
    assert_eq!(rows, attached, "{table}");
    attached
}

async fn totals(store: &Store) -> Vec<String> {
    texts(store, "select day::text from spend_daily order by day").await
}

async fn ids(store: &Store) -> Vec<String> {
    texts(
        store,
        "select request_id from model_call_ids order by request_id",
    )
    .await
}

/// What the runs recorded, by table, oldest first.
async fn applied(store: &Store) -> Vec<(String, Value)> {
    let rows = of(store.pool(), "audit.retention_applied").await;
    let of_row = |row: &sekisho_testkit::audit::AuditRow| {
        assert_eq!(
            (row.actor_kind.as_str(), row.outcome.as_str()),
            ("system", "success")
        );
        assert_eq!(row.target_kind.as_deref(), Some("table"));
        (row.target_name.clone().unwrap(), row.detail())
    };
    let mut out: Vec<(String, Value)> = rows.iter().map(of_row).collect();
    out.sort_by_key(|(table, detail)| (table.clone(), detail.to_string()));
    out
}

fn months_of(table: &str, days: i64, months: &[&str]) -> Vec<(String, Value)> {
    let record = |month: &&str| (table.to_owned(), json!({ "month": month, "days": days }));
    months.iter().map(record).collect()
}

/// Waits until some session has or waits for a lock that `which` describes, in
/// this database: others on the server have tables with the same OIDs.
async fn until(store: &Store, which: &str) {
    let started = Instant::now();
    let sql = format!(
        "select count(*) from pg_locks where {which} \
         and database = (select oid from pg_database where datname = current_database())"
    );
    while one(store, &sql).await == 0 {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "no lock: {which}"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

async fn until_waiting(store: &Store, which: &str) {
    until(store, &format!("not granted and {which}")).await;
}

/// A run during which `change`, which changes a setting, is asked for while
/// the first month of `audit_events` is being deleted. The record of that
/// deletion waits, inside its transaction, until the change waits for the
/// settings' lock, so the change comes next however slow the machine is.
async fn run_with(store: &Store, change: impl Future<Output = ()>) -> RetentionReport {
    run_with_at(store, "audit_events", change).await
}

/// [`run_with`], while the first deletion from `table` is under way.
async fn run_with_at(
    store: &Store,
    table: &str,
    change: impl Future<Output = ()>,
) -> RetentionReport {
    let wait = "create function wait_for_the_change() returns trigger language plpgsql as $$ \
         begin \
             for i in 1..6000 loop \
                 if exists (select from pg_locks \
                            where locktype = 'advisory' and not granted \
                            and database = (select oid from pg_database \
                                where datname = current_database())) then \
                     return new; \
                 end if; \
                 perform pg_sleep(0.005); \
             end loop; \
             raise 'nothing waits for the lock of the settings'; \
         end $$; \
         create trigger wait_for_the_change before insert on audit_events for each row \
         when (new.event = 'audit.retention_applied' and new.target_name = '{table}') \
         execute function wait_for_the_change()";
    run(store, &wait.replace("{table}", table)).await;
    let (report, ()) = tokio::join!(store.apply_retention(APRIL), async {
        until(store, "granted and locktype = 'advisory'").await;
        change.await;
    });
    report.unwrap()
}

/// A transaction that read `table` and stays open.
async fn reader(store: &Store, table: &str) -> sqlx::Transaction<'static, sqlx::Postgres> {
    let mut tx = store.pool().begin().await.unwrap();
    let sql = format!("select count(*) from {table}");
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx
}

const MONTHS: [&str; 7] = [
    "2024-02", "2024-03", "2024-11", "2024-12", "2025-01", "2025-03", "2025-04",
];

#[tokio::test]
async fn each_class_keeps_its_own_days_to_the_second() {
    let (store, _) = common::store().await;
    fill(&store, &MONTHS).await;

    let second_before = datetime!(2025-03-31 23:59:59 UTC);
    let report = store.apply_retention(second_before).await.unwrap();
    assert_eq!(
        report,
        RetentionReport {
            dropped: [
                "audit_events_y2024m02",
                "tool_calls_y2024m02",
                "tool_calls_y2024m03",
                "tool_calls_y2024m11",
                "model_calls_y2024m02",
                "model_calls_y2024m03",
                "model_calls_y2024m11",
            ]
            .map(str::to_owned)
            .to_vec(),
            ..RetentionReport::default()
        }
    );
    assert_eq!(left(&store, "audit_events").await, MONTHS[1..]);
    assert_eq!(left(&store, "tool_calls").await, MONTHS[3..]);
    assert_eq!(left(&store, "model_calls").await, MONTHS[3..]);

    let report = store.apply_retention(APRIL).await.unwrap();
    assert_eq!(
        report.dropped,
        [
            "audit_events_y2024m03",
            "tool_calls_y2024m12",
            "model_calls_y2024m12"
        ]
    );
    assert_eq!(left(&store, "audit_events").await, MONTHS[2..]);
    assert_eq!(left(&store, "tool_calls").await, MONTHS[4..]);
    assert_eq!(left(&store, "model_calls").await, MONTHS[4..]);

    let mut expected = months_of("audit_events", 365, &["2024-02", "2024-03"]);
    for table in ["model_calls", "tool_calls"] {
        expected.extend(months_of(
            table,
            90,
            &["2024-02", "2024-03", "2024-11", "2024-12"],
        ));
    }
    assert_eq!(applied(&store).await, expected);

    // A shorter setting acts at the next run, on its own class only.
    let shorter = Retention {
        usage_days: 30,
        ..DEFAULTS
    };
    store
        .set_audit_retention(&shorter, APRIL, &system())
        .await
        .unwrap();
    let report = store.apply_retention(APRIL).await.unwrap();
    assert_eq!(
        report.dropped,
        ["tool_calls_y2025m01", "model_calls_y2025m01"]
    );
    assert_eq!(left(&store, "audit_events").await, MONTHS[2..]);
    assert_eq!(left(&store, "tool_calls").await, MONTHS[5..]);
    assert_eq!(left(&store, "model_calls").await, MONTHS[5..]);
    let recorded = applied(&store).await;
    assert!(recorded.contains(&months_of("tool_calls", 30, &["2025-01"])[0]));
}

#[tokio::test]
async fn daily_totals_go_by_their_day() {
    let (store, _) = common::store().await;
    fill(&store, &["2024-12", "2025-04"]).await;
    for day in ["2024-02-24", "2024-02-25", "2024-02-26", "2024-12-31"] {
        add_total(&store, day).await;
    }
    let report = store.apply_retention(APRIL).await.unwrap();
    assert_eq!(report.spend_rows, 2);
    // The calls of 31 December went with their month; their total stays.
    assert_eq!(left(&store, "model_calls").await, ["2025-04"]);
    assert_eq!(totals(&store).await, ["2024-02-26", "2024-12-31"]);
    let records = applied(&store).await;
    let own: Vec<_> = records.iter().filter(|r| r.0 == "spend_daily").collect();
    assert_eq!(
        own,
        [&(
            "spend_daily".to_owned(),
            json!({ "before": "2024-02-26", "days": 400, "rows": 2 })
        )]
    );
    // Nothing more is due, so nothing more is recorded.
    let again = store.apply_retention(APRIL).await.unwrap();
    assert_eq!(again, RetentionReport::default());
    assert_eq!(applied(&store).await.len(), records.len());
}

fn call(request: &str, at: OffsetDateTime) -> ModelCall {
    ModelCall {
        request_id: request.into(),
        occurred_at: at,
        actor: Actor::person(Uuid::from_u128(1), "ada@example.com"),
        key_id: None,
        environment: EnvRef {
            id: Uuid::from_u128(2),
            name: "team".into(),
        },
        labels: json!({}),
        provider: "anthropic".into(),
        model: "claude-priced".into(),
        tokens: Tokens::default(),
        spend: PartSpend::default(),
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

#[tokio::test]
async fn an_id_goes_only_after_its_call() {
    let (store, _) = common::store().await;
    let env = EnvName::parse("team").unwrap();
    let spec = EnvironmentSpec {
        access_groups: vec!["github/eng".into()],
        ..EnvironmentSpec::new(env.clone())
    };
    store
        .upsert_environment(spec, common::admin(&store).await, &system())
        .await
        .unwrap();
    let budget = NewBudget {
        name: "month".into(),
        scope: BudgetScope::Environment(env),
        limit: MicroUsd(1_000_000),
        window: BudgetWindow {
            kind: WindowKind::Month,
            calendar: true,
        },
    };
    let budget = store.create_budget(budget, &system()).await.unwrap();
    store.ensure_partition_for(APRIL).await.unwrap();

    let (goes, stays) = (
        call("goes", datetime!(2024-12-15 12:00 UTC)),
        call("stays", datetime!(2025-03-15 12:00 UTC)),
    );
    for call in [&goes, &stays] {
        let charged = store.record_model_call(call, &[budget.id], APRIL).await;
        assert!(charged.unwrap().new);
    }
    // The oldest month left is March, so what is before it goes.
    add_id(&store, "february", datetime!(2025-02-28 23:59:59.9 UTC)).await;
    add_id(&store, "march", datetime!(2025-03-01 00:00 UTC)).await;

    // While its month is in use, a call's row and its ID both stay.
    let reading = reader(&store, "model_calls").await;
    let report = store.apply_retention(APRIL).await.unwrap();
    assert_eq!((report.busy, report.ids), (vec!["model_calls"], 0));
    assert_eq!(
        ids(&store).await,
        ["february", "goes", "march", "stays"],
        "the month is still there"
    );
    assert_eq!(one(&store, "select count(*) from model_calls").await, 2);
    reading.rollback().await.unwrap();

    let report = store.apply_retention(APRIL).await.unwrap();
    assert_eq!(report.dropped, ["model_calls_y2024m12"]);
    assert_eq!(report.ids, 2);
    assert_eq!(ids(&store).await, ["march", "stays"]);

    let spent = async || {
        let status = store.status(std::slice::from_ref(&budget), APRIL).await;
        status.unwrap()[0].spent.0
    };
    assert_eq!(spent().await, 200);
    let again = store.record_model_call(&stays, &[budget.id], APRIL).await;
    assert!(!again.unwrap().new);
    assert_eq!(spent().await, 200);

    // Without a partition, no month says which IDs are old.
    run(
        &store,
        "do $$ declare p regclass; begin \
         for p in select inhrelid from pg_inherits where inhparent = 'model_calls'::regclass \
         loop execute format('drop table %s', p); end loop; end $$",
    )
    .await;
    assert_eq!(store.apply_retention(APRIL).await.unwrap().ids, 0);
    assert_eq!(ids(&store).await, ["march", "stays"]);
}

/// Something due in every table: a month in each of the three, a day's total
/// and an ID.
async fn everything_due(store: &Store) {
    fill(store, &["2024-02", "2025-04"]).await;
    add_total(store, "2024-02-25").await;
    add_id(store, "old", datetime!(2024-02-25 00:00 UTC)).await;
}

async fn assert_nothing_went(store: &Store, why: &str) {
    for table in TABLES {
        assert_eq!(
            left(store, table).await,
            ["2024-02", "2025-04"],
            "{why}: {table}"
        );
    }
    assert_eq!(totals(store).await, ["2024-02-25"], "{why}");
    assert_eq!(ids(store).await, ["old"], "{why}");
    assert_eq!(applied(store).await, [], "{why}");
}

async fn assert_everything_goes(store: &Store) {
    let report = store.apply_retention(APRIL).await.unwrap();
    assert_eq!(
        (report.held, report.dropped.len()),
        (false, 3),
        "{report:?}"
    );
    assert_eq!((report.spend_rows, report.ids), (1, 1));
    for table in TABLES {
        assert_eq!(left(store, table).await, ["2025-04"]);
    }
    assert_eq!(totals(store).await, Vec::<String>::new());
    assert_eq!(ids(store).await, Vec::<String>::new());
    assert_eq!(applied(store).await.len(), 4);
}

#[tokio::test]
async fn a_legal_hold_stops_every_deletion() {
    let (store, _) = common::store().await;
    everything_due(&store).await;
    store
        .set_legal_hold(Some("case 12"), APRIL, &system())
        .await
        .unwrap();
    let report = store.apply_retention(APRIL).await.unwrap();
    assert_eq!(
        report,
        RetentionReport {
            held: true,
            ..RetentionReport::default()
        }
    );
    assert_nothing_went(&store, "held").await;

    store.set_legal_hold(None, APRIL, &system()).await.unwrap();
    assert_everything_goes(&store).await;
}

/// A run that has begun stops at the next thing it would delete, whether that
/// is a month (usage records are due) or the daily totals (they aren't).
#[tokio::test]
async fn a_hold_turned_on_during_a_run_stops_the_rest() {
    for usage_days in [90, 730] {
        let (store, _) = common::store().await;
        everything_due(&store).await;
        let days = Retention {
            usage_days,
            ..DEFAULTS
        };
        store
            .set_audit_retention(&days, APRIL, &system())
            .await
            .unwrap();

        let report = run_with(&store, async {
            let hold = store
                .set_legal_hold(Some("case 12"), APRIL, &system())
                .await;
            assert!(hold.unwrap().is_some());
        })
        .await;
        // `busy` only if saving the hold took over a second.
        assert!(
            report.held || !report.busy.is_empty(),
            "{usage_days}: {report:?}"
        );
        assert_eq!(report.dropped, ["audit_events_y2024m02"], "{usage_days}");
        for table in ["tool_calls", "model_calls"] {
            assert_eq!(left(&store, table).await, ["2024-02", "2025-04"]);
        }
        assert_eq!(totals(&store).await, ["2024-02-25"], "{usage_days}");
        assert_eq!(ids(&store).await, ["old"], "{usage_days}");
    }
}

/// The days are read again before each deletion, for a month and for the
/// daily totals.
#[tokio::test]
async fn days_raised_during_a_run_count_at_once() {
    let (store, _) = common::store().await;
    everything_due(&store).await;
    let longer = Retention {
        usage_days: 730,
        spend_days: 3650,
        ..DEFAULTS
    };
    let report = run_with(&store, async {
        store
            .set_audit_retention(&longer, APRIL, &system())
            .await
            .unwrap();
    })
    .await;
    assert!(!report.held);
    assert_eq!(report.dropped, ["audit_events_y2024m02"]);
    for table in ["tool_calls", "model_calls"] {
        assert_eq!(left(&store, table).await, ["2024-02", "2025-04"]);
    }
    assert_eq!(totals(&store).await, ["2024-02-25"]);
}

/// The IDs go last and without the settings' lock, so they look at the hold
/// themselves.
#[tokio::test]
async fn a_hold_turned_on_before_the_ids_go_keeps_them() {
    let (store, _) = common::store().await;
    everything_due(&store).await;
    let mut using = store.pool().begin().await.unwrap();
    sqlx::query("lock table model_call_ids in access exclusive mode")
        .execute(&mut *using)
        .await
        .unwrap();
    let running = (*store).clone();
    let running = tokio::spawn(async move { running.apply_retention(APRIL).await });
    until_waiting(&store, "relation = 'model_call_ids'::regclass").await;
    store
        .set_legal_hold(Some("case 12"), APRIL, &system())
        .await
        .unwrap();
    using.rollback().await.unwrap();

    let report = running.await.unwrap().unwrap();
    assert_eq!((report.spend_rows, report.ids), (1, 0));
    assert_eq!(ids(&store).await, ["old"]);
}

#[tokio::test]
async fn a_table_in_use_is_left_for_the_next_run() {
    let (store, _) = common::store().await;
    fill(&store, &["2024-02", "2024-03", "2025-04"]).await;

    let reading = reader(&store, "tool_calls").await;
    let running = (*store).clone();
    let running = tokio::spawn(async move { running.apply_retention(APRIL).await });
    until_waiting(&store, "relation = 'tool_calls'::regclass").await;
    // Behind the drop, which gives up within a second. Without a limit of its
    // own it would wait for the connection's 30.
    let asked = Instant::now();
    add_tool_call(&store, end_of("2025-04")).await;
    let waited = asked.elapsed();
    assert!(waited < Duration::from_secs(10), "waited {waited:?}");
    let report = running.await.unwrap().unwrap();
    assert_eq!(report.busy, ["tool_calls"]);
    assert_eq!(
        report.dropped,
        [
            "audit_events_y2024m02",
            "audit_events_y2024m03",
            "model_calls_y2024m02",
            "model_calls_y2024m03"
        ]
    );
    assert_eq!(
        left(&store, "tool_calls").await,
        ["2024-02", "2024-03", "2025-04"]
    );
    assert_eq!(one(&store, "select count(*) from tool_calls").await, 4);
    let of_tools = async || {
        let mut records = applied(&store).await;
        records.retain(|(table, _)| table == "tool_calls");
        records
    };
    assert_eq!(of_tools().await, []);
    reading.rollback().await.unwrap();

    let report = store.apply_retention(APRIL).await.unwrap();
    assert_eq!(
        report,
        RetentionReport {
            dropped: vec!["tool_calls_y2024m02".into(), "tool_calls_y2024m03".into()],
            ..RetentionReport::default()
        }
    );
    assert_eq!(
        of_tools().await,
        months_of("tool_calls", 90, &["2024-02", "2024-03"])
    );
}

#[tokio::test]
async fn two_runs_at_once_drop_and_record_once() {
    let (store, _) = common::store().await;
    fill(&store, &["2024-01", "2024-02", "2024-03", "2025-04"]).await;
    add_total(&store, "2024-02-25").await;
    let (one, other) = tokio::join!(store.apply_retention(APRIL), store.apply_retention(APRIL));
    let (one, other) = (one.unwrap(), other.unwrap());
    assert_eq!((&one.busy, &other.busy), (&vec![], &vec![]));
    let mut dropped = [one.dropped, other.dropped].concat();
    dropped.sort();
    let mut expected = Vec::new();
    for table in ["audit_events", "model_calls", "tool_calls"] {
        for month in ["2024m01", "2024m02", "2024m03"] {
            expected.push(format!("{table}_y{month}"));
        }
    }
    assert_eq!(dropped, expected);
    assert_eq!(one.spend_rows + other.spend_rows, 1);

    let months = ["2024-01", "2024-02", "2024-03"];
    let mut records = months_of("audit_events", 365, &months);
    records.extend(months_of("model_calls", 90, &months));
    records.push((
        "spend_daily".to_owned(),
        json!({ "before": "2024-02-26", "days": 400, "rows": 1 }),
    ));
    records.extend(months_of("tool_calls", 90, &months));
    assert_eq!(applied(&store).await, records);

    let third = store.apply_retention(APRIL).await.unwrap();
    assert_eq!(third, RetentionReport::default());
    assert_eq!(applied(&store).await, records);
}

#[tokio::test]
async fn an_unreadable_setting_deletes_nothing() {
    let (store, _) = common::store().await;
    everything_due(&store).await;
    let broken: [(&str, &[u8]); 11] = [
        ("audit_retention", b""),
        ("audit_retention", b"\xff"),
        ("audit_retention", b"90"),
        (
            "audit_retention",
            br#"{"security_days":365,"usage_days":90}"#,
        ),
        (
            "audit_retention",
            br#"{"security_days":365,"usage_days":90,"spend_days":400,"x":1}"#,
        ),
        (
            "audit_retention",
            br#"{"security_days":89,"usage_days":90,"spend_days":400}"#,
        ),
        (
            "audit_retention",
            br#"{"security_days":365,"usage_days":29,"spend_days":400}"#,
        ),
        (
            "audit_retention",
            br#"{"security_days":365,"usage_days":90,"spend_days":3651}"#,
        ),
        ("legal_hold", b""),
        ("legal_hold", br#"{"reason":"case 12"}"#),
        ("legal_hold", br#"{"reason":"case 12","since":"yesterday"}"#),
    ];
    for (name, value) in broken {
        sqlx::query("insert into install_settings (name, value) values ($1, $2)")
            .bind(name)
            .bind(value)
            .execute(store.pool())
            .await
            .unwrap();
        let shown = format!("{name} {}", String::from_utf8_lossy(value));
        let answer = store.apply_retention(APRIL).await;
        assert!(answer.is_err(), "{shown}: {answer:?}");
        assert_nothing_went(&store, &shown).await;
        let read = match name {
            "legal_hold" => store.legal_hold().await.is_err(),
            _ => store.audit_retention().await.is_err(),
        };
        assert!(read, "{shown}");
        run(
            &store,
            &format!("delete from install_settings where name = '{name}'"),
        )
        .await;
    }
    assert_everything_goes(&store).await;
}

/// The month comes from the partition's name, so one that Sekisho didn't
/// make stops the run before anything of its table goes.
#[tokio::test]
async fn a_partition_with_another_name_ends_the_run() {
    let (store, _) = common::store().await;
    fill(&store, &["2024-02", "2025-04"]).await;
    run(
        &store,
        "create table tool_calls_archive partition of tool_calls \
         for values from ('2023-01-01 00:00+00') to ('2023-02-01 00:00+00')",
    )
    .await;
    let error = store.apply_retention(APRIL).await.unwrap_err().to_string();
    assert!(error.contains("tool_calls_archive"), "{error}");
    let tools = one(&store, "select count(*) from tool_calls").await;
    assert_eq!(tools, 2);
}

/// A webhook, and a message to it at each of these times, in this state. The
/// messages' IDs.
async fn messages(
    store: &sekisho_testkit::TestStore,
    sb: &sekisho_core::secret_box::SecretBox,
    at: &[(OffsetDateTime, &str)],
) -> Vec<Uuid> {
    let new = NewWebhook {
        name: "ops".into(),
        url: Url::parse("https://hooks.example.com/1").unwrap(),
        format: WebhookFormat::Standard,
        events: Vec::new(),
        environment: None,
        include_person_names: false,
        allow_private_network: false,
    };
    let admin = common::admin(store).await;
    store
        .create_webhook(sb, new, admin, &system())
        .await
        .unwrap();
    let mut ids = Vec::new();
    for (occurred_at, state) in at {
        let mut tx = store.pool().begin().await.unwrap();
        let alert = Alert {
            event_type: EventType::BudgetExhausted,
            data: json!({}),
            person_name: None,
            environments: &[],
            occurred_at: *occurred_at,
        };
        enqueue(&mut tx, &alert).await.unwrap();
        tx.commit().await.unwrap();
        let id: Uuid = sqlx::query_scalar("select id from webhook_outbox order by id desc limit 1")
            .fetch_one(store.pool())
            .await
            .unwrap();
        if *state != "pending" {
            sqlx::query(
                "update webhook_deliveries set state = $2, next_attempt_at = null, \
                 finished_at = now() where outbox_id = $1",
            )
            .bind(id)
            .bind(*state)
            .execute(store.pool())
            .await
            .unwrap();
        }
        sqlx::query(
            "insert into webhook_attempts (id, delivery_id, started_at, status, duration_ms) \
             select gen_random_uuid(), id, $2, 500, 1 from webhook_deliveries where outbox_id = $1",
        )
        .bind(id)
        .bind(occurred_at)
        .execute(store.pool())
        .await
        .unwrap();
        ids.push(id);
    }
    ids
}

/// The messages left, each of which still has its delivery and attempt.
async fn messages_left(store: &Store) -> Vec<Uuid> {
    let left: Vec<Uuid> = sqlx::query_scalar("select id from webhook_outbox order by id")
        .fetch_all(store.pool())
        .await
        .unwrap();
    for table in ["webhook_deliveries", "webhook_attempts"] {
        let rows = one(store, &format!("select count(*) from {table}")).await;
        assert_eq!(rows, left.len() as i64, "{table}");
    }
    left
}

/// Messages go after the usage days, with their deliveries and attempts; one
/// that still waits to be sent stays, and so does everything under a hold.
#[tokio::test]
async fn the_delivery_log_is_pruned() {
    let (store, sb) = common::store().await;
    // 90 days before `APRIL`.
    let (old, kept) = (
        datetime!(2024-12-31 23:59:59.999999 UTC),
        datetime!(2025-01-01 00:00 UTC),
    );
    let ids = messages(
        &store,
        &sb,
        &[
            (old, "delivered"),
            (old, "failed"),
            (old, "cancelled"),
            (old, "pending"),
            (kept, "delivered"),
        ],
    )
    .await;
    store.ensure_partition_for(APRIL).await.unwrap();
    store
        .set_legal_hold(Some("case 12"), APRIL, &system())
        .await
        .unwrap();
    assert!(store.apply_retention(APRIL).await.unwrap().held);
    assert_eq!(messages_left(&store).await, ids);

    store.set_legal_hold(None, APRIL, &system()).await.unwrap();
    let report = store.apply_retention(APRIL).await.unwrap();
    assert_eq!(
        report,
        RetentionReport {
            webhook_messages: 3,
            ..RetentionReport::default()
        }
    );
    assert_eq!(messages_left(&store).await, ids[3..]);
    // They are no audit records, so nothing says that they went.
    assert_eq!(applied(&store).await, []);
}

/// The hold is read again under the settings' lock, just before they go: here
/// it is turned on while the daily totals, which go before them, are deleted.
#[tokio::test]
async fn a_hold_turned_on_before_the_delivery_log_goes_keeps_it() {
    let (store, sb) = common::store().await;
    let old = datetime!(2024-06-01 00:00 UTC);
    let ids = messages(&store, &sb, &[(old, "delivered")]).await;
    store.ensure_partition_for(APRIL).await.unwrap();
    add_total(&store, "2024-02-25").await;
    let report = run_with_at(&store, "spend_daily", async {
        store
            .set_legal_hold(Some("case 12"), APRIL, &system())
            .await
            .unwrap();
    })
    .await;
    assert_eq!((report.spend_rows, report.webhook_messages), (1, 0));
    // `busy` only if saving the hold took over a second.
    assert!(report.held || !report.busy.is_empty(), "{report:?}");
    assert_eq!(messages_left(&store).await, ids);
}

/// The endpoints are locked before their deliveries, as a deletion of one
/// does: in another order the two could deadlock.
#[tokio::test]
async fn the_delivery_log_waits_for_an_endpoint_that_is_deleted() {
    let (store, sb) = common::store().await;
    let old = datetime!(2024-06-01 00:00 UTC);
    let ids = messages(&store, &sb, &[(old, "delivered")]).await;
    store.ensure_partition_for(APRIL).await.unwrap();
    let mut deleting = store.pool().begin().await.unwrap();
    sqlx::query("select 1 from webhook_endpoints for update")
        .execute(&mut *deleting)
        .await
        .unwrap();
    let report = store.apply_retention(APRIL).await.unwrap();
    assert_eq!(report.busy, ["webhook_outbox"]);
    assert_eq!(report.webhook_messages, 0);
    assert_eq!(messages_left(&store).await, ids);
    deleting.rollback().await.unwrap();
    let report = store.apply_retention(APRIL).await.unwrap();
    assert_eq!(report.webhook_messages, 1, "{report:?}");
}

/// A redelivery asked for while the log is pruned keeps its message.
#[tokio::test]
async fn a_redelivery_outlives_the_pruning_it_met() {
    let (store, sb) = common::store().await;
    let old = datetime!(2024-06-01 00:00 UTC);
    let ids = messages(&store, &sb, &[(old, "failed")]).await;
    let row = "select endpoint_id, id from webhook_deliveries";
    let (endpoint, delivery): (Uuid, Uuid) =
        sqlx::query_as(row).fetch_one(store.pool()).await.unwrap();
    // `redeliver` stops half way, at the delivery, which is locked here.
    let mut holding = store.pool().begin().await.unwrap();
    sqlx::query("select 1 from webhook_deliveries for update")
        .execute(&mut *holding)
        .await
        .unwrap();
    let asking = (*store).clone();
    let asking = tokio::spawn(async move { asking.redeliver(endpoint, delivery).await });
    // Whoever waits for a row holds its place in the row's queue.
    let waits =
        |table: &str| format!("granted and locktype = 'tuple' and relation = '{table}'::regclass");
    until(&store, &waits("webhook_deliveries")).await;
    let pruning = (*store).clone();
    let pruning = tokio::spawn(async move { pruning.apply_retention(APRIL).await });
    until(&store, &waits("webhook_outbox")).await;
    holding.commit().await.unwrap();
    asking.await.unwrap().unwrap();
    let report = pruning.await.unwrap().unwrap();
    assert_eq!(report.webhook_messages, 0, "{report:?}");
    assert_eq!(messages_left(&store).await, ids);
}
