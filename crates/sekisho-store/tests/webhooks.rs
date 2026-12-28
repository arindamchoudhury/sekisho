//! Webhooks: which endpoints an alert reaches, how its deliveries are claimed
//! and how they end (D362, D363). Sending them is `sekisho-server`'s.

mod common;

use std::future::Future;

use sekisho_core::audit::AuditContext;
use sekisho_core::names::EnvName;
use sekisho_core::secret_box::SecretBox;
use sekisho_store::webhooks::{
    Alert, Attempt, Claim, Delivery, DeliveryState, DisabledReason, EventType, MAX_ATTEMPTS,
    NewWebhook, SigningSecret, Webhook, WebhookFormat, WebhookPatch, enqueue,
};
use sekisho_store::{EnvironmentSpec, Store, StoreError};
use sekisho_testkit::TestStore;
use sekisho_testkit::audit::of;
use serde_json::json;
use time::{Duration, OffsetDateTime};
use url::Url;
use uuid::Uuid;

fn system() -> AuditContext {
    AuditContext::system()
}

fn env(name: &str) -> EnvName {
    EnvName::parse(name).unwrap()
}

/// A whole-install endpoint for every type, called `name`.
fn new(name: &str) -> NewWebhook {
    NewWebhook {
        name: name.into(),
        url: Url::parse("https://hooks.example.com/services/T1").unwrap(),
        format: WebhookFormat::Standard,
        events: Vec::new(),
        environment: None,
        include_person_names: false,
        allow_private_network: false,
    }
}

struct World {
    store: TestStore,
    sb: SecretBox,
    admin: Uuid,
}

async fn world() -> World {
    let (store, sb) = common::store().await;
    let admin = common::admin(&store).await;
    World { store, sb, admin }
}

impl World {
    async fn add(&self, new: NewWebhook) -> Webhook {
        let made = self
            .store
            .create_webhook(&self.sb, new, self.admin, &system())
            .await;
        made.unwrap().0
    }

    /// An environment, and its ID.
    async fn environment(&self, name: &str) -> Uuid {
        let spec = EnvironmentSpec {
            access_groups: vec!["github/eng".into()],
            ..EnvironmentSpec::new(env(name))
        };
        self.store
            .upsert_environment(spec, self.admin, &system())
            .await
            .unwrap();
        sqlx::query_scalar("select id from environments where name = $1")
            .bind(name)
            .fetch_one(self.store.pool())
            .await
            .unwrap()
    }

    /// Enqueues an alert in a transaction of its own.
    async fn alert(&self, event_type: EventType, environments: &[Uuid]) {
        let mut tx = self.store.pool().begin().await.unwrap();
        let alert = alert(event_type, environments);
        enqueue(&mut tx, &alert).await.unwrap();
        tx.commit().await.unwrap();
    }

    async fn now(&self) -> OffsetDateTime {
        self.store.database_time().await.unwrap()
    }

    async fn deliveries(&self, endpoint: &Webhook) -> Vec<Delivery> {
        let all = self.store.webhook_deliveries(endpoint.id, None, 200).await;
        all.unwrap()
    }

    async fn one_delivery(&self, endpoint: &Webhook) -> Delivery {
        let mut all = self.deliveries(endpoint).await;
        assert_eq!(all.len(), 1, "{all:?}");
        all.remove(0)
    }

    async fn claim(&self, now: OffsetDateTime) -> Claim {
        let claimed = self.store.claim_delivery(now).await.unwrap();
        claimed.expect("a delivery is due")
    }

    async fn nothing_due(&self, now: OffsetDateTime) {
        let claimed = self.store.claim_delivery(now).await.unwrap();
        assert!(claimed.is_none(), "{claimed:?}");
    }

    async fn finish(&self, claim: &Claim, attempt: Attempt, now: OffsetDateTime) {
        self.store
            .finish_attempt(claim, &attempt, now)
            .await
            .unwrap();
    }

    async fn disable(&self, endpoint: &Webhook, disabled: bool) -> Webhook {
        let patch = WebhookPatch {
            disabled: Some(disabled),
            ..WebhookPatch::default()
        };
        self.store
            .update_webhook(&self.sb, endpoint.id, patch, &system())
            .await
            .unwrap()
    }

    async fn count(&self, table: &str) -> i64 {
        let sql = format!("select count(*) from {table}");
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .fetch_one(self.store.pool())
            .await
            .unwrap()
    }
}

