//! Keys without access for 7 days are revoked for good (D408, D409).

mod common;

use std::time::Duration as StdDuration;

use sekisho_core::agents::{AgentLevel, Subject};
use sekisho_core::audit::AuditContext;
use sekisho_core::keys::EnvKeyId;
use sekisho_core::names::{AgentName, EnvName, GroupName};
use sekisho_store::{ChangeKind, EnvironmentSpec, KeysWithoutAccess};
use sekisho_testkit::TestStore;
use sekisho_testkit::audit::of;
use sekisho_testkit::keys::in_a_month;
use time::{Duration, OffsetDateTime};
use tokio_stream::StreamExt;
use uuid::Uuid;

fn system() -> AuditContext {
    AuditContext::system()
}

fn swept(noted: u64, revoked: u64) -> KeysWithoutAccess {
    KeysWithoutAccess { noted, revoked }
}

struct World {
    store: TestStore,
    start: OffsetDateTime,
    /// May use `team`, and holds Run on `bot`.
    ada: Uuid,
    bot: AgentName,
    team: EnvName,
    /// Ada's own key.
    mine: EnvKeyId,
    /// `bot`'s key, which Ada made.
    bots: EnvKeyId,
}

async fn world() -> World {
    let (store, _) = common::store().await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let bot = AgentName::parse("bot").unwrap();
    let agent = store.create_agent(&bot, "", ada, &system()).await.unwrap();
    let group = GroupName::parse("bots").unwrap();
    store.create_group(&group, &system()).await.unwrap();
    store
        .add_member(&group, &agent.id, &system())
        .await
        .unwrap();
    let team = EnvName::parse("team").unwrap();
    open_to(&store, &team, ada, &["github/eng", "bots"]).await;
    let run = Subject::User(ada);
    store
        .grant_access(&bot, AgentLevel::Run, &run, ada, &system())
        .await
        .unwrap();
    let (mine, _) = store
        .create_key(&team, ada, "mine", in_a_month(), &system())
        .await
        .unwrap();
    let ends = in_a_month().unwrap();
    let (bots, _) = store
        .create_agent_key(&bot, &team, ada, "bots", ends, &system())
        .await
        .unwrap();
    World {
        store,
        start: OffsetDateTime::now_utc(),
        ada,
        bot,
        team,
        mine: mine.id,
        bots: bots.id,
    }
}

async fn open_to(store: &TestStore, team: &EnvName, by: Uuid, groups: &[&str]) {
    let spec = EnvironmentSpec {
        access_groups: groups.iter().map(|g| (*g).to_owned()).collect(),
        ..EnvironmentSpec::new(team.clone())
    };
    store.upsert_environment(spec, by, &system()).await.unwrap();
}

impl World {
    async fn open_to(&self, groups: &[&str]) {
        open_to(&self.store, &self.team, self.ada, groups).await;
    }

    /// Gives Ada Run on the agent, or takes it away.
    async fn run(&self, on: bool) {
        let (ada, run) = (Subject::User(self.ada), AgentLevel::Run);
        let done = if on {
            self.store
                .grant_access(&self.bot, run, &ada, self.ada, &system())
                .await
        } else {
            self.store
                .revoke_access(&self.bot, run, &ada, &system())
                .await
        };
        done.unwrap();
    }

    /// The check, as it runs `hours` after the start.
    async fn sweep(&self, hours: i64) -> KeysWithoutAccess {
        self.sweep_with(hours, &[]).await
    }

    async fn sweep_with(&self, hours: i64, admin_groups: &[String]) -> KeysWithoutAccess {
        self.store
            .revoke_keys_without_access(
                self.start + Duration::hours(hours),
                admin_groups,
                &system(),
            )
            .await
            .unwrap()
    }

    async fn revoked(&self, id: &EnvKeyId) -> bool {
        let (key, _) = self.store.find_key(id).await.unwrap().unwrap();
        key.revoked_at.is_some()
    }
}

const WEEK: i64 = 7 * 24;

#[tokio::test]
async fn an_agents_key_ends_for_good_a_week_after_its_maker_lost_run() {
    let w = world().await;
    assert_eq!(w.sweep(0).await, swept(0, 0), "both keys work");
    w.run(false).await;
    assert_eq!(w.sweep(1).await, swept(1, 0));
    assert_eq!(w.sweep(WEEK).await, swept(0, 0), "an hour short of a week");
    assert!(!w.revoked(&w.bots).await);

    let mut changes = w.store.listen().await.unwrap();
    assert_eq!(w.sweep(WEEK + 1).await, swept(0, 1));
    assert!(w.revoked(&w.bots).await);
    assert!(!w.revoked(&w.mine).await, "Ada's own key has access");
    let heard = tokio::time::timeout(StdDuration::from_secs(5), changes.next()).await;
    assert_eq!(heard.unwrap(), Some(ChangeKind::Keys));

    let rows = of(w.store.pool(), "agent_key.revoked").await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].reason.as_deref(), Some("no_access"));
    assert_eq!(rows[0].target_name.as_deref(), Some("bot"));
    assert_eq!(rows[0].detail()["key_id"], w.bots.as_str());

    // What #70 is about: Run back doesn't bring the key back.
    w.run(true).await;
    assert_eq!(w.sweep(WEEK + 2).await, swept(0, 0));
    assert!(w.revoked(&w.bots).await);
}

#[tokio::test]
async fn a_persons_key_ends_for_good_a_week_after_they_lost_access() {
    let w = world().await;
    w.open_to(&["bots"]).await;
    // The agent's key needs Ada to have access too.
    assert_eq!(w.sweep(0).await, swept(2, 0));
    assert_eq!(w.sweep(WEEK).await, swept(0, 2));
    assert!(w.revoked(&w.mine).await);
    let rows = of(w.store.pool(), "key.revoked").await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].reason.as_deref(), Some("no_access"));
    assert_eq!(rows[0].target_name.as_deref(), Some("ada@example.com"));
}

