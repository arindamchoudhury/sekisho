//! How long a person's key lasts (D405, D406).

mod common;

use std::borrow::Cow;
use std::time::Duration as StdDuration;

use sekisho_core::audit::AuditContext;
use sekisho_core::keys::EnvKeyId;
use sekisho_core::names::{AgentName, EnvName, GroupName};
use sekisho_store::{ChangeKind, EnvKey, EnvironmentSpec, FieldError, StoreError};
use sekisho_testkit::TestStore;
use sekisho_testkit::audit::of;
use serde_json::json;
use time::{Duration, OffsetDateTime};
use tokio_stream::StreamExt;
use uuid::Uuid;

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn system() -> AuditContext {
    AuditContext::system()
}

fn days(n: i64) -> Option<OffsetDateTime> {
    Some(now() + Duration::days(n))
}

struct World {
    store: TestStore,
    ada: Uuid,
    team: EnvName,
}

async fn world() -> World {
    let (store, _) = common::store().await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let team = EnvName::parse("team").unwrap();
    store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into(), "bots".into()],
                ..EnvironmentSpec::new(team.clone())
            },
            ada,
            &system(),
        )
        .await
        .unwrap();
    World { store, ada, team }
}

impl World {
    async fn try_key(
        &self,
        name: &str,
        expires_at: Option<OffsetDateTime>,
    ) -> Result<EnvKey, StoreError> {
        self.store
            .create_key(&self.team, self.ada, name, expires_at, &system())
            .await
            .map(|(key, _)| key)
    }

    async fn key(&self, name: &str, expires_at: Option<OffsetDateTime>) -> EnvKey {
        self.try_key(name, expires_at).await.unwrap()
    }

    async fn limit(&self, days: Option<i64>) -> u64 {
        self.store
            .set_max_key_life_days(days, now(), &system())
            .await
            .unwrap()
    }

    async fn end(&self, id: &EnvKeyId) -> Option<OffsetDateTime> {
        let (key, _) = self.store.find_key(id).await.unwrap().unwrap();
        key.expires_at
    }
}

/// The one field `made` is refused for, and why.
fn refusal(made: Result<EnvKey, StoreError>) -> (String, String) {
    match made {
        Err(StoreError::Validation(mut fields)) if fields.len() == 1 => {
            let FieldError { field, message, .. } = fields.remove(0);
            (field, message)
        }
        other => panic!("expected one refused field, got {other:?}"),
    }
}

/// `end` is `n` days from now, give or take a minute.
fn assert_in_days(end: Option<OffsetDateTime>, n: i64) {
    let end = end.expect("an end");
    let off = (end - now() - Duration::days(n)).abs();
    assert!(off < Duration::minutes(1), "{end} isn't {n} days away");
}

#[tokio::test]
async fn a_persons_key_lasts_365_days_at_most_by_default() {
    let w = world().await;
    assert_eq!(w.store.max_key_life_days().await.unwrap(), Some(365));
    for (name, expires_at) in [("no-end", None), ("later", days(366))] {
        let (field, message) = refusal(w.try_key(name, expires_at).await);
        assert_eq!(field, "expires_at", "{name}");
        assert!(message.contains("365 days"), "{name}: {message}");
    }
    assert!(w.store.list_keys(&w.team).await.unwrap().is_empty());
    assert_in_days(w.key("whole", days(365)).await.expires_at, 365);
}

#[tokio::test]
async fn an_end_just_past_the_limit_becomes_the_limit() {
    let w = world().await;
    w.limit(Some(30)).await;
    let past = |minutes| Some(now() + Duration::days(30) + Duration::minutes(minutes));
    let before = now();
    let end = w.key("clock-ahead", past(4)).await.expires_at.unwrap();
    assert!(end >= before + Duration::days(30) - Duration::seconds(1));
    assert!(end <= now() + Duration::days(30), "{end}");
    assert_eq!(refusal(w.try_key("later", past(6)).await).0, "expires_at");
}

#[tokio::test]
async fn an_admin_sets_or_lifts_the_limit() {
    let w = world().await;
    w.limit(Some(30)).await;
    assert_eq!(w.store.max_key_life_days().await.unwrap(), Some(30));
    let (_, message) = refusal(w.try_key("month", days(31)).await);
    assert!(message.contains("30 days"), "{message}");
    w.limit(Some(1)).await;
    let (_, message) = refusal(w.try_key("day", None).await);
    assert!(message.contains("1 day "), "{message}");

    w.limit(None).await;
    assert_eq!(w.store.max_key_life_days().await.unwrap(), None);
    assert_eq!(w.key("for-ever", None).await.expires_at, None);
    assert_in_days(w.key("ten-years", days(3650)).await.expires_at, 3650);

    for refused in [0, 366, -1, i64::MAX] {
        let answer = w
            .store
            .set_max_key_life_days(Some(refused), now(), &system())
            .await;
        let Err(StoreError::Validation(fields)) = answer else {
            panic!("{refused}: {answer:?}");
        };
        assert_eq!(fields[0].field, "max_life_days");
    }
    assert_eq!(w.store.max_key_life_days().await.unwrap(), None);
}

