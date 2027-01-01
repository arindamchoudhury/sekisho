//! Agent keys (D336): environment keys an agent owns, each bound to the
//! person who made it.

mod common;

use std::time::Duration as StdDuration;

use sekisho_core::agents::{AccessGrant, AgentLevel, Subject};
use sekisho_core::audit::AuditContext;
use sekisho_core::keys::{EnvKeyId, KeyState, parse_token, verify_secret};
use sekisho_core::names::{AgentName, EnvName, GroupName};
use sekisho_core::secret_box::SecretBox;
use sekisho_store::{Agent, ChangeKind, EnvironmentSpec, FieldError, Store, StoreError};
use sekisho_testkit::TestStore;
use sekisho_testkit::audit::{of, rows};
use sekisho_testkit::keys::in_a_month;
use time::{Duration, OffsetDateTime};
use tokio_stream::StreamExt;
use uuid::Uuid;

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn agent_name(s: &str) -> AgentName {
    AgentName::parse(s).unwrap()
}

fn env(s: &str) -> EnvName {
    EnvName::parse(s).unwrap()
}

fn fields(err: StoreError) -> Vec<String> {
    match err {
        StoreError::Validation(f) => f
            .into_iter()
            .map(|FieldError { field, .. }| field)
            .collect(),
        other => panic!("expected Validation, got {other:?}"),
    }
}

struct World {
    store: TestStore,
    sb: SecretBox,
    /// A person who can use `team`.
    ada: Uuid,
    /// Another, who can too.
    bob: Uuid,
    /// An agent that can use `team` (it is in the group `bots`).
    agent: Agent,
    /// Open to `github/eng` and `bots`.
    team: EnvName,
}

async fn environment(store: &Store, name: &str, groups: &[&str], by: Uuid) -> EnvName {
    store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: groups.iter().map(|g| (*g).to_owned()).collect(),
                ..EnvironmentSpec::new(env(name))
            },
            by,
            &AuditContext::system(),
        )
        .await
        .unwrap()
        .spec
        .name
}

async fn world() -> World {
    let (store, sb) = common::store().await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let bob = common::person(&store, "bob@example.com", &["eng"]).await;
    let agent = store
        .create_agent(&agent_name("report-bot"), "", ada, &AuditContext::system())
        .await
        .unwrap();
    let bots = GroupName::parse("bots").unwrap();
    store
        .create_group(&bots, &AuditContext::system())
        .await
        .unwrap();
    store
        .add_member(&bots, &agent.id, &AuditContext::system())
        .await
        .unwrap();
    let team = environment(&store, "team", &["github/eng", "bots"], ada).await;
    World {
        store,
        sb,
        ada,
        bob,
        agent,
        team,
    }
}

