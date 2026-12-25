//! The record of each model call, and the one transaction that writes it and
//! charges the budgets (D364).

mod common;

use std::time::Duration;

use sekisho_core::audit::{Actor, AuditContext, EnvRef};
use sekisho_core::coding_tool::{ToolInfo, ToolName};
use sekisho_core::money::MicroUsd;
use sekisho_core::names::EnvName;
use sekisho_core::window::{BudgetWindow, WindowKind};
use sekisho_store::model_calls::{Charged, Crossing, ModelCall, PartSpend, PricedBy, Tokens};
use sekisho_store::replicas::CallState;
use sekisho_store::{Budget, BudgetScope, EnvironmentSpec, NewBudget, Store, StoreOptions};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::macros::datetime;
use uuid::Uuid;

const NOW: OffsetDateTime = datetime!(2026-11-20 12:00 UTC);

/// A call by a person with a key, priced at 100 micro-USD.
fn call(request: &str) -> ModelCall {
    ModelCall {
        request_id: request.into(),
        occurred_at: NOW,
        actor: Actor::person(Uuid::from_u128(1), "ada@example.com"),
        key_id: Some("aaaaaaaaaaaa".into()),
        environment: EnvRef {
            id: Uuid::from_u128(2),
            name: "data-team".into(),
        },
        labels: json!({ "cost-center": "42" }),
        provider: "anthropic".into(),
        model: "claude-priced".into(),
        tokens: Tokens {
            input: 10,
            output: 5,
            cache_read: Some(3),
            cache_write: Some(0),
        },
        spend: PartSpend {
            input: Some(MicroUsd(40)),
            output: Some(MicroUsd(50)),
            cache_read: Some(MicroUsd(10)),
            cache_write: Some(MicroUsd(0)),
        },
        total: MicroUsd(100),
        priced_by: PricedBy::Admin,
        estimated: false,
        status: Some(200),
        tool: ToolInfo {
            name: ToolName::ClaudeCode,
            version: Some("2.1.0".into()),
            session: Some("s-1".into()),
        },
        user_agent: Some("claude-cli/2.1.0".into()),
        trace_id: Some("0af7651916cd43dd8448eb211c80319c".into()),
    }
}

/// A budget of `limit` micro-USD a month, for the environment `team`.
async fn budget(store: &Store, name: &str, limit: i64) -> Budget {
    let env = EnvName::parse("team").unwrap();
    let spec = EnvironmentSpec {
        access_groups: vec!["github/eng".into()],
        ..EnvironmentSpec::new(env.clone())
    };
    store
        .upsert_environment(spec, common::admin(store).await, &AuditContext::system())
        .await
        .unwrap();
    store
        .create_budget(
            NewBudget {
                name: name.into(),
                scope: BudgetScope::Environment(env),
                limit: MicroUsd(limit),
                window: BudgetWindow {
                    kind: WindowKind::Month,
                    calendar: true,
                },
            },
            &AuditContext::system(),
        )
        .await
        .unwrap()
}

async fn spent(store: &Store, budget: &Budget) -> i64 {
    let status = store.status(std::slice::from_ref(budget), NOW).await;
    status.unwrap()[0].spent.0
}

/// Every row of `table` as JSON, oldest first.
async fn rows(store: &Store, table: &str, order: &str) -> Vec<Value> {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "select to_jsonb(t) from {table} t order by {order}"
    )))
    .fetch_all(store.pool())
    .await
    .unwrap()
}

async fn calls(store: &Store) -> Vec<Value> {
    rows(store, "model_calls", "occurred_at, id").await
}

async fn daily(store: &Store) -> Vec<Value> {
    rows(store, "spend_daily", "day, model, tool_name, labels::text").await
}

/// The values of `row` under `columns`, to compare in one go.
fn pick(row: &Value, columns: &[&str]) -> Vec<Value> {
    columns.iter().map(|c| row[*c].clone()).collect()
}

const COSTS: [&str; 5] = [
    "cost_input",
    "cost_output",
    "cost_cache_read",
    "cost_cache_write",
    "cost_total",
];

const TOKENS: [&str; 4] = [
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
];