#[tokio::test]
async fn a_lower_limit_shortens_the_keys_people_have() {
    let w = world().await;
    w.limit(None).await;
    let never = w.key("never", None).await;
    let later = w.key("later", days(200)).await;
    let sooner = w.key("sooner", days(10)).await;
    let suspended = w.key("suspended", None).await;
    w.store
        .set_suspended(&suspended.id, true, &system())
        .await
        .unwrap();
    let revoked = w.key("revoked", None).await;
    w.store.revoke_key(&revoked.id, &system()).await.unwrap();
    // An agent's key has its own 90 days.
    let bot = AgentName::parse("bot").unwrap();
    let agent = w
        .store
        .create_agent(&bot, "", w.ada, &system())
        .await
        .unwrap();
    let bots = GroupName::parse("bots").unwrap();
    w.store.create_group(&bots, &system()).await.unwrap();
    w.store
        .add_member(&bots, &agent.id, &system())
        .await
        .unwrap();
    let ends = now() + Duration::days(80);
    let agents_key = async |name: &str| {
        w.store
            .create_agent_key(&bot, &w.team, w.ada, name, ends, &system())
            .await
            .unwrap()
            .0
    };
    let agents = agents_key("agents").await;

    let mut changes = w.store.listen().await.unwrap();
    assert_eq!(w.limit(Some(30)).await, 3);
    let heard = tokio::time::timeout(StdDuration::from_secs(5), changes.next()).await;
    assert_eq!(heard.unwrap(), Some(ChangeKind::Keys));

    for key in [&never, &later, &suspended] {
        assert_in_days(w.end(&key.id).await, 30);
    }
    assert_eq!(w.end(&sooner.id).await, sooner.expires_at);
    assert_eq!(w.end(&revoked.id).await, None);
    assert_eq!(w.end(&agents.id).await, agents.expires_at);
    assert_in_days(agents_key("another").await.expires_at, 80);

    // Raising or lifting it gives no end back.
    for higher in [Some(300), None] {
        assert_eq!(w.limit(higher).await, 0);
        assert_in_days(w.end(&never.id).await, 30);
    }
}

#[tokio::test]
async fn a_new_limit_is_recorded_with_the_keys_it_shortened() {
    let w = world().await;
    w.limit(None).await;
    w.key("never", None).await;
    w.limit(Some(30)).await;
    // The same again changes and records nothing.
    assert_eq!(w.limit(Some(30)).await, 0);
    let rows = of(w.store.pool(), "setting.changed").await;
    let states: Vec<_> = rows
        .iter()
        .map(|r| (r.before.clone().unwrap(), r.after.clone().unwrap()))
        .collect();
    let limit = |days: Option<i64>| json!({ "max_life_days": days });
    assert_eq!(
        states,
        [
            (limit(Some(365)), limit(None)),
            (limit(None), limit(Some(30)))
        ]
    );
    assert_eq!(rows[1].target_kind.as_deref(), Some("setting"));
    assert_eq!(rows[1].target_name.as_deref(), Some("key_max_life_days"));
    assert_eq!(rows[1].detail(), json!({ "keys_shortened": 1 }));
}

/// During an upgrade, a replica of the version before may make a key with no
/// end after the migration ran.
#[tokio::test]
async fn setting_the_same_limit_again_shortens_keys_past_it() {
    let w = world().await;
    let key = w.key("old-replica", days(30)).await;
    sqlx::query("update env_keys set expires_at = null")
        .execute(w.store.pool())
        .await
        .unwrap();
    assert_eq!(w.limit(Some(365)).await, 1);
    assert_in_days(w.end(&key.id).await, 365);
    let rows = of(w.store.pool(), "setting.changed").await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].detail(), json!({ "keys_shortened": 1 }));
}

#[tokio::test]
async fn no_key_slips_past_a_limit_set_meanwhile() {
    let w = world().await;
    w.limit(None).await;
    let mut making = Vec::new();
    for i in 0..24 {
        let (store, team, ada) = (w.store.clone(), w.team.clone(), w.ada);
        making.push(tokio::spawn(async move {
            store
                .create_key(&team, ada, &format!("k{i}"), None, &system())
                .await
        }));
    }
    w.limit(Some(30)).await;
    for made in making {
        match made.await.unwrap() {
            Ok(_) | Err(StoreError::Validation(_)) => {}
            Err(other) => panic!("{other:?}"),
        }
    }
    for key in w.store.list_keys(&w.team).await.unwrap() {
        assert_in_days(key.expires_at, 30);
    }
}