fn alert(event_type: EventType, environments: &[Uuid]) -> Alert<'_> {
    Alert {
        event_type,
        data: json!({ "budget": "month" }),
        person_name: None,
        environments,
        occurred_at: OffsetDateTime::now_utc(),
    }
}

/// An answer with this status, and another attempt at `retry_at`.
fn answered(status: u16, retry_at: Option<OffsetDateTime>) -> Attempt {
    Attempt {
        started_at: OffsetDateTime::now_utc(),
        duration: std::time::Duration::from_millis(12),
        status: Some(status),
        error: None,
        retry_at,
    }
}

/// Runs `going` until its transaction waits for a lock.
async fn waits<T: Send + 'static>(
    store: &Store,
    going: impl Future<Output = T> + Send + 'static,
) -> tokio::task::JoinHandle<T> {
    let task = tokio::spawn(going);
    let since = std::time::Instant::now();
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "select count(*) from pg_stat_activity \
             where datname = current_database() and wait_event_type = 'Lock'",
        )
        .fetch_one(store.pool())
        .await
        .unwrap();
        if waiting > 0 {
            return task;
        }
        assert!(!task.is_finished(), "it never waited for the lock");
        assert!(since.elapsed().as_secs() < 20, "it never waited");
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn an_alert_reaches_the_endpoints_it_concerns() {
    use EventType::{BudgetExhausted, BudgetThresholdCrossed, EntryQuarantined};
    let w = world().await;
    let (blue, red) = (w.environment("blue").await, w.environment("red").await);
    let green = w.environment("green").await;
    let all = w.add(new("all")).await;
    let budgets = NewWebhook {
        events: vec![BudgetThresholdCrossed, BudgetExhausted],
        ..new("budgets")
    };
    let budgets = w.add(budgets).await;
    let of = |name: &str| NewWebhook {
        environment: Some(env(name)),
        ..new(name)
    };
    let (blues, reds) = (w.add(of("blue")).await, w.add(of("red")).await);
    let greens = w.add(of("green")).await;
    let off = w.add(new("off")).await;
    w.disable(&off, true).await;

    // A budget of `blue`; an entry two environments list; a budget across
    // all of them, which is the install's alone.
    w.alert(BudgetExhausted, &[blue]).await;
    w.alert(EntryQuarantined, &[blue, red]).await;
    w.alert(BudgetThresholdCrossed, &[]).await;
    let late = w.add(new("late")).await;

    let types = async |endpoint: &Webhook| -> Vec<EventType> {
        let mut all = w.deliveries(endpoint).await;
        all.reverse();
        all.iter().map(|d| d.event_type).collect()
    };
    assert_eq!(
        types(&all).await,
        [BudgetExhausted, EntryQuarantined, BudgetThresholdCrossed]
    );
    assert_eq!(
        types(&budgets).await,
        [BudgetExhausted, BudgetThresholdCrossed]
    );
    assert_eq!(types(&blues).await, [BudgetExhausted, EntryQuarantined]);
    assert_eq!(types(&reds).await, [EntryQuarantined]);
    for none in [&greens, &off, &late] {
        assert_eq!(types(none).await, [], "{}", none.name);
    }
    // One message each, however many endpoints get it: they share its ID.
    assert_eq!(w.count("webhook_outbox").await, 3);
    let id = |deliveries: Vec<Delivery>| deliveries.last().unwrap().webhook_id;
    assert_eq!(id(w.deliveries(&all).await), id(w.deliveries(&blues).await));

    // With no endpoint to reach, nothing is written.
    for endpoint in [&all, &late] {
        w.store
            .delete_webhook(endpoint.id, &system())
            .await
            .unwrap();
    }
    w.alert(EventType::AuditWriteFailed, &[green]).await;
    assert_eq!(types(&greens).await, [EventType::AuditWriteFailed]);
    w.alert(EventType::AuditWriteFailed, &[]).await;
    assert_eq!(w.count("webhook_outbox").await, 4);
}

/// An alert is part of what it tells of: undone with it.
#[tokio::test]
async fn an_alert_goes_with_its_transaction() {
    let w = world().await;
    let all = w.add(new("all")).await;
    let mut tx = w.store.pool().begin().await.unwrap();
    enqueue(&mut tx, &alert(EventType::BudgetExhausted, &[]))
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert!(w.deliveries(&all).await.is_empty());
    assert_eq!(w.count("webhook_outbox").await, 0);
}

