use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use sekisho_core::agents::{AgentLevel, Subject};
use sekisho_core::audit::AuditContext;
use sekisho_core::formats::ProviderKind;
use sekisho_core::keys::{EnvKeyId, hash_secret, parse_token};
use sekisho_core::names::{AgentName, EnvName, ModelName, ProviderName};
use sekisho_hooks::cache::{AuthCache, CachedKey};
use sekisho_store::{EnvironmentSpec, NewModel, NewProvider, Store, StoreOptions};
use sekisho_testkit::keys::in_a_month;
use sekisho_testkit::proxy::{Proxy, waits_for};
use time::OffsetDateTime;
use tokio::time::{Instant, sleep};

const ISSUER: &str = "https://sekisho.test";

async fn env(store: &Store, name: &str) -> EnvName {
    let spec = EnvironmentSpec {
        description: String::new(),
        notice: String::new(),
        access_groups: vec!["github/eng".into()],
        models: Vec::new(),
        owner: None,
        ..EnvironmentSpec::new(EnvName::parse(name).unwrap())
    };
    store
        .upsert_environment(
            spec,
            sekisho_testkit::people::person(store, "admin@example.com", &["eng"]).await,
            &AuditContext::system(),
        )
        .await
        .unwrap()
        .spec
        .name
}