/// Waits until something in this test's database waits for a lock.
async fn something_waits(pool: &sqlx::PgPool) {
    for _ in 0..500 {
        let waits: bool = sqlx::query_scalar(
            "select exists (select 1 from pg_stat_activity \
             where datname = current_database() and wait_event_type = 'Lock')",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        if waits {
            return;
        }
        tokio::time::sleep(StdDuration::from_millis(10)).await;
    }
    panic!("nothing waited for a lock");
}

/// The two sides of `no_key_slips_past_a_limit_set_meanwhile`, one at a time:
/// a new limit waits for the keys being made, and a new key for the limit
/// being set.
#[tokio::test]
async fn a_new_limit_and_a_new_key_wait_for_each_other() {
    let w = world().await;
    let held = async |lock: &'static str| {
        let mut tx = w.store.pool().begin().await.unwrap();
        sqlx::query(lock)
            .bind(0x5e4b_a0d3_i64)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx
    };

    let making = held("select pg_advisory_xact_lock_shared($1)").await;
    let limiting = async {
        something_waits(w.store.pool()).await;
        making.commit().await.unwrap();
    };
    tokio::join!(w.limit(Some(30)), limiting);

    let setting = held("select pg_advisory_xact_lock($1)").await;
    let set = async {
        something_waits(w.store.pool()).await;
        setting.commit().await.unwrap();
    };
    tokio::join!(w.key("mine", days(30)), set);
}

/// Deleting an environment locks its keys in the order of their ids. A new
/// limit that took them in another order could hold one the deletion waits
/// for while it waits for one the deletion holds.
#[tokio::test]
async fn a_new_limit_takes_the_keys_in_the_order_of_their_ids() {
    let w = world().await;
    let mut ids = [
        w.key("one", days(300)).await.id,
        w.key("two", days(300)).await.id,
    ];
    ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    let [first, second] = ids;
    // Now the first is stored after the second.
    sqlx::query("update env_keys set name = 'moved' where id = $1")
        .bind(first.as_str())
        .execute(w.store.pool())
        .await
        .unwrap();

    let mut deleting = w.store.pool().begin().await.unwrap();
    let lock = "select id from env_keys where id = $1 for update nowait";
    sqlx::query(lock)
        .bind(first.as_str())
        .execute(&mut *deleting)
        .await
        .unwrap();
    let then_the_second = async {
        something_waits(w.store.pool()).await;
        let locked = sqlx::query(lock)
            .bind(second.as_str())
            .execute(&mut *deleting)
            .await;
        deleting.rollback().await.unwrap();
        locked
    };
    let (shortened, locked) = tokio::join!(w.limit(Some(30)), then_the_second);
    locked.expect("the limit holds no key while it waits for the first");
    assert_eq!(shortened, 2);
}

/// A key made when nothing limited it gets a year's notice at the upgrade.
#[tokio::test]
async fn the_upgrade_shortens_the_keys_people_have() {
    let (whole, _) = common::store_on_own_server().await;
    sqlx::query("create database before")
        .execute(whole.pool())
        .await
        .unwrap();
    let options = whole.pool().connect_options().as_ref().clone();
    let pool = sqlx::PgPool::connect_with(options.database("before"))
        .await
        .unwrap();
    let mut before = sqlx::migrate!("./migrations");
    before.migrations = Cow::Owned(
        before
            .migrations
            .iter()
            .filter(|m| m.version <= 34)
            .cloned()
            .collect(),
    );
    before.run(&pool).await.unwrap();
    for sql in [
        "insert into environments (name) values ('team')",
        "insert into users (email, name) values ('ada@example.com', 'Ada')",
        "insert into env_keys (id, environment_id, owner_id, name, secret_sha256, expires_at, \
         revoked_at) \
         select v.id, e.id, u.id, v.id, sha256(v.id::bytea), v.ends, v.revoked \
         from environments e, users u, (values \
           ('abcdefghijk2', null::timestamptz, null::timestamptz), \
           ('abcdefghijk3', now() + interval '900 days', null), \
           ('abcdefghijk4', now() + interval '10 days', null), \
           ('abcdefghijk5', null, now())) as v (id, ends, revoked)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    let ends: Vec<Option<OffsetDateTime>> =
        sqlx::query_scalar("select expires_at from env_keys order by id")
            .fetch_all(&pool)
            .await
            .unwrap();
    for (end, n) in ends.iter().zip([365, 365, 10]) {
        assert_in_days(*end, n);
    }
    assert_eq!(ends[3], None, "a revoked key is left as it was");
    pool.close().await;
}