#[tokio::test]
async fn a_call_is_one_row_with_all_it_holds() {
    let (store, _) = common::store().await;
    let creator = (Uuid::from_u128(9), "bob@example.com".to_owned());
    let mut call = call("r1");
    call.actor = Actor::agent(Uuid::from_u128(1), "reviewer", Some(creator));
    store.record_model_call(&call, &[], NOW).await.unwrap();

    let rows = calls(&store).await;
    assert_eq!(rows.len(), 1);
    let mut row = rows[0].clone();
    // The two the store makes itself.
    let row = row.as_object_mut().unwrap();
    assert!(row.remove("id").unwrap().is_string());
    assert!(row.remove("recorded_at").unwrap().is_string());
    assert_eq!(
        Value::Object(row.clone()),
        json!({
            "occurred_at": "2026-11-20T12:00:00+00:00",
            "schema_version": 1,
            "request_id": "r1",
            "actor_kind": "agent",
            "actor_id": Uuid::from_u128(1),
            "actor_name": "reviewer",
            "on_behalf_of_id": Uuid::from_u128(9),
            "on_behalf_of_name": "bob@example.com",
            "key_id": "aaaaaaaaaaaa",
            "environment_id": Uuid::from_u128(2),
            "environment_name": "data-team",
            "labels": { "cost-center": "42" },
            "provider": "anthropic",
            "model": "claude-priced",
            "input_tokens": 10,
            "output_tokens": 5,
            "cache_read_tokens": 3,
            "cache_write_tokens": 0,
            "cost_input": 40,
            "cost_output": 50,
            "cost_cache_read": 10,
            "cost_cache_write": 0,
            "cost_total": 100,
            "priced_by": "admin",
            "estimated": false,
            "status": 200,
            "tool_name": "claude-code",
            "tool_version": "2.1.0",
            "tool_session": "s-1",
            "user_agent": "claude-cli/2.1.0",
            "trace_id": "0af7651916cd43dd8448eb211c80319c",
        })
    );
}

#[tokio::test]
async fn a_repeated_charge_changes_nothing() {
    let (store, _) = common::store().await;
    let budget = budget(&store, "team", 1_000).await;
    let first = store
        .record_model_call(&call("r1"), &[budget.id], NOW)
        .await
        .unwrap();
    assert!(first.new);
    let before = calls(&store).await;

    // The same report again, and one with other figures and a later time.
    let mut other = call("r1");
    other.total = MicroUsd(900);
    other.tokens.input = 77;
    other.occurred_at = NOW + time::Duration::days(1);
    for call in [&call("r1"), &other] {
        let again = store
            .record_model_call(call, &[budget.id], NOW)
            .await
            .unwrap();
        assert_eq!(
            again,
            Charged {
                new: false,
                crossings: Vec::new()
            }
        );
    }
    assert_eq!(calls(&store).await, before);
    assert_eq!(spent(&store, &budget).await, 100);
    let daily = daily(&store).await;
    assert_eq!(daily.len(), 1);
    assert_eq!(daily[0]["calls"], 1);
    assert_eq!(daily[0]["cost_total"], 100);
}

/// Several copies of one report at once: agentgateway's repeat, or a retry
/// whose first try is still running.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_same_request_at_once_is_charged_once() {
    let (store, _) = common::store().await;
    let budget = budget(&store, "team", 1_000).await;
    let tasks: Vec<_> = (0..10)
        .map(|_| {
            let (store, id) = (store.clone(), budget.id);
            tokio::spawn(async move { store.record_model_call(&call("r1"), &[id], NOW).await })
        })
        .collect();
    let mut new = 0;
    for task in tasks {
        new += u32::from(task.await.unwrap().unwrap().new);
    }
    assert_eq!(new, 1);
    assert_eq!(calls(&store).await.len(), 1);
    assert_eq!(spent(&store, &budget).await, 100);
}