/// Charges `spend` and alerts in one transaction, as a charge does.
async fn charge(store: Store) -> Result<(), StoreError> {
    let mut tx = store.pool().begin().await?;
    sqlx::query("insert into model_call_ids (request_id, occurred_at) values ('call', now())")
        .execute(&mut *tx)
        .await?;
    enqueue(&mut tx, &alert(EventType::BudgetExhausted, &[])).await?;
    tx.commit().await?;
    Ok(())
}

#[tokio::test]
async fn an_endpoint_deleted_during_a_charge_doesnt_fail_it() {
    let w = world().await;
    let gone = w.add(new("gone")).await;
    let mut deleting = w.store.pool().begin().await.unwrap();
    sqlx::query("delete from webhook_endpoints where id = $1")
        .bind(gone.id)
        .execute(&mut *deleting)
        .await
        .unwrap();
    let charging = waits(&w.store, charge((*w.store).clone())).await;
    deleting.commit().await.unwrap();
    charging.await.unwrap().unwrap();
    assert_eq!(w.count("model_call_ids").await, 1, "it was charged");
    assert_eq!(w.count("webhook_outbox").await, 0);

    // The other way round: the deletion waits, and takes the delivery along.
    let kept = w.add(new("kept")).await;
    let mut charging = w.store.pool().begin().await.unwrap();
    enqueue(&mut charging, &alert(EventType::BudgetExhausted, &[]))
        .await
        .unwrap();
    let store = (*w.store).clone();
    let deleting = waits(&w.store, async move {
        store.delete_webhook(kept.id, &system()).await
    })
    .await;
    charging.commit().await.unwrap();
    deleting.await.unwrap().unwrap();
    assert_eq!(w.count("webhook_deliveries").await, 0);
}

#[tokio::test]
async fn an_endpoint_disabled_during_a_charge_gets_nothing() {
    let w = world().await;
    let paused = w.add(new("paused")).await;
    let mut disabling = w.store.pool().begin().await.unwrap();
    sqlx::query(
        "update webhook_endpoints set disabled_at = now(), disabled_reason = 'admin' \
         where id = $1",
    )
    .bind(paused.id)
    .execute(&mut *disabling)
    .await
    .unwrap();
    let charging = waits(&w.store, charge((*w.store).clone())).await;
    disabling.commit().await.unwrap();
    charging.await.unwrap().unwrap();
    assert!(w.deliveries(&paused).await.is_empty());

    // The other way round: disabling waits, and cancels the delivery.
    w.disable(&paused, false).await;
    let mut charging = w.store.pool().begin().await.unwrap();
    enqueue(&mut charging, &alert(EventType::BudgetExhausted, &[]))
        .await
        .unwrap();
    let (store, sb, id) = ((*w.store).clone(), w.sb.clone(), paused.id);
    let disabling = waits(&w.store, async move {
        let patch = WebhookPatch {
            disabled: Some(true),
            ..WebhookPatch::default()
        };
        store.update_webhook(&sb, id, patch, &system()).await
    })
    .await;
    charging.commit().await.unwrap();
    disabling.await.unwrap().unwrap();
    let delivery = w.one_delivery(&paused).await;
    assert_eq!(delivery.state, DeliveryState::Cancelled);
}

#[tokio::test]
async fn the_oldest_due_delivery_goes_first_and_one_at_a_time() {
    let w = world().await;
    let (a, b) = (w.add(new("a")).await, w.add(new("b")).await);
    let first = w.store.enqueue_test(a.id).await.unwrap();
    let second = w.store.enqueue_test(a.id).await.unwrap();
    let third = w.store.enqueue_test(b.id).await.unwrap();
    let now = w.now().await;
    // `a` waits longest, but has one delivery sent at a time.
    let one = w.claim(now).await;
    let other = w.claim(now).await;
    assert_eq!((one.delivery, other.delivery), (first, third));
    assert_eq!((one.attempt, other.attempt), (1, 1));
    w.nothing_due(now).await;
    w.finish(&one, answered(204, None), now).await;
    assert_eq!(w.claim(now).await.delivery, second);
    // One that failed waits for its time, and no longer.
    let at = now + Duration::seconds(5);
    w.finish(&other, answered(500, Some(at)), now).await;
    w.nothing_due(at - Duration::MICROSECOND).await;
    let again = w.claim(at).await;
    assert_eq!((again.delivery, again.attempt), (third, 2));
}