impl World {
    async fn key(&self, who: Uuid, name: &str) -> (sekisho_store::EnvKey, String) {
        self.store
            .create_agent_key(
                &self.agent.name,
                &self.team,
                who,
                name,
                now() + Duration::days(30),
                &AuditContext::system(),
            )
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn an_agent_key_expires_within_90_days() {
    let w = world().await;
    let made = now();
    for days in [91, 365] {
        let err = w
            .store
            .create_agent_key(
                &w.agent.name,
                &w.team,
                w.ada,
                "too-long",
                made + Duration::days(days),
                &AuditContext::system(),
            )
            .await
            .unwrap_err();
        assert_eq!(fields(err), ["expires_at"], "{days} days");
    }
    // Not in the past, and not now.
    for at in [made - Duration::hours(1), made] {
        let err = w
            .store
            .create_agent_key(
                &w.agent.name,
                &w.team,
                w.ada,
                "late",
                at,
                &AuditContext::system(),
            )
            .await
            .unwrap_err();
        assert_eq!(fields(err), ["expires_at"]);
    }
    // Nothing was left behind by the refusals.
    assert!(w.store.list_keys(&w.team).await.unwrap().is_empty());

    // Exactly 90 days is the longest.
    let at = made + Duration::days(90);
    let (key, token) = w
        .store
        .create_agent_key(
            &w.agent.name,
            &w.team,
            w.ada,
            "longest",
            at,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let kept = key.expires_at.unwrap();
    assert!((kept - at).abs() < Duration::milliseconds(1), "{kept} {at}");
    assert_eq!(key.owner, w.agent.id);
    assert_eq!(key.creator, Some(w.ada));
    assert_eq!(key.environment, w.team);
    assert!(key.owner_can_use);
    assert_eq!(key.state(made), KeyState::Active);
    // The token is the key's, and only its hash is stored.
    let (id, secret) = parse_token(&token).unwrap();
    assert_eq!(id, key.id);
    let (found, sha) = w.store.find_key(&id).await.unwrap().unwrap();
    assert_eq!(found, key);
    assert!(verify_secret(&secret, &sha));

    // The database says it too, whatever writes a key: always an expiry,
    // never longer than 90 days, never personal connections.
    let insert = |days: Option<i32>, personal: bool| {
        let store = w.store.clone();
        let id = id.clone();
        async move {
            sqlx::query(
                "insert into env_keys (id, environment_id, owner_id, name, secret_sha256, \
                 expires_at, personal_connections, created_by, created_at) \
                 select 'rawkeyaaaaaa', environment_id, owner_id, 'raw', secret_sha256, \
                 now() + make_interval(days => $2::int), $3::boolean, created_by, now() \
                 from env_keys where id = $1",
            )
            .bind(id.as_str())
            .bind(days)
            .bind(personal)
            .execute(store.pool())
            .await
        }
    };
    assert!(insert(None, false).await.is_err(), "no expiry");
    assert!(insert(Some(91), false).await.is_err(), "91 days");
    assert!(
        insert(Some(30), true).await.is_err(),
        "personal connections"
    );
    assert!(insert(Some(30), false).await.is_ok());
    // A person's key has no creator.
    let (plain, _) = w
        .store
        .create_key(
            &w.team,
            w.ada,
            "mine",
            in_a_month(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(plain.creator, None);
}

#[tokio::test]
async fn an_agent_key_never_uses_personal_connections() {
    let w = world().await;
    let (key, _) = w.key(w.ada, "ci").await;
    assert!(!key.personal_connections);
    let turned_on = sqlx::query("update env_keys set personal_connections = true where id = $1")
        .bind(key.id.as_str())
        .execute(w.store.pool())
        .await;
    assert!(turned_on.is_err(), "the CHECK refuses it");
    let (key, _) = w.store.find_key(&key.id).await.unwrap().unwrap();
    assert!(!key.personal_connections);
}

#[tokio::test]
async fn a_key_cannot_be_made_for_an_environment_the_agent_cannot_use() {
    let w = world().await;
    // ada can use it; the agent is in none of its groups.
    let people_only = environment(&w.store, "people-only", &["github/eng"], w.ada).await;
    let err = w
        .store
        .create_agent_key(
            &w.agent.name,
            &people_only,
            w.ada,
            "no",
            now() + Duration::days(1),
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["agent"]);
    // An environment that isn't there.
    let err = w
        .store
        .create_agent_key(
            &w.agent.name,
            &env("ghost"),
            w.ada,
            "no",
            now() + Duration::days(1),
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::NotFound), "{err:?}");
    // Nor an agent that isn't there.
    let err = w
        .store
        .create_agent_key(
            &agent_name("ghost"),
            &w.team,
            w.ada,
            "no",
            now() + Duration::days(1),
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::NotFound), "{err:?}");
    assert!(w.store.list_keys(&people_only).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_key_cannot_be_made_by_someone_who_cannot_use_the_environment() {
    let w = world().await;
    // The agent can use it; ada can't.
    let bots_only = environment(&w.store, "bots-only", &["bots"], w.ada).await;
    let at = now() + Duration::days(1);
    let err = w
        .store
        .create_agent_key(
            &w.agent.name,
            &bots_only,
            w.ada,
            "no",
            at,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["creator"]);
    // Someone who doesn't exist, an agent and a disabled person.
    let other = w
        .store
        .create_agent(&agent_name("other-bot"), "", w.ada, &AuditContext::system())
        .await
        .unwrap();
    for creator in [Uuid::nil(), other.id] {
        let err = w
            .store
            .create_agent_key(
                &w.agent.name,
                &w.team,
                creator,
                "no",
                at,
                &AuditContext::system(),
            )
            .await
            .unwrap_err();
        assert_eq!(fields(err), ["creator"], "{creator}");
    }
    w.store
        .set_disabled(&w.bob, true, now(), &AuditContext::system())
        .await
        .unwrap();
    let err = w
        .store
        .create_agent_key(
            &w.agent.name,
            &w.team,
            w.bob,
            "no",
            at,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["creator"]);
    assert!(w.store.list_keys(&bots_only).await.unwrap().is_empty());
    assert!(w.store.list_keys(&w.team).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_disabled_agent_gets_no_new_keys() {
    let w = world().await;
    let at = now() + Duration::days(1);
    w.store
        .set_agent_disabled(&w.agent.name, true, &AuditContext::system())
        .await
        .unwrap();
    let err = w
        .store
        .create_agent_key(
            &w.agent.name,
            &w.team,
            w.ada,
            "no",
            at,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["agent"]);
    w.store
        .set_agent_disabled(&w.agent.name, false, &AuditContext::system())
        .await
        .unwrap();
    w.store
        .create_agent_key(
            &w.agent.name,
            &w.team,
            w.ada,
            "yes",
            at,
            &AuditContext::system(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn rotating_makes_a_new_key_and_ends_the_old_one_within_24_hours() {
    let w = world().await;
    let (old, old_token) = w.key(w.ada, "ci").await;
    let at = now();
    let (new, new_token) = w
        .store
        .rotate_agent_key(
            &old.id,
            w.bob,
            "ci-2",
            at + Duration::days(60),
            at,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    // The new key is the agent's, made by whoever rotated it.
    assert_ne!(new.id, old.id);
    assert_ne!(new_token, old_token);
    assert_eq!(new.owner, w.agent.id);
    assert_eq!(new.environment, w.team);
    assert_eq!(new.creator, Some(w.bob));
    assert_eq!(new.name, "ci-2");
    assert!(!new.personal_connections && !new.suspended);
    assert_eq!(new.revoked_at, None);
    // The old one lives 24 hours more, the earlier of its own end (30 days)
    // and then.
    let (old, _) = w.store.find_key(&old.id).await.unwrap().unwrap();
    let ends = old.expires_at.unwrap();
    assert!(
        (ends - (at + Duration::hours(24))).abs() < Duration::milliseconds(1),
        "{ends}"
    );
    assert_eq!(old.state(at + Duration::hours(23)), KeyState::Active);
    assert_eq!(old.state(at + Duration::hours(25)), KeyState::Expired);
    assert_eq!(old.revoked_at, None, "ended, not revoked");
    assert_eq!(old.creator, Some(w.ada), "it keeps its own creator");
    assert_eq!(new.state(at + Duration::hours(25)), KeyState::Active);

    // A key already ending sooner keeps that.
    let (soon, _) = w
        .store
        .create_agent_key(
            &w.agent.name,
            &w.team,
            w.ada,
            "short",
            at + Duration::hours(2),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (_, _) = w
        .store
        .rotate_agent_key(
            &soon.id,
            w.ada,
            "short-2",
            at + Duration::days(1),
            at,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (soon_after, _) = w.store.find_key(&soon.id).await.unwrap().unwrap();
    assert_eq!(soon_after.expires_at, soon.expires_at);

    // Rotating twice is the same key's replacement again, with its own name;
    // the same name is taken.
    let err = w
        .store
        .rotate_agent_key(
            &new.id,
            w.ada,
            "ci-2",
            at + Duration::days(60),
            at,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Conflict(_)), "{err:?}");
    let (_, _) = w
        .store
        .rotate_agent_key(
            &new.id,
            w.ada,
            "ci-3",
            at + Duration::days(60),
            at,
            &AuditContext::system(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn a_person_cannot_rotate_into_a_longer_life_than_90_days() {
    let w = world().await;
    let (old, _) = w.key(w.ada, "ci").await;
    let at = now();
    let err = w
        .store
        .rotate_agent_key(
            &old.id,
            w.ada,
            "ci-2",
            at + Duration::days(91),
            at,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["expires_at"]);
    // Nor into the past.
    let err = w
        .store
        .rotate_agent_key(
            &old.id,
            w.ada,
            "ci-2",
            at - Duration::hours(1),
            at,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["expires_at"]);
    // Nothing changed: no new key, the old one's end is as it was.
    let keys = w.store.list_keys(&w.team).await.unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0], old);
    // 90 days from `now` is the longest.
    w.store
        .rotate_agent_key(
            &old.id,
            w.ada,
            "ci-2",
            at + Duration::days(90),
            at,
            &AuditContext::system(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn only_an_agents_key_that_works_can_be_rotated_by_someone_who_can_use_it() {
    let w = world().await;
    let (old, _) = w.key(w.ada, "ci").await;
    let at = now();
    let later = at + Duration::days(10);
    // A person's own key isn't an agent key; one that doesn't exist isn't a key.
    let (mine, _) = w
        .store
        .create_key(
            &w.team,
            w.ada,
            "mine",
            in_a_month(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let err = w
        .store
        .rotate_agent_key(
            &mine.id,
            w.ada,
            "mine-2",
            later,
            at,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["id"]);
    let ghost = EnvKeyId::parse("ghostghostab").unwrap();
    let err = w
        .store
        .rotate_agent_key(&ghost, w.ada, "x", later, at, &AuditContext::system())
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::NotFound), "{err:?}");
    // Whoever rotates must be able to use the environment, and a disabled
    // agent's keys aren't renewed.
    let outsider = common::person(&w.store, "carol@example.com", &["ops"]).await;
    let err = w
        .store
        .rotate_agent_key(
            &old.id,
            outsider,
            "ci-2",
            later,
            at,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["creator"]);
    w.store
        .set_agent_disabled(&w.agent.name, true, &AuditContext::system())
        .await
        .unwrap();
    let err = w
        .store
        .rotate_agent_key(&old.id, w.ada, "ci-2", later, at, &AuditContext::system())
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["agent"]);
    w.store
        .set_agent_disabled(&w.agent.name, false, &AuditContext::system())
        .await
        .unwrap();
    // A revoked key stays revoked: it isn't replaced into life.
    w.store
        .revoke_key(&old.id, &AuditContext::system())
        .await
        .unwrap();
    let err = w
        .store
        .rotate_agent_key(&old.id, w.ada, "ci-2", later, at, &AuditContext::system())
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Conflict(_)), "{err:?}");
    let names: Vec<String> = w
        .store
        .list_keys(&w.team)
        .await
        .unwrap()
        .into_iter()
        .map(|k| k.name)
        .collect();
    assert_eq!(names, ["ci", "mine"], "nothing was made");
}

#[tokio::test]
async fn the_auth_snapshot_carries_creators_grants_and_agents() {
    let w = world().await;
    let (key, _) = w.key(w.ada, "ci").await;
    w.store
        .grant_access(
            &w.agent.name,
            AgentLevel::Run,
            &Subject::User(w.ada),
            w.ada,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let snapshot = w.store.auth_snapshot(now()).await.unwrap();
    let (found, _) = snapshot.keys.iter().find(|(k, _)| k.id == key.id).unwrap();
    assert_eq!(found.creator, Some(w.ada));
    assert_eq!(
        snapshot.agent_grants,
        vec![(
            w.agent.id,
            vec![AccessGrant {
                level: AgentLevel::Run,
                subject: Subject::User(w.ada),
            }]
        )]
    );
    // Who is an agent, by name; nobody else is.
    let who = |id: Uuid| {
        snapshot
            .users
            .iter()
            .find(|u| u.id == id)
            .unwrap()
            .agent
            .clone()
    };
    assert_eq!(who(w.agent.id).as_deref(), Some("report-bot"));
    assert_eq!(who(w.ada), None);
}

#[tokio::test]
async fn making_rotating_and_revoking_agent_keys_are_announced_and_recorded() {
    let w = world().await;
    let mut changes = w.store.listen().await.unwrap();
    let (key, token) = w.key(w.ada, "ci").await;
    let (_, secret) = parse_token(&token).unwrap();
    let kind = tokio::time::timeout(StdDuration::from_secs(5), changes.next())
        .await
        .unwrap();
    assert_eq!(kind, Some(ChangeKind::Keys));

    let at = now();
    let (new, _) = w
        .store
        .rotate_agent_key(
            &key.id,
            w.bob,
            "ci-2",
            at + Duration::days(30),
            at,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.store
        .revoke_key(&new.id, &AuditContext::system())
        .await
        .unwrap();
    // Revoking again is not a second revocation.
    w.store
        .revoke_key(&new.id, &AuditContext::system())
        .await
        .unwrap();
    // A person's own key is not an agent's: its records are of its own events.
    let (mine, _) = w
        .store
        .create_key(
            &w.team,
            w.ada,
            "mine",
            in_a_month(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.store
        .revoke_key(&mine.id, &AuditContext::system())
        .await
        .unwrap();

    let bot = Some(w.agent.id.to_string());
    let pool = w.store.pool();
    let created = of(pool, "agent_key.created").await;
    assert_eq!(
        created.len(),
        1,
        "made, and not again by rotating: {created:?}"
    );
    let first = &created[0];
    assert_eq!(first.target_id, bot);
    assert_eq!(first.target_name.as_deref(), Some("report-bot"));
    assert_eq!(first.detail()["key_id"], key.id.as_str());
    assert_eq!(first.detail()["created_by"], w.ada.to_string());
    assert_eq!(first.environment_name.as_deref(), Some("team"));
    let rotated = of(pool, "agent_key.rotated").await;
    assert_eq!(rotated.len(), 1);
    assert_eq!(rotated[0].target_id, bot);
    assert_eq!(rotated[0].detail()["key_id"], new.id.as_str());
    assert_eq!(rotated[0].detail()["replaces"], key.id.as_str());
    assert_eq!(rotated[0].detail()["created_by"], w.bob.to_string());
    let revoked = of(pool, "agent_key.revoked").await;
    assert_eq!(revoked.len(), 1, "{revoked:?}");
    assert_eq!(revoked[0].target_id, bot);
    assert_eq!(revoked[0].detail()["key_id"], new.id.as_str());
    assert_eq!(revoked[0].detail()["created_by"], w.bob.to_string());
    for event in ["key.created", "key.revoked"] {
        let own = of(pool, event).await;
        assert_eq!(own.len(), 1, "{event}: {own:?}");
        assert_eq!(own[0].target_id, Some(w.ada.to_string()));
        assert_eq!(own[0].detail()["key_id"], mine.id.as_str());
    }
    // Nothing says the secret.
    for row in rows(pool).await {
        assert!(!row.text.contains(&secret), "{row:?}");
    }
}

/// An agent key stops when its maker loses access, so the daily check at the
/// identity provider asks about the maker too, who may own no key (#67).
#[tokio::test]
async fn whoever_made_an_active_agent_key_is_checked_daily() {
    let w = world().await;
    for who in [w.ada, w.bob] {
        w.store
            .save_dex_token(
                &w.sb,
                who,
                "dex-token",
                None,
                now(),
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    let claimed = async |at| w.store.claim_idp_checks(at, 10).await.unwrap();
    let t = now();
    assert!(claimed(t).await.is_empty(), "nobody has a key yet");

    // Ada made the agent's only key and owns none. Bob made none.
    let (key, _) = w.key(w.ada, "ci").await;
    assert_eq!(claimed(t).await, [w.ada]);
    assert!(claimed(t + Duration::hours(1)).await.is_empty());
    let next_day = t + Duration::hours(25);
    assert_eq!(claimed(next_day).await, [w.ada]);

    // The key lasts 30 days: past that there is nothing to stop.
    assert!(claimed(t + Duration::days(31)).await.is_empty());

    let third_day = next_day + Duration::hours(25);
    w.store
        .set_suspended(&key.id, true, &AuditContext::system())
        .await
        .unwrap();
    assert!(claimed(third_day).await.is_empty(), "suspended");
    w.store
        .set_suspended(&key.id, false, &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(claimed(third_day).await, [w.ada]);

    w.store
        .revoke_key(&key.id, &AuditContext::system())
        .await
        .unwrap();
    assert!(
        claimed(third_day + Duration::hours(25)).await.is_empty(),
        "revoked"
    );
}