/// The row, the day's total and the budgets commit together: when one budget
/// can't be charged, nothing is kept, and the next try charges all of it.
#[tokio::test]
async fn a_failed_charge_leaves_nothing_behind() {
    let (store, _) = common::store().await;
    let budget = budget(&store, "team", 1_000).await;
    sqlx::raw_sql("alter table spend rename to spend_away")
        .execute(store.pool())
        .await
        .unwrap();
    let failed = store
        .record_model_call(&call("r1"), &[budget.id], NOW)
        .await;
    assert!(failed.is_err());
    assert!(calls(&store).await.is_empty());
    assert!(daily(&store).await.is_empty());

    sqlx::raw_sql("alter table spend_away rename to spend")
        .execute(store.pool())
        .await
        .unwrap();
    let charged = store
        .record_model_call(&call("r1"), &[budget.id], NOW)
        .await
        .unwrap();
    assert!(charged.new);
    assert_eq!(calls(&store).await.len(), 1);
    assert_eq!(spent(&store, &budget).await, 100);
}

#[tokio::test]
async fn cache_counts_are_null_when_the_provider_gives_none() {
    let (store, _) = common::store().await;
    let mut none = call("r1");
    (none.tokens.cache_read, none.tokens.cache_write) = (None, None);
    (none.spend.cache_read, none.spend.cache_write) = (None, None);
    store.record_model_call(&none, &[], NOW).await.unwrap();
    let null_cache = [json!(10), json!(5), Value::Null, Value::Null];
    assert_eq!(pick(&calls(&store).await[0], &TOKENS), null_cache);
    let costs = [json!(40), json!(50), Value::Null, Value::Null, json!(100)];
    assert_eq!(pick(&calls(&store).await[0], &COSTS), costs);
    assert_eq!(pick(&daily(&store).await[0], &TOKENS), null_cache);
    assert_eq!(pick(&daily(&store).await[0], &COSTS), costs);

    // A call that has figures gives the day some; one without adds nothing.
    let mut second = none.clone();
    second.request_id = "r3".into();
    for call in [call("r2"), second] {
        store.record_model_call(&call, &[], NOW).await.unwrap();
    }
    let daily = daily(&store).await;
    assert_eq!(daily.len(), 1);
    assert_eq!(
        pick(&daily[0], &TOKENS),
        [json!(30), json!(15), json!(3), json!(0)]
    );
}

/// An unpriced call is recorded and charges nothing, and its cost is no
/// figure rather than 0 (ruling: never taken for a priced call that cost 0).
#[tokio::test]
async fn an_unpriced_call_is_not_a_call_that_cost_nothing() {
    let (store, _) = common::store().await;
    let budget = budget(&store, "team", 1_000).await;
    let mut unpriced = call("r1");
    unpriced.priced_by = PricedBy::Unpriced;
    unpriced.spend = PartSpend::default();
    unpriced.model = "unknown-model".into();
    let mut free = call("r2");
    free.total = MicroUsd(0);
    for call in [&unpriced, &free] {
        let charged = store
            .record_model_call(call, &[budget.id], NOW)
            .await
            .unwrap();
        assert!(charged.new && charged.crossings.is_empty());
    }
    let rows = calls(&store).await;
    let priced = |row: &Value| pick(row, &["model", "priced_by", "cost_total"]);
    assert_eq!(
        priced(&rows[0]),
        [json!("unknown-model"), json!("unpriced"), Value::Null]
    );
    assert_eq!(
        priced(&rows[1]),
        [json!("claude-priced"), json!("admin"), json!(0)]
    );
    let daily = daily(&store).await;
    assert_eq!(
        pick(&daily[0], &["model", "cost_total"]),
        [json!("claude-priced"), json!(0)]
    );
    assert_eq!(
        pick(&daily[1], &["model", "cost_total", "calls"]),
        [json!("unknown-model"), Value::Null, json!(1)]
    );
    assert_eq!(spent(&store, &budget).await, 0);
}