/// Two replicas that look at the same moment: the second doesn't wait for the
/// first, so it can't take the same delivery after it.
#[tokio::test]
async fn an_endpoint_being_claimed_is_passed_over() {
    let w = world().await;
    let endpoint = w.add(new("ops")).await;
    let delivery = w.store.enqueue_test(endpoint.id).await.unwrap();
    let now = w.now().await;
    let mut claiming = w.store.pool().begin().await.unwrap();
    sqlx::query("select 1 from webhook_endpoints for update")
        .execute(&mut *claiming)
        .await
        .unwrap();
    let limit = std::time::Duration::from_secs(5);
    let looked = tokio::time::timeout(limit, w.nothing_due(now)).await;
    looked.expect("it waits for the other claim");
    claiming.rollback().await.unwrap();
    assert_eq!(w.claim(now).await.delivery, delivery);
}

#[tokio::test]
async fn a_lease_left_behind_is_taken_after_60_seconds() {
    let w = world().await;
    let endpoint = w.add(new("a")).await;
    w.store.enqueue_test(endpoint.id).await.unwrap();
    let now = w.now().await;
    let lost = w.claim(now).await;
    let ends = now + Duration::seconds(60);
    w.nothing_due(ends - Duration::MICROSECOND).await;
    let taken = w.claim(ends).await;
    assert_eq!((lost.delivery, lost.attempt), (taken.delivery, 1));
    assert_eq!(taken.attempt, 2);
    assert_eq!(lost.webhook_id, taken.webhook_id);

    // The first one's result comes in after all: the lease is another's.
    w.finish(&lost, answered(500, None), ends).await;
    let delivery = w.one_delivery(&endpoint).await;
    assert_eq!(delivery.state, DeliveryState::Pending);
    assert!(delivery.log.is_empty(), "{delivery:?}");
    w.nothing_due(ends).await;
    w.finish(&taken, answered(200, None), ends).await;
    let delivery = w.one_delivery(&endpoint).await;
    assert_eq!(delivery.state, DeliveryState::Delivered);
    assert_eq!((delivery.attempts, delivery.log.len()), (2, 1));
    assert_eq!(delivery.log[0].status, Some(200));
    assert_eq!(delivery.log[0].duration_ms, 12);
    assert!(delivery.finished_at.is_some() && delivery.next_attempt_at.is_none());
}

#[tokio::test]
async fn a_lost_eighth_attempt_ends_the_delivery() {
    let w = world().await;
    let endpoint = w.add(new("a")).await;
    w.store.enqueue_test(endpoint.id).await.unwrap();
    let after = w.store.enqueue_test(endpoint.id).await.unwrap();
    let mut now = w.now().await;
    for attempt in 1..=MAX_ATTEMPTS {
        let claim = w.claim(now).await;
        assert_eq!(claim.attempt, attempt);
        if attempt < MAX_ATTEMPTS {
            // Due at once, so that it stays before the other one.
            let long_ago = Some(now - Duration::DAY);
            w.finish(&claim, answered(500, long_ago), now).await;
        }
    }
    // The eighth was never heard of again. The next is claimed at once.
    now += Duration::seconds(60);
    let next = w.claim(now).await;
    assert_eq!((next.delivery, next.attempt), (after, 1));
    let all = w.deliveries(&endpoint).await;
    let lost = &all[1];
    assert_eq!(lost.state, DeliveryState::Failed);
    assert_eq!((lost.attempts, lost.log.len()), (MAX_ATTEMPTS, 7));
    assert!(lost.finished_at.is_some());
    let endpoint = w.store.webhook(endpoint.id).await.unwrap();
    assert_eq!(endpoint.disabled_at, None, "the endpoint stays on");
}

#[tokio::test]
async fn a_late_result_undoes_no_redelivery() {
    let w = world().await;
    let endpoint = w.add(new("a")).await;
    let delivery = w.store.enqueue_test(endpoint.id).await.unwrap();
    let now = w.now().await;
    let sent = w.claim(now).await;
    // Asked for while the first attempt is under way.
    w.store.redeliver(endpoint.id, delivery).await.unwrap();
    w.finish(&sent, answered(200, None), now).await;
    let seen = w.one_delivery(&endpoint).await;
    assert_eq!((seen.state, seen.attempts), (DeliveryState::Pending, 0));
    assert_eq!(seen.log.len(), 1, "the attempt is in the log");
    let now = w.now().await;
    let again = w.claim(now).await;
    assert_eq!((again.delivery, again.attempt), (delivery, 1));
    assert_eq!(again.webhook_id, sent.webhook_id);

    // Nor does it undo a pause: what was cancelled stays so.
    w.disable(&endpoint, true).await;
    w.finish(&again, answered(200, None), now).await;
    let seen = w.one_delivery(&endpoint).await;
    assert_eq!(seen.state, DeliveryState::Cancelled);
    assert_eq!(seen.log.len(), 2);
}