/// Waits up to `within` for `done`, polling every 20 ms.
async fn eventually(within: Duration, what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < within,
            "{what} not seen within {within:?}"
        );
        sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn revocation_reaches_other_replica_within_one_second() {
    let (store, _) = sekisho_testkit::store().await;
    let env = env(&store, "data-team").await;
    let (key, _) = store
        .create_key(
            &env,
            sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await,
            "ci",
            in_a_month(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let a = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    a.spawn_refresh(store.clone());
    let b = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    b.spawn_refresh(store.clone());
    // Let both refresh tasks subscribe and do their first reload, so the
    // revocation below can only reach them by notification.
    sleep(Duration::from_millis(500)).await;
    store
        .revoke_key(&key.id, &AuditContext::system())
        .await
        .unwrap();
    let start = Instant::now();
    while !(a.key(&key.id).unwrap().revoked && b.key(&key.id).unwrap().revoked) {
        assert!(start.elapsed() < Duration::from_secs(1));
        sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn load_reflects_the_store() {
    let (store, _) = sekisho_testkit::store().await;
    let data = env(&store, "data-team").await;
    let expires = OffsetDateTime::now_utc() + time::Duration::days(30);
    let (ci, token) = store
        .create_key(
            &data,
            sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await,
            "ci",
            Some(expires),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (old, _) = store
        .create_key(
            &data,
            sekisho_testkit::people::person(&store, "bob@example.com", &["eng"]).await,
            "old",
            in_a_month(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    store
        .set_suspended(&ci.id, true, &AuditContext::system())
        .await
        .unwrap();
    store
        .revoke_key(&old.id, &AuditContext::system())
        .await
        .unwrap();

    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    let (_, secret) = parse_token(&token).unwrap();
    assert_eq!(
        cache.key(&ci.id),
        Some(CachedKey {
            id: ci.id.clone(),
            environment: data.clone(),
            owner: ci.owner,
            secret_sha256: hash_secret(&secret),
            expires_at: ci.expires_at,
            suspended: true,
            revoked: false,
            personal_connections: false,
            creator: None,
            limits: Default::default(),
        })
    );
    assert!(cache.key(&old.id).unwrap().revoked); // revoked keys stay, so the hooks can say so
    assert_eq!(cache.key(&EnvKeyId::parse("aaaaaaaaaaaa").unwrap()), None);
    assert!(cache.environment_exists(&data));
    assert!(!cache.environment_exists(&EnvName::parse("ml-team").unwrap()));
}

#[tokio::test]
async fn changes_reach_the_cache() {
    let (store, _) = sekisho_testkit::store().await;
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    cache.spawn_refresh(store.clone());
    let second = Duration::from_secs(1);

    let ml = env(&store, "ml-team").await;
    eventually(second, "new environment", || cache.environment_exists(&ml)).await;
    let (key, _) = store
        .create_key(
            &ml,
            sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await,
            "ci",
            in_a_month(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    eventually(second, "new key", || cache.key(&key.id).is_some()).await;
    store
        .set_suspended(&key.id, true, &AuditContext::system())
        .await
        .unwrap();
    eventually(second, "suspension", || {
        cache.key(&key.id).is_some_and(|k| k.suspended)
    })
    .await;
    store
        .set_suspended(&key.id, false, &AuditContext::system())
        .await
        .unwrap();
    eventually(second, "resumption", || {
        cache.key(&key.id).is_some_and(|k| !k.suspended)
    })
    .await;
    store
        .delete_environment(&ml, &AuditContext::system())
        .await
        .unwrap();
    eventually(second, "deletion", || {
        !cache.environment_exists(&ml) && cache.key(&key.id).is_none()
    })
    .await;
}

#[tokio::test]
async fn safety_net_catches_unannounced_changes() {
    let (store, _) = sekisho_testkit::store().await;
    let data = env(&store, "data-team").await;
    let (key, _) = store
        .create_key(
            &data,
            sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await,
            "ci",
            in_a_month(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    cache.spawn_refresh_every(store.clone(), Duration::from_millis(200));
    // A change written without a notification, as if the NOTIFY were lost.
    sqlx::query("update env_keys set suspended = true where id = $1")
        .bind(key.id.as_str())
        .execute(store.pool())
        .await
        .unwrap();
    eventually(Duration::from_secs(2), "unannounced suspension", || {
        cache.key(&key.id).is_some_and(|k| k.suspended)
    })
    .await;
}

/// A key of Alice's in an environment of its own, and its ID.
async fn a_key(store: &Store) -> EnvKeyId {
    let data = env(store, "data-team").await;
    let alice = sekisho_testkit::people::person(store, "alice@example.com", &["eng"]).await;
    let (key, _) = store
        .create_key(&data, alice, "ci", in_a_month(), &AuditContext::system())
        .await
        .unwrap();
    key.id
}

async fn suspend_and_notify(store: &Store, key: &EnvKeyId) {
    sqlx::query("update env_keys set suspended = true where id = $1")
        .bind(key.as_str())
        .execute(store.pool())
        .await
        .unwrap();
    sqlx::query("select pg_notify($1, 'keys')")
        .bind(sekisho_store::notify::CHANNEL)
        .execute(store.pool())
        .await
        .unwrap();
}

/// A reload that fails is tried again soon, not at the next change or the
/// 30 s reload.
#[tokio::test]
async fn a_failed_reload_is_tried_again_soon() {
    let (store, _) = sekisho_testkit::store().await;
    let key = a_key(&store).await;
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    cache.spawn_refresh(store.clone());
    // Let the refresh task subscribe and reload before the change.
    sleep(Duration::from_secs(1)).await;
    // No reload can read the agents' grants for a moment.
    sqlx::query("alter table agent_access rename to agent_access_away")
        .execute(store.pool())
        .await
        .unwrap();
    suspend_and_notify(&store, &key).await;
    sleep(Duration::from_millis(1500)).await;
    assert!(
        cache.key(&key).is_some_and(|k| !k.suspended),
        "the reload was meant to fail"
    );
    sqlx::query("alter table agent_access_away rename to agent_access")
        .execute(store.pool())
        .await
        .unwrap();
    eventually(Duration::from_secs(5), "the suspension", || {
        cache.key(&key).is_some_and(|k| k.suspended)
    })
    .await;
}

/// A reload whose connection goes silent in the middle of a query is given
/// up and tried again on another connection.
#[tokio::test]
async fn a_reload_that_hangs_is_given_up_and_tried_again() {
    let (store, _) = sekisho_testkit::store().await;
    let key = a_key(&store).await;
    let (proxy, through) = Proxy::before(&store, StoreOptions::default()).await;
    let cache = AuthCache::load(&through, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    cache.spawn_refresh(through.clone());
    sleep(Duration::from_secs(1)).await;
    // Holds the next reload in its query until the connection is silent.
    let mut held = store.pool().begin().await.unwrap();
    sqlx::query("lock table agent_access in access exclusive mode")
        .execute(&mut *held)
        .await
        .unwrap();
    suspend_and_notify(&store, &key).await;
    waits_for(&store, "agent_access").await;
    proxy.stall();
    held.rollback().await.unwrap();
    eventually(Duration::from_secs(20), "the suspension", || {
        cache.key(&key).is_some_and(|k| k.suspended)
    })
    .await;
}

/// A healthy database whose reads take longer than the first limit: the
/// limit grows until the reload fits, so the change still arrives.
#[tokio::test]
async fn a_reload_slower_than_its_first_limit_still_succeeds() {
    let (store, _) = sekisho_testkit::store().await;
    let key = a_key(&store).await;
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    cache.spawn_refresh(store.clone());
    // An agent with access, so that every plan reads the view below.
    let admin = sekisho_testkit::people::person(&store, "ada@example.com", &[]).await;
    let name = AgentName::parse("slow").unwrap();
    store
        .create_agent(&name, "", admin, &AuditContext::system())
        .await
        .unwrap();
    store
        .grant_access(
            &name,
            AgentLevel::Run,
            &Subject::User(admin),
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    sleep(Duration::from_secs(1)).await;
    let mut tx = store.pool().begin().await.unwrap();
    for statement in [
        "alter table agent_access rename to agent_access_fast",
        "create view agent_access as select a.* from (select pg_sleep(6)) s \
         left join agent_access_fast a on true where a.agent_id is not null",
    ] {
        sqlx::query(statement).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    let changed = Instant::now();
    suspend_and_notify(&store, &key).await;
    // 5 s given up, a pause, then 6 s within a limit of 10 s.
    eventually(Duration::from_secs(30), "the suspension", || {
        cache.key(&key).is_some_and(|k| k.suspended)
    })
    .await;
    let took = changed.elapsed();
    assert!(
        took >= Duration::from_secs(11),
        "no reload was slow: {took:?}"
    );
}

/// Requests that hold every connection of the pool don't hold up a reload.
#[tokio::test]
async fn a_busy_pool_does_not_delay_a_reload() {
    let (store, _) = sekisho_testkit::store().await;
    let key = a_key(&store).await;
    let options = StoreOptions { max_connections: 1 };
    let busy = Store::connect(store.database_url(), options).await.unwrap();
    let cache = AuthCache::load(&busy, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    cache.spawn_refresh(busy.clone());
    sleep(Duration::from_secs(1)).await;
    let _held = busy.pool().acquire().await.unwrap();
    suspend_and_notify(&store, &key).await;
    eventually(Duration::from_secs(4), "the suspension", || {
        cache.key(&key).is_some_and(|k| k.suspended)
    })
    .await;
}

/// A user read on demand while a reload's snapshot was being read is kept
/// when the reload swaps in: the snapshot is older than them, so without
/// them their first stream would look like an ended session.
#[tokio::test]
async fn a_reload_keeps_users_read_after_it_began() {
    let (store, _) = sekisho_testkit::store().await;
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    let start = cache.begin_reload();
    let snapshot = store
        .auth_snapshot(OffsetDateTime::now_utc())
        .await
        .unwrap();
    // Dave signs in on another replica after the snapshot was read.
    let dave = sekisho_testkit::people::person(&store, "dave@example.com", &["eng"]).await;
    assert!(cache.user_or_load(&store, &dave).await.unwrap().is_some());
    cache.finish_reload(start, snapshot);
    assert!(
        cache.user(&dave).is_some(),
        "the reload dropped a user read after it began"
    );

    // A user read before a reload began is in its snapshot.
    let erin = sekisho_testkit::people::person(&store, "erin@example.com", &["eng"]).await;
    assert!(cache.user_or_load(&store, &erin).await.unwrap().is_some());
    cache.reload(&store).await.unwrap();
    assert!(cache.user(&erin).is_some());
}

#[tokio::test]
async fn refresh_stops_when_the_cache_is_dropped() {
    let (store, _) = sekisho_testkit::store().await;
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    let task = cache.spawn_refresh_every(store.clone(), Duration::from_millis(100));
    let weak = Arc::downgrade(&cache);
    drop(cache);
    assert!(
        weak.upgrade().is_none(),
        "the task must not keep the cache alive"
    );
    tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .expect("the refresh task ends")
        .unwrap();
}

#[tokio::test]
async fn an_ended_session_reaches_other_replicas_within_one_second() {
    let (store, sb) = sekisho_testkit::store().await;
    let alice = sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await;
    let (_, session) = sekisho_testkit::people::session_token(&store, &sb, ISSUER, alice).await;
    let a = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    a.spawn_refresh(store.clone());
    let b = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    b.spawn_refresh(store.clone());
    assert!(!a.session_ended(&session) && !b.session_ended(&session));
    // Let both refresh tasks subscribe before the change.
    sleep(Duration::from_millis(300)).await;
    store
        .end_session(
            &session,
            "revoked",
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    eventually(Duration::from_secs(1), "the ended session", || {
        a.session_ended(&session) && b.session_ended(&session)
    })
    .await;
}

#[tokio::test]
async fn ended_sessions_leave_the_cache_after_65_minutes() {
    let (store, sb) = sekisho_testkit::store().await;
    let alice = sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await;
    let (_, session) = sekisho_testkit::people::session_token(&store, &sb, ISSUER, alice).await;
    let ended_ago = |minutes: i64| {
        let store = store.clone();
        async move {
            sqlx::query(
                "update sessions set end_reason = 'logout',                  ended_at = now() - make_interval(mins => $2) where id = $1",
            )
            .bind(session)
            .bind(i32::try_from(minutes).unwrap())
            .execute(store.pool())
            .await
            .unwrap();
        }
    };
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    ended_ago(64).await;
    cache.reload(&store).await.unwrap();
    assert!(cache.session_ended(&session));
    // Any token of a session ended 65 minutes ago has expired anyway.
    ended_ago(66).await;
    cache.reload(&store).await.unwrap();
    assert!(!cache.session_ended(&session));
}

#[tokio::test]
async fn the_cache_holds_people_environments_and_published_keys() {
    let (store, sb) = sekisho_testkit::store().await;
    let data = env(&store, "data-team").await;
    let alice = sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await;
    let boss = sekisho_testkit::people::admin(&store, "boss@example.com").await;
    sekisho_testkit::people::session_token(&store, &sb, ISSUER, alice).await;
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    assert_eq!(cache.issuer(), ISSUER);
    let user = cache.user(&alice).expect("alice");
    assert!(user.access.groups.contains("github/eng") && !user.admin_mark);
    assert!(cache.user(&boss).unwrap().admin_mark);
    let environment = cache.environment(&data).expect("data-team");
    assert_eq!(environment.access_groups, ["github/eng"]);
    assert!(environment.owner.is_some());
    let published = store
        .published_keys(OffsetDateTime::now_utc())
        .await
        .unwrap();
    assert_eq!(
        cache.public_key(&published[0].kid),
        Some(published[0].clone())
    );
    assert_eq!(cache.public_key("0000000000000000"), None);
}

#[tokio::test]
async fn the_cache_holds_each_environments_models() {
    let (store, sb) = sekisho_testkit::store().await;
    for (provider, kind, models) in [
        ("openai", ProviderKind::OpenAi, &["gpt-5"][..]),
        (
            "anthropic",
            ProviderKind::Anthropic,
            &["claude-sonnet-4-5"][..],
        ),
    ] {
        store
            .create_provider(
                &sb,
                NewProvider::keyed(ProviderName::parse(provider).unwrap(), kind, None, "k"),
                &AuditContext::system(),
            )
            .await
            .unwrap();
        for model in models {
            store
                .create_model(
                    NewModel {
                        name: ModelName::parse(model).unwrap(),
                        provider: ProviderName::parse(provider).unwrap(),
                        input_price: None,
                        output_price: None,
                        cache_read_price: None,
                        cache_write_price: None,
                    },
                    &AuditContext::system(),
                )
                .await
                .unwrap();
        }
    }
    let admin = sekisho_testkit::people::person(&store, "admin@example.com", &["eng"]).await;
    let spec = |models: &[&str]| EnvironmentSpec {
        description: String::new(),
        notice: String::new(),
        access_groups: vec!["github/eng".into()],
        models: models
            .iter()
            .map(|m| ModelName::parse(m).unwrap())
            .collect(),
        owner: None,
        ..EnvironmentSpec::new(EnvName::parse("data-team").unwrap())
    };
    store
        .upsert_environment(spec(&["gpt-5"]), admin, &AuditContext::system())
        .await
        .unwrap();
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    cache.spawn_refresh(store.clone());
    let data = EnvName::parse("data-team").unwrap();
    let models = |cache: &AuthCache| -> HashMap<String, ProviderKind> {
        let listed = cache.environment(&data).unwrap().models;
        listed.into_iter().map(|(name, m)| (name, m.kind)).collect()
    };
    assert_eq!(
        models(&cache),
        HashMap::from([("gpt-5".to_owned(), ProviderKind::OpenAi)])
    );
    // Let the refresh task subscribe, so the change below reaches it by
    // notification.
    sleep(Duration::from_millis(500)).await;
    store
        .upsert_environment(spec(&["claude-sonnet-4-5"]), admin, &AuditContext::system())
        .await
        .unwrap();
    let want = HashMap::from([("claude-sonnet-4-5".to_owned(), ProviderKind::Anthropic)]);
    eventually(Duration::from_secs(1), "the new models", || {
        models(&cache) == want
    })
    .await;
}

#[tokio::test]
async fn an_older_snapshot_never_replaces_a_newer_one() {
    let (store, _) = sekisho_testkit::store().await;
    let ada = sekisho_testkit::people::person(&store, "ada@example.com", &["eng"]).await;
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    // Two reloads overlap: the first reads before ada is disabled, the
    // second after, and the first finishes last.
    let first = cache.begin_reload();
    let before = store
        .auth_snapshot(OffsetDateTime::now_utc())
        .await
        .unwrap();
    store
        .set_disabled(
            &ada,
            true,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let second = cache.begin_reload();
    let after = store
        .auth_snapshot(OffsetDateTime::now_utc())
        .await
        .unwrap();
    cache.finish_reload(second, after);
    cache.finish_reload(first, before);
    assert!(
        cache.user(&ada).unwrap().access.disabled,
        "the older snapshot undid the newer one"
    );
}

// The verified-token cache (plan 5b, D343).

fn claims(exp: i64) -> sekisho_core::session_token::SessionClaims {
    sekisho_core::session_token::SessionClaims {
        iss: ISSUER.into(),
        sub: "0194c4f0-7b7e-7000-8000-000000000001".into(),
        aud: sekisho_core::session_token::AUDIENCE.into(),
        sid: "0194c4f0-7b7e-7000-8000-000000000002".into(),
        client_id: "sekisho-cli".into(),
        iat: exp - 3600,
        exp,
    }
}

#[tokio::test]
async fn a_remembered_token_is_dropped_at_its_expiry() {
    let (store, sb) = sekisho_testkit::store().await;
    let alice = sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await;
    sekisho_testkit::people::session_token(&store, &sb, ISSUER, alice).await;
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    let kid = store
        .published_keys(OffsetDateTime::now_utc())
        .await
        .unwrap()[0]
        .kid
        .clone();
    let now = OffsetDateTime::now_utc();
    let exp = (now + time::Duration::minutes(10)).unix_timestamp();
    let digest = [7u8; 32];
    assert_eq!(cache.verified_token(digest, now), None);
    cache.remember_token(digest, &kid, claims(exp), now);
    assert_eq!(cache.verified_token(digest, now), Some(claims(exp)));
    assert_eq!(cache.verified_token([8u8; 32], now), None);
    // Valid for every second before `exp`, gone from `exp` on.
    let last = OffsetDateTime::from_unix_timestamp(exp - 1).unwrap();
    assert_eq!(cache.verified_token(digest, last), Some(claims(exp)));
    let at_exp = OffsetDateTime::from_unix_timestamp(exp).unwrap();
    assert_eq!(cache.verified_token(digest, at_exp), None);
    assert_eq!(cache.remembered_tokens(), 0);
    // A token of a key that isn't published isn't remembered at all.
    cache.remember_token(digest, "0000000000000000", claims(exp), now);
    assert_eq!(cache.verified_token(digest, now), None);
    // Nor one that has expired already.
    cache.remember_token(digest, &kid, claims(exp - 3600), now);
    assert_eq!(cache.remembered_tokens(), 0);
}

#[tokio::test]
async fn the_cache_is_bounded() {
    let (store, sb) = sekisho_testkit::store().await;
    let alice = sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await;
    sekisho_testkit::people::session_token(&store, &sb, ISSUER, alice).await;
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    let kid = store
        .published_keys(OffsetDateTime::now_utc())
        .await
        .unwrap()[0]
        .kid
        .clone();
    let now = OffsetDateTime::now_utc();
    let exp = (now + time::Duration::hours(1)).unix_timestamp();
    let digest = |n: u32| {
        let mut d = [0u8; 32];
        d[..4].copy_from_slice(&n.to_be_bytes());
        d
    };
    let limit = sekisho_hooks::cache::VERIFIED_TOKENS;
    assert_eq!(limit, 10_000);
    // A hundred short-lived entries and the rest long-lived fill it.
    let short = (now + time::Duration::minutes(1)).unix_timestamp();
    for n in 0..100 {
        cache.remember_token(digest(n), &kid, claims(short), now);
    }
    for n in 100..limit as u32 {
        cache.remember_token(digest(n), &kid, claims(exp), now);
    }
    assert_eq!(cache.remembered_tokens(), limit);
    // Two minutes on, the expired ones make room first: nothing else goes.
    let later = now + time::Duration::minutes(2);
    cache.remember_token(digest(limit as u32), &kid, claims(exp), later);
    assert_eq!(cache.remembered_tokens(), limit - 99);
    assert_eq!(cache.verified_token(digest(0), later), None);
    assert!(cache.verified_token(digest(100), later).is_some());
    // Past the limit, entries are evicted rather than added.
    for n in limit as u32 + 1..limit as u32 + 500 {
        cache.remember_token(digest(n), &kid, claims(exp), later);
    }
    assert_eq!(cache.remembered_tokens(), limit);
    // The newest is kept; what was evicted is simply verified again.
    assert_eq!(
        cache.verified_token(digest(limit as u32 + 499), later),
        Some(claims(exp))
    );
}

#[tokio::test]
async fn a_full_cache_of_live_tokens_is_not_swept_on_every_insert() {
    let (store, sb) = sekisho_testkit::store().await;
    let alice = sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await;
    sekisho_testkit::people::session_token(&store, &sb, ISSUER, alice).await;
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    let kid = store
        .published_keys(OffsetDateTime::now_utc())
        .await
        .unwrap()[0]
        .kid
        .clone();
    let now = OffsetDateTime::now_utc();
    let exp = (now + time::Duration::hours(1)).unix_timestamp();
    let digest = |n: u32| {
        let mut d = [0u8; 32];
        d[..4].copy_from_slice(&n.to_be_bytes());
        d
    };
    let limit = sekisho_hooks::cache::VERIFIED_TOKENS as u32;
    for n in 0..limit {
        cache.remember_token(digest(n), &kid, claims(exp), now);
    }
    assert_eq!(cache.token_sweeps(), 0, "nothing is swept until it is full");
    // Twice the limit again, all live and all in one second: one sweep, not
    // one per insert, and the size holds.
    for n in limit..limit * 2 {
        cache.remember_token(digest(n), &kid, claims(exp), now);
    }
    assert_eq!(cache.token_sweeps(), 1);
    assert_eq!(cache.remembered_tokens(), limit as usize);
    // A second later the next insert may sweep again.
    let later = now + time::Duration::seconds(2);
    cache.remember_token(digest(limit * 2), &kid, claims(exp), later);
    assert_eq!(cache.token_sweeps(), 2);
    assert_eq!(cache.remembered_tokens(), limit as usize);
    assert_eq!(
        cache.verified_token(digest(limit * 2), later),
        Some(claims(exp))
    );
}

fn delegated_claims(exp: i64) -> sekisho_core::delegated_token::DelegatedClaims {
    let at = OffsetDateTime::from_unix_timestamp(exp - 3600).unwrap();
    sekisho_core::delegated_token::DelegatedClaims::new(
        ISSUER,
        ISSUER,
        "0194c4f0-7b7e-7000-8000-000000000001",
        "0194c4f0-7b7e-7000-8000-000000000002",
        "0194c4f0-7b7e-7000-8000-000000000003",
        "team",
        at,
        at + time::Duration::HOUR,
    )
}

#[tokio::test]
async fn a_full_cache_of_delegated_tokens_is_swept_like_the_others() {
    let (store, sb) = sekisho_testkit::store().await;
    let alice = sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await;
    sekisho_testkit::people::session_token(&store, &sb, ISSUER, alice).await;
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    let kid = store
        .published_keys(OffsetDateTime::now_utc())
        .await
        .unwrap()[0]
        .kid
        .clone();
    let now = OffsetDateTime::now_utc();
    let exp = (now + time::Duration::hours(1)).unix_timestamp();
    let digest = |n: u32| {
        let mut d = [0u8; 32];
        d[..4].copy_from_slice(&n.to_be_bytes());
        d
    };
    let limit = sekisho_hooks::cache::VERIFIED_TOKENS as u32;
    for n in 0..limit {
        cache.remember_delegated(digest(n), &kid, delegated_claims(exp), now);
    }
    assert_eq!(cache.remembered_delegated(), limit as usize);
    assert_eq!(cache.token_sweeps(), 0, "nothing is swept until it is full");
    // Twice the limit again, all live and all in one second: one sweep, not
    // one per insert, and the size holds.
    for n in limit..limit * 2 {
        cache.remember_delegated(digest(n), &kid, delegated_claims(exp), now);
    }
    assert_eq!(cache.token_sweeps(), 1);
    assert_eq!(cache.remembered_delegated(), limit as usize);
    // A second later the next insert may sweep again, and drops what expired.
    let later = now + time::Duration::seconds(2);
    cache.remember_delegated(digest(limit * 2), &kid, delegated_claims(exp), later);
    assert_eq!(cache.token_sweeps(), 2);
    assert_eq!(cache.remembered_delegated(), limit as usize);
    assert!(cache.verified_delegated(digest(limit * 2), later).is_some());
    // What expired is swept from the whole cache, not only when read.
    let end = OffsetDateTime::from_unix_timestamp(exp + 5).unwrap();
    cache.remember_delegated(digest(limit * 3), &kid, delegated_claims(exp + 3600), end);
    assert_eq!(cache.remembered_delegated(), 1);
}