/// Crossings of a budget of 10,000 micro-USD, by charges that take it to
/// 79 %, 81 %, 82 % and past its limit.
#[tokio::test]
async fn crossings_are_reported_once() {
    let (store, _) = common::store().await;
    let budget = budget(&store, "team", 10_000).await;
    let month = datetime!(2026-11-01 0:00 UTC);
    let crossed = |threshold_percent, before, after| Crossing {
        budget: budget.id,
        window_start: month,
        threshold_percent,
        before: MicroUsd(before),
        after: MicroUsd(after),
        limit: MicroUsd(10_000),
    };
    for (request, total, want) in [
        ("r1", 4_999, vec![]),
        // Exactly on a threshold crosses it.
        ("r2", 1, vec![crossed(50, 4_999, 5_000)]),
        ("r3", 2_900, vec![]),
        ("r4", 200, vec![crossed(80, 7_900, 8_100)]),
        ("r5", 100, vec![]),
        ("r6", 5_000, vec![crossed(100, 8_200, 13_200)]),
        ("r7", 1, vec![]),
    ] {
        let mut call = call(request);
        call.total = MicroUsd(total);
        let charged = store
            .record_model_call(&call, &[budget.id], NOW)
            .await
            .unwrap();
        assert_eq!(charged.crossings, want, "{request}");
    }
}

#[tokio::test]
async fn one_charge_can_cross_every_threshold_and_no_limit_has_none() {
    let (store, _) = common::store().await;
    let small = budget(&store, "small", 99).await;
    let nothing = budget(&store, "nothing", 0).await;
    let charged = store
        .record_model_call(&call("r1"), &[small.id, nothing.id], NOW)
        .await
        .unwrap();
    let crossed: Vec<(Uuid, u8)> = charged
        .crossings
        .iter()
        .map(|c| (c.budget, c.threshold_percent))
        .collect();
    assert_eq!(crossed, [(small.id, 50), (small.id, 80), (small.id, 100)]);
}

/// Charges that share budgets, listed in any order, neither deadlock nor
/// lose spend: each takes the day's total first and then the budgets by ID.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn charges_at_once_neither_deadlock_nor_lose_spend() {
    let (store, _) = common::store().await;
    let mut budgets = Vec::new();
    for name in ["a", "b", "c"] {
        budgets.push(budget(&store, name, 4_000).await);
    }
    let ids: Vec<Uuid> = budgets.iter().map(|b| b.id).collect();
    let tasks: Vec<_> = (0..60)
        .map(|n: usize| {
            let (store, mut ids) = (store.clone(), ids.clone());
            ids.rotate_left(n % 3);
            if n.is_multiple_of(2) {
                ids.reverse();
            }
            tokio::spawn(async move {
                // Two days' totals, so not every charge waits for the first.
                let mut call = call(&format!("r{n}"));
                call.occurred_at -= time::Duration::days((n % 2) as i64);
                store.record_model_call(&call, &ids, NOW).await
            })
        })
        .collect();
    let mut crossings = Vec::new();
    for task in tasks {
        let charged = task.await.unwrap().expect("no deadlock");
        crossings.extend(charged.crossings);
    }
    for budget in &budgets {
        assert_eq!(spent(&store, budget).await, 6_000);
        let mut crossed: Vec<u8> = crossings
            .iter()
            .filter(|c| c.budget == budget.id)
            .map(|c| c.threshold_percent)
            .collect();
        crossed.sort_unstable();
        assert_eq!(crossed, [50, 80, 100], "each once, by one charge");
    }
    let daily = daily(&store).await;
    assert_eq!(daily.len(), 2);
    for day in &daily {
        assert_eq!(
            pick(day, &["calls", "cost_total"]),
            [json!(30), json!(3_000)]
        );
    }
}