/// Only the attempt that has the count decides: one before it changes
/// nothing, even while it still has the lease.
#[tokio::test]
async fn a_result_of_another_attempt_changes_no_delivery() {
    let w = world().await;
    let endpoint = w.add(new("a")).await;
    w.store.enqueue_test(endpoint.id).await.unwrap();
    let now = w.now().await;
    let sent = w.claim(now).await;
    sqlx::query("update webhook_deliveries set attempts = 3")
        .execute(w.store.pool())
        .await
        .unwrap();
    w.finish(&sent, answered(200, None), now).await;
    let seen = w.one_delivery(&endpoint).await;
    assert_eq!((seen.state, seen.attempts), (DeliveryState::Pending, 3));
}

#[tokio::test]
async fn a_410_ends_everything_that_waits_there() {
    let w = world().await;
    let (endpoint, other) = (w.add(new("a")).await, w.add(new("b")).await);
    let first = w.store.enqueue_test(endpoint.id).await.unwrap();
    w.store.enqueue_test(endpoint.id).await.unwrap();
    w.store.enqueue_test(other.id).await.unwrap();
    let now = w.now().await;
    let sent = w.claim(now).await;
    assert_eq!(sent.delivery, first);
    let later = Some(now + Duration::MINUTE);
    w.finish(&sent, answered(410, later), now).await;
    let seen = w.store.webhook(endpoint.id).await.unwrap();
    assert_eq!(seen.disabled_reason, Some(DisabledReason::Gone));
    assert!(seen.disabled_at.is_some());
    let states: Vec<_> = w.deliveries(&endpoint).await;
    assert_eq!(
        (states[1].state, states[0].state),
        (DeliveryState::Failed, DeliveryState::Cancelled)
    );
    let waiting = w.one_delivery(&other).await;
    assert_eq!(waiting.state, DeliveryState::Pending);
    assert_eq!(of(w.store.pool(), "webhook.disabled").await.len(), 1);

    // Enabling it brings none back.
    w.disable(&endpoint, false).await;
    let claimed = w.claim(now + Duration::DAY).await;
    assert_eq!(claimed.endpoint, other.id);
    w.nothing_due(now + Duration::DAY).await;
}

#[tokio::test]
async fn an_environments_endpoints_go_with_it() {
    let w = world().await;
    let blue = w.environment("blue").await;
    w.environment("red").await;
    let of_env = |name: &str, environment: &str| NewWebhook {
        environment: Some(env(environment)),
        ..new(name)
    };
    let one = w.add(of_env("one", "blue")).await;
    let two = w.add(of_env("two", "blue")).await;
    let red = w.add(of_env("red", "red")).await;
    let install = w.add(new("install")).await;
    w.alert(EventType::BudgetExhausted, &[blue]).await;

    w.store
        .delete_environment(&env("blue"), &system())
        .await
        .unwrap();
    let mut left: Vec<_> = w.store.list_webhooks().await.unwrap();
    left.sort_by(|a, b| a.name.cmp(&b.name));
    let left: Vec<_> = left.iter().map(|e| e.id).collect();
    assert_eq!(left, [install.id, red.id]);
    assert_eq!(w.count("webhook_deliveries").await, 1);

    let records = of(w.store.pool(), "webhook.deleted").await;
    let mut names: Vec<_> = records.iter().filter_map(|r| r.target_id.clone()).collect();
    names.sort();
    let mut expected = [one.id.to_string(), two.id.to_string()];
    expected.sort();
    assert_eq!(names, expected);
    for record in &records {
        assert_eq!(record.reason.as_deref(), Some("no_environment"));
        assert_eq!(record.environment_name.as_deref(), Some("blue"));
        assert_eq!(record.before.as_ref().unwrap()["environment"], "blue");
    }

    // None is made for an environment that isn't there.
    let made = NewWebhook {
        environment: Some(env("blue")),
        ..new("no environment")
    };
    let refused = w
        .store
        .create_webhook(&w.sb, made, w.admin, &system())
        .await;
    let Err(StoreError::Validation(fields)) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(fields[0].field, "environment");
}