#[tokio::test]
async fn access_that_comes_back_starts_the_week_again() {
    let w = world().await;
    w.run(false).await;
    assert_eq!(w.sweep(0).await, swept(1, 0));
    w.run(true).await;
    assert_eq!(w.sweep(WEEK - 1).await, swept(0, 0));
    w.run(false).await;
    assert_eq!(w.sweep(WEEK).await, swept(1, 0), "a new week");
    assert_eq!(w.sweep(2 * WEEK - 1).await, swept(0, 0));
    assert_eq!(w.sweep(2 * WEEK).await, swept(0, 1));
}

/// Otherwise suspending a key would keep its old secret for a later day.
#[tokio::test]
async fn suspending_a_key_doesnt_stop_the_week() {
    let w = world().await;
    w.store
        .set_suspended(&w.bots, true, &system())
        .await
        .unwrap();
    assert_eq!(w.sweep(0).await, swept(0, 0), "suspended, with access");
    w.run(false).await;
    assert_eq!(w.sweep(1).await, swept(1, 0));
    assert_eq!(w.sweep(WEEK + 1).await, swept(0, 1));
    assert!(w.revoked(&w.bots).await);
}

#[tokio::test]
async fn a_disabled_agent_or_person_counts() {
    let w = world().await;
    w.store
        .set_agent_disabled(&w.bot, true, &system())
        .await
        .unwrap();
    assert_eq!(w.sweep(0).await, swept(1, 0), "the agent's key");
    w.store
        .set_disabled(&w.ada, true, w.start, &system())
        .await
        .unwrap();
    assert_eq!(w.sweep(1).await, swept(1, 0), "Ada's own key");
    assert_eq!(w.sweep(WEEK).await, swept(0, 1));
    assert_eq!(w.sweep(WEEK + 1).await, swept(0, 1));
}

#[tokio::test]
async fn a_person_the_identity_provider_refused_counts() {
    let w = world().await;
    sqlx::query("update users set idp_refused_at = now() where id = $1")
        .bind(w.ada)
        .execute(w.store.pool())
        .await
        .unwrap();
    assert_eq!(w.sweep(0).await, swept(2, 0), "Ada's key and the agent's");
    assert_eq!(w.sweep(WEEK).await, swept(0, 2));
}

/// The key nobody remembers, which only this check ever ends.
#[tokio::test]
async fn a_key_with_no_end_counts() {
    let w = world().await;
    w.store
        .set_max_key_life_days(None, w.start, &system())
        .await
        .unwrap();
    let (endless, _) = w
        .store
        .create_key(&w.team, w.ada, "endless", None, &system())
        .await
        .unwrap();
    assert_eq!(w.sweep(0).await, swept(0, 0), "all three keys work");
    w.open_to(&["bots"]).await;
    assert_eq!(w.sweep(1).await, swept(3, 0));
    assert_eq!(w.sweep(WEEK + 1).await, swept(0, 3));
    assert!(w.revoked(&endless.id).await);
}

#[tokio::test]
async fn a_key_being_changed_is_left_for_the_next_check() {
    let w = world().await;
    w.run(false).await;
    for (hours, next) in [(0, swept(1, 0)), (WEEK + 1, swept(0, 1))] {
        let mut changing = w.store.pool().begin().await.unwrap();
        sqlx::query("update env_keys set suspended = true where id = $1")
            .bind(w.bots.as_str())
            .execute(&mut *changing)
            .await
            .unwrap();
        let left = tokio::time::timeout(StdDuration::from_secs(5), w.sweep(hours))
            .await
            .expect("it doesn't wait for the change");
        assert_eq!(left, swept(0, 0));
        changing.commit().await.unwrap();
        assert_eq!(w.sweep(hours + 1).await, next);
    }
}

/// Admins hold Run on every agent without a grant, and only the server knows
/// the admin groups.
#[tokio::test]
async fn a_maker_in_an_admin_group_keeps_the_key() {
    let w = world().await;
    w.run(false).await;
    let admins = ["github/eng".to_owned()];
    assert_eq!(w.sweep_with(0, &admins).await, swept(0, 0));
    assert_eq!(w.sweep(1).await, swept(1, 0), "no longer an admin group");
}

/// The key's own end or revocation is what its state says.
#[tokio::test]
async fn expired_and_revoked_keys_are_left_alone() {
    let w = world().await;
    w.store.revoke_key(&w.mine, &system()).await.unwrap();
    w.open_to(&[]).await;
    let after_its_end = 31 * 24;
    assert_eq!(w.sweep(after_its_end).await, swept(0, 0));
    assert_eq!(w.sweep(after_its_end + WEEK).await, swept(0, 0));
    assert!(!w.revoked(&w.bots).await);
}

#[tokio::test]
async fn replicas_that_check_at_once_revoke_and_record_once() {
    let w = world().await;
    w.run(false).await;
    for (hours, expected) in [(0, (1, 0)), (WEEK, (0, 1))] {
        let now = w.start + Duration::hours(hours);
        let checks: Vec<_> = (0..8)
            .map(|_| {
                let store = w.store.clone();
                tokio::spawn(
                    async move { store.revoke_keys_without_access(now, &[], &system()).await },
                )
            })
            .collect();
        let mut sum = (0, 0);
        for check in checks {
            let done = check.await.unwrap().unwrap();
            sum = (sum.0 + done.noted, sum.1 + done.revoked);
        }
        assert_eq!(sum, expected);
    }
    assert_eq!(of(w.store.pool(), "agent_key.revoked").await.len(), 1);
}