/// A budget deleted after it was looked up is skipped: the others are
/// charged and the row is kept.
#[tokio::test]
async fn a_budget_deleted_meanwhile_is_skipped() {
    let (store, _) = common::store().await;
    let kept = budget(&store, "kept", 1_000).await;
    let deleted = budget(&store, "deleted", 1_000).await;
    store
        .delete_budget(deleted.id, &AuditContext::system())
        .await
        .unwrap();
    let charged = store
        .record_model_call(&call("r1"), &[deleted.id, kept.id], NOW)
        .await
        .unwrap();
    assert!(charged.new);
    assert_eq!(spent(&store, &kept).await, 100);
    assert_eq!(calls(&store).await.len(), 1);

    // Deleted while the charge waits for it.
    let going = budget(&store, "going", 1_000).await;
    let mut tx = store.pool().begin().await.unwrap();
    sqlx::query("delete from budgets where id = $1")
        .bind(going.id)
        .execute(&mut *tx)
        .await
        .unwrap();
    let (other, ids) = (store.clone(), [going.id, kept.id]);
    let charge = tokio::spawn(async move { other.record_model_call(&call("r2"), &ids, NOW).await });
    while !waiting(&store).await {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    tx.commit().await.unwrap();
    assert!(charge.await.unwrap().unwrap().new);
    assert_eq!(spent(&store, &kept).await, 200);
    assert_eq!(calls(&store).await.len(), 2);
}

/// Whether a session of this database waits for a lock.
async fn waiting(store: &Store) -> bool {
    sqlx::query_scalar(
        "select exists (select 1 from pg_stat_activity \
         where datname = current_database() and wait_event_type = 'Lock')",
    )
    .fetch_one(store.pool())
    .await
    .unwrap()
}

/// Calls without a key or a known tool still add up in one row, and each
/// part of the key that differs is a row of its own.
#[tokio::test]
async fn a_day_has_one_row_for_what_is_alike() {
    let (store, _) = common::store().await;
    let mut session = call("r1");
    session.key_id = None;
    session.tool = ToolInfo {
        name: ToolName::Unknown,
        version: None,
        session: None,
    };
    session.labels = json!({ "b": "2", "a": "1" });
    let mut same = session.clone();
    same.request_id = "r2".into();
    // The same labels, written in another order; a renamed person.
    same.labels = json!({ "a": "1", "b": "2" });
    same.actor = Actor::person(Uuid::from_u128(1), "ada@new.example.com");
    for call in [&session, &same] {
        store.record_model_call(call, &[], NOW).await.unwrap();
    }
    let rows = daily(&store).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        pick(
            &rows[0],
            &[
                "day",
                "payer_id",
                "payer_name",
                "environment_name",
                "key_id",
                "tool_name",
                "labels",
                "calls",
                "input_tokens",
                "cost_total"
            ]
        ),
        [
            json!("2026-11-20"),
            json!(Uuid::from_u128(1)),
            json!("ada@new.example.com"),
            json!("data-team"),
            json!(""),
            json!("unknown"),
            json!({ "a": "1", "b": "2" }),
            json!(2),
            json!(20),
            json!(200)
        ]
    );

    let change: [fn(&mut ModelCall); 7] = [
        |c| c.occurred_at += time::Duration::days(1),
        |c| c.actor.id = Some(Uuid::from_u128(5)),
        |c| c.environment.id = Uuid::from_u128(5),
        |c| c.key_id = Some("bbbbbbbbbbbb".into()),
        |c| c.model = "other".into(),
        |c| c.tool.name = ToolName::Codex,
        |c| c.labels = json!({}),
    ];
    for (n, change) in change.iter().enumerate() {
        let mut call = session.clone();
        call.request_id = format!("other-{n}");
        change(&mut call);
        store.record_model_call(&call, &[], NOW).await.unwrap();
        assert_eq!(daily(&store).await.len(), n + 2, "change {n}");
    }
}

/// The day is the UTC day of the call's start, whatever the offset it came
/// with; the budgets' window is the charge's.
#[tokio::test]
async fn a_call_over_a_month_boundary_belongs_to_its_start() {
    let (store, _) = common::store().await;
    let budget = budget(&store, "team", 1_000).await;
    let mut late = call("r1");
    // 2024-05-01 01:30 at +02:00, a month no partition was made for.
    late.occurred_at = datetime!(2024-05-01 1:30 +2);
    let charged = store
        .record_model_call(&late, &[budget.id], NOW)
        .await
        .unwrap();
    assert!(charged.new);
    assert_eq!(daily(&store).await[0]["day"], "2024-04-30");
    assert_eq!(
        rows(&store, "model_calls_y2024m04", "id").await.len(),
        1,
        "in April's partition"
    );
    assert_eq!(spent(&store, &budget).await, 100);
}