#[tokio::test]
async fn what_belongs_to_another_endpoint_isnt_found() {
    let w = world().await;
    let (a, b) = (w.add(new("a")).await, w.add(new("b")).await);
    let delivery = w.store.enqueue_test(a.id).await.unwrap();
    for (endpoint, delivery) in [
        (b.id, delivery),
        (a.id, Uuid::nil()),
        (Uuid::nil(), delivery),
    ] {
        let asked = w.store.redeliver(endpoint, delivery).await;
        assert!(matches!(asked, Err(StoreError::NotFound)), "{asked:?}");
    }
    let nobody = Uuid::nil();
    let nothing: [Result<(), StoreError>; 5] = [
        w.store.enqueue_test(nobody).await.map(drop),
        w.store.webhook(nobody).await.map(drop),
        w.store.delete_webhook(nobody, &system()).await,
        w.store.webhook_deliveries(nobody, None, 50).await.map(drop),
        w.store
            .rotate_webhook_secret(&w.sb, nobody, &system())
            .await
            .map(drop),
    ];
    for answer in nothing {
        assert!(matches!(answer, Err(StoreError::NotFound)), "{answer:?}");
    }
}

#[tokio::test]
async fn the_log_is_read_newest_first_by_page() {
    let w = world().await;
    let endpoint = w.add(new("a")).await;
    let mut made = Vec::new();
    for _ in 0..5 {
        made.push(w.store.enqueue_test(endpoint.id).await.unwrap());
    }
    made.reverse();
    let page = async |before, limit| -> Vec<Uuid> {
        let page = w.store.webhook_deliveries(endpoint.id, before, limit).await;
        page.unwrap().iter().map(|d| d.id).collect()
    };
    assert_eq!(page(None, 2).await, made[..2]);
    assert_eq!(page(Some(made[1]), 2).await, made[2..4]);
    assert_eq!(page(Some(made[3]), 2).await, made[4..]);
    assert!(page(Some(made[4]), 2).await.is_empty());
}

/// What holds the URL or a secret says nothing of it when printed.
#[tokio::test]
async fn nothing_prints_a_url_or_a_secret() {
    let w = world().await;
    let mut asked = new("a");
    asked.url = Url::parse("https://hooks.example.com/pathmarker?q=querymarker").unwrap();
    let mut shown = format!("{asked:?}");
    let patch = WebhookPatch {
        url: Some(asked.url.clone()),
        ..WebhookPatch::default()
    };
    shown += &format!("{patch:?}");
    let (made, secret) = w
        .store
        .create_webhook(&w.sb, asked, w.admin, &system())
        .await
        .unwrap();
    shown += &format!("{made:?}{secret:?}");
    w.store.enqueue_test(made.id).await.unwrap();
    let claim = w.claim(w.now().await).await;
    let target = claim.open(&w.sb).unwrap();
    assert_eq!(target.url.query(), Some("q=querymarker"));
    assert_eq!(target.secrets, std::slice::from_ref(&secret));
    shown += &format!("{claim:?}{target:?}");
    let secret = secret.text();
    let bare = secret.expose().strip_prefix("whsec_").unwrap();
    assert_eq!(
        SigningSecret::parse(secret.expose()).unwrap().key().len(),
        32
    );
    for marker in ["pathmarker", "querymarker", bare] {
        assert!(!shown.contains(marker), "{shown}");
    }
    assert!(shown.contains("hooks.example.com"), "{shown}");
}

/// Task 15's: thresholds of a budget are 1 to 100, and none is null.
#[tokio::test]
async fn thresholds_are_percentages() {
    let w = world().await;
    let set = async |thresholds: &str| {
        let sql = format!(
            "insert into budgets (name, scope, environment_id, limit_micro_usd, window_kind, \
             calendar, thresholds) \
             select 'b', 'environment', id, 1, 'month', true, '{thresholds}' from environments"
        );
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(w.store.pool())
            .await
    };
    w.environment("blue").await;
    for good in ["{}", "{1}", "{100}", "{50,80,100}"] {
        set(good).await.unwrap();
    }
    for bad in ["{0}", "{101}", "{-1}", "{50,null}", "{null}"] {
        assert!(set(bad).await.is_err(), "{bad}");
    }
}