/// The last microsecond of a month and the first moment of the next are in
/// their own months and days, UTC.
#[tokio::test]
async fn a_month_ends_at_midnight_utc() {
    let (store, _) = common::store().await;
    for (request, occurred_at) in [
        ("last", datetime!(2026-11-30 23:59:59.999999 UTC)),
        ("first", datetime!(2026-12-01 00:00:00 UTC)),
    ] {
        let mut call = call(request);
        call.occurred_at = occurred_at;
        store.record_model_call(&call, &[], NOW).await.unwrap();
    }
    for (table, request, at) in [
        (
            "model_calls_y2026m11",
            "last",
            "2026-11-30T23:59:59.999999+00:00",
        ),
        ("model_calls_y2026m12", "first", "2026-12-01T00:00:00+00:00"),
    ] {
        let rows = rows(&store, table, "id").await;
        assert_eq!(rows.len(), 1, "{table}");
        assert_eq!(
            pick(&rows[0], &["request_id", "occurred_at"]),
            [json!(request), json!(at)]
        );
    }
    let daily = daily(&store).await;
    let days: Vec<_> = daily.iter().map(|d| pick(d, &["day", "calls"])).collect();
    assert_eq!(
        days,
        [
            [json!("2026-11-30"), json!(1)],
            [json!("2026-12-01"), json!(1)]
        ]
    );
}

/// Charges to one busy budget wait for each other on a connection each. They
/// never take them all: `extAuthz` reads the budgets on the same pool before
/// it lets a request through.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn charges_on_a_busy_budget_leave_connections_for_request_checks() {
    let (test, _) = common::store().await;
    let budget = budget(&test, "team", 1_000_000).await;
    // So the budget has a row to lock.
    test.record_model_call(&call("r0"), &[budget.id], NOW)
        .await
        .unwrap();
    let options = StoreOptions { max_connections: 4 };
    let store = Store::connect(test.database_url(), options).await.unwrap();
    let mut busy = test.pool().begin().await.unwrap();
    sqlx::query("select from spend where budget_id = $1 for update")
        .bind(budget.id)
        .execute(&mut *busy)
        .await
        .unwrap();
    let charges: Vec<_> = (1..=20)
        .map(|n| {
            let (store, id) = (store.clone(), budget.id);
            tokio::spawn(async move {
                let call = call(&format!("r{n}"));
                store.record_model_call(&call, &[id], NOW).await
            })
        })
        .collect();
    while !waiting(&test).await {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    // Time for the rest of them to take what they may.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let team = EnvName::parse("team").unwrap();
    for _ in 0..5 {
        let check = async {
            let budgets = store
                .applicable_budgets(&team, None, Uuid::from_u128(1))
                .await?;
            store.status(&budgets, NOW).await
        };
        let checked = tokio::time::timeout(std::time::Duration::from_secs(2), check).await;
        let status = checked.expect("a connection for a request check").unwrap();
        assert_eq!(status[0].spent, MicroUsd(100));
    }
    busy.rollback().await.unwrap();
    for charge in charges {
        assert!(charge.await.unwrap().unwrap().new);
    }
    assert_eq!(spent(&test, &budget).await, 2_100);
}

/// A charge that failed gives its place back at once, so its caller's pause
/// before the next try holds up nobody.
#[tokio::test]
async fn a_failed_charge_gives_its_place_back() {
    let (test, _) = common::store().await;
    let budget = budget(&test, "team", 1_000).await;
    // Room for one charge at a time.
    let options = StoreOptions { max_connections: 1 };
    let store = Store::connect(test.database_url(), options).await.unwrap();
    let mut bad = call("bad");
    bad.labels = json!("\u{0}");
    let failed = store.record_model_call(&bad, &[budget.id], NOW).await;
    assert!(failed.is_err());
    let good = call("r1");
    let next = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        store.record_model_call(&good, &[budget.id], NOW),
    )
    .await;
    assert!(next.expect("room for the next").unwrap().new);
}

/// A total at the end of what a bigint holds stays there: the next charge
/// succeeds, and the budget stays spent.
#[tokio::test]
async fn totals_stop_at_the_largest_amount() {
    let (store, _) = common::store().await;
    let budget = budget(&store, "team", 1_000).await;
    for request in ["r1", "r2"] {
        let mut call = call(request);
        call.total = MicroUsd(i64::MAX);
        call.spend.input = Some(MicroUsd(i64::MAX));
        call.tokens.input = u64::MAX;
        store
            .record_model_call(&call, &[budget.id], NOW)
            .await
            .unwrap();
    }
    assert_eq!(spent(&store, &budget).await, i64::MAX);
    let daily = daily(&store).await;
    assert_eq!(
        pick(&daily[0], &["calls", "input_tokens", "cost_total"]),
        [json!(2), json!(i64::MAX), json!(i64::MAX)]
    );
}

/// What a client chose (the model's name, a session, a User-Agent) can't
/// make the row fail, and with it the charge.
#[tokio::test]
async fn no_text_loses_a_charge() {
    let (store, _) = common::store().await;
    let budget = budget(&store, "team", 1_000).await;
    let bad = format!("a\0b\n{}", "é".repeat(5_000));
    let mut call = call("r1");
    call.model.clone_from(&bad);
    call.user_agent = Some(bad.clone());
    call.tool.version = Some(bad.clone());
    call.tool.session = Some(bad.clone());
    call.trace_id = Some(bad.clone());
    call.actor.name = Some(bad);
    call.status = Some(u16::MAX);
    store
        .record_model_call(&call, &[budget.id], NOW)
        .await
        .unwrap();
    let row = &calls(&store).await[0];
    assert_eq!(row["model"], format!("ab{}", "é".repeat(254)));
    assert_eq!(row["user_agent"], row["model"]);
    assert_eq!(spent(&store, &budget).await, 100);
}

#[tokio::test]
async fn a_call_is_never_changed_or_deleted() {
    let (store, _) = common::store().await;
    store
        .record_model_call(&call("r1"), &[], NOW)
        .await
        .unwrap();
    for statement in [
        "update model_calls set cost_total = 0",
        "delete from model_calls",
        "truncate model_calls",
    ] {
        let error = sqlx::query(statement)
            .execute(store.pool())
            .await
            .expect_err(statement);
        assert!(error.to_string().contains("append-only"), "{error}");
    }
}

/// Another replica may still charge a request as long as it renews its row;
/// one that took it away, or stopped renewing it, never will.
#[tokio::test]
async fn a_request_is_expected_while_its_replica_is_there() {
    let (store, _) = common::store().await;
    let minute = Duration::from_secs(60);
    let state = async |request: &str| {
        let state = store.call_state(request, "0a1b2c3d", minute).await;
        state.unwrap()
    };
    assert_eq!(state("r1").await, CallState::Lost, "never there");
    store.renew_replica("0a1b2c3d").await.unwrap();
    store.renew_replica("ffffffff").await.unwrap();
    assert_eq!(state("r1").await, CallState::Expected);

    let older = async |by: &str| {
        sqlx::query("update replicas set seen_at = seen_at - $1::text::interval")
            .bind(by)
            .execute(store.pool())
            .await
            .unwrap();
    };
    older("50 s").await;
    assert_eq!(state("r1").await, CallState::Expected);
    older("11 s").await;
    assert_eq!(state("r1").await, CallState::Lost, "61 s without a word");
    store.renew_replica("0a1b2c3d").await.unwrap();
    assert_eq!(state("r1").await, CallState::Expected);

    assert!(!store.is_recorded("r1").await.unwrap());
    store
        .record_model_call(&call("r1"), &[], NOW)
        .await
        .unwrap();
    assert!(store.is_recorded("r1").await.unwrap());
    assert_eq!(state("r1").await, CallState::Recorded);
    store.remove_replica("0a1b2c3d").await.unwrap();
    assert_eq!(state("r1").await, CallState::Recorded);
    assert_eq!(state("r2").await, CallState::Lost);

    // Whoever stopped without a word is forgotten in the end.
    older("25 h").await;
    store.renew_replica("0a1b2c3d").await.unwrap();
    let left = rows(&store, "replicas", "id").await;
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0]["id"], "0a1b2c3d");
}
