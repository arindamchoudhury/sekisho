//! Audit keys (D383) in the store: how one is made, kept, listed and revoked,
//! what each leaves in the audit store, and what offboarding says of the keys
//! a person made.

mod common;

use std::borrow::Cow;

use sekisho_core::audit::{Actor, AuditContext, AuditEvent, Credential, CredentialKind, Outcome};
use sekisho_core::audit_keys::{AUDIT_KEY_LIFE, AuditKeyId, parse_audit_token};
use sekisho_core::keys::{KeyState, hash_secret, verify_secret};
use sekisho_core::names::EnvName;
use sekisho_store::{AuditKey, EnvironmentSpec, Store, StoreError, StoreOptions, audit};
use sekisho_testkit::audit::{of, rows};
use sekisho_testkit::keys::in_a_month;
use sekisho_testkit::people;
use serde_json::json;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

/// `who` signed in with the session `s1`.
fn by(id: Uuid, email: &str) -> AuditContext {
    let session = Credential {
        kind: CredentialKind::Session,
        id: "s1".into(),
    };
    AuditContext::system().acting(Actor::person(id, email), Some(session))
}

/// A key named `name` with the usual life, made by `who`.
async fn made(store: &Store, name: &str, who: Uuid) -> AuditKey {
    store
        .create_audit_key(name, &who, None, &by(who, "maker"))
        .await
        .unwrap()
        .0
}

fn the_refusal(error: StoreError) -> (String, String) {
    match error {
        StoreError::Validation(mut fields) if fields.len() == 1 => {
            let field = fields.remove(0);
            (field.field, field.message)
        }
        other => panic!("expected one field error, got {other:?}"),
    }
}

/// Until `n` connections of this database wait for a lock.
async fn waiting(store: &Store, n: i64) {
    for _ in 0..200 {
        let now: i64 = sqlx::query_scalar(
            "select count(*) from pg_stat_activity \
             where datname = current_database() and wait_event_type = 'Lock'",
        )
        .fetch_one(store.pool())
        .await
        .unwrap();
        if now >= n {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("nobody waits for a lock");
}

/// What an audit key leaves when it reads the audit.
fn read_by_a_key(at: OffsetDateTime) -> AuditEvent {
    let key = Credential {
        kind: CredentialKind::AuditKey,
        id: "abcdefghijk2".into(),
    };
    AuditEvent::new(
        "audit.viewed",
        Outcome::Success,
        Actor::audit_key("siem"),
        at,
    )
    .with_credential(key)
}

/// The names of `audit_events`' partitions that hold a record, by an audit key
/// or anyone.
async fn partitions_with(store: &Store, actor_kind: &str) -> Vec<String> {
    sqlx::query_scalar(
        "select distinct tableoid::regclass::text from audit_events where actor_kind = $1 \
         order by 1",
    )
    .bind(actor_kind)
    .fetch_all(store.pool())
    .await
    .unwrap()
}

/// The checks of a partitioned table are each partition's own: the ones made
/// before the upgrade must take the new kinds too.
#[tokio::test]
async fn an_audit_key_can_be_an_actor_in_every_partition() {
    let (whole, _) = common::store_on_own_server().await;
    sqlx::query("create database plan6")
        .execute(whole.pool())
        .await
        .unwrap();
    let mut url = url::Url::parse(whole.database_url()).unwrap();
    url.set_path("/plan6");
    let store = Store::connect(url.as_str(), StoreOptions::default())
        .await
        .unwrap();
    let mut before = sqlx::migrate!("./migrations");
    before.migrations = Cow::Owned(
        before
            .migrations
            .iter()
            .filter(|m| m.version <= 30)
            .cloned()
            .collect(),
    );
    before.run(store.pool()).await.unwrap();
    let at = now();
    store.ensure_partitions(at).await.unwrap();
    let mut conn = store.pool().acquire().await.unwrap();
    let old = AuditEvent::new("auth.succeeded", Outcome::Success, Actor::system(), at);
    audit::record(&mut conn, &old).await.unwrap();

    sqlx::migrate!("./migrations")
        .run(store.pool())
        .await
        .unwrap();
    let later = at + Duration::days(400);
    store.ensure_partitions(later).await.unwrap();
    for when in [at, later] {
        audit::record(&mut conn, &read_by_a_key(when))
            .await
            .unwrap();
    }
    let kept = partitions_with(&store, "system").await;
    let new = partitions_with(&store, "audit_key").await;
    assert_eq!(new.len(), 2, "{new:?}");
    assert!(new.contains(&kept[0]), "{kept:?} {new:?}");

    // The checks still refuse what is no kind at all.
    for when in [at, later] {
        for (actor, credential) in [("robot", "audit_key"), ("audit_key", "robot")] {
            let refused = sqlx::query(
                "insert into audit_events (occurred_at, schema_version, event, outcome, \
                 actor_kind, credential_kind, first_seen, last_seen) \
                 values ($1, 1, 'audit.viewed', 'success', $2, $3, $1, $1)",
            )
            .bind(when)
            .bind(actor)
            .bind(credential)
            .execute(store.pool())
            .await
            .expect_err("no such kind");
            assert!(refused.to_string().contains("_kind_check"), "{refused}");
        }
    }
}

#[tokio::test]
async fn an_audit_key_is_kept_hashed_and_expires() {
    let (store, _) = common::store().await;
    let admin = people::admin(&store, "root@example.com").await;
    let ctx = by(admin, "root@example.com");
    let before = now();
    let (key, token) = store
        .create_audit_key("siem", &admin, None, &ctx)
        .await
        .unwrap();
    assert_eq!((key.name.as_str(), key.created_by), ("siem", admin));
    assert_eq!(key.revoked_at, None);
    let life = key.expires_at - before;
    assert!(life >= AUDIT_KEY_LIFE - Duration::seconds(1), "{life}");
    assert!(life < AUDIT_KEY_LIFE + Duration::minutes(1), "{life}");

    // Only the secret's hash is kept, and it verifies.
    let (id, secret) = parse_audit_token(&token).expect("an audit token");
    assert_eq!(id, key.id);
    let (found, hash) = store.find_audit_key(&id).await.unwrap().unwrap();
    assert_eq!(found, key);
    assert_eq!(hash, hash_secret(&secret));
    assert!(verify_secret(&secret, &hash));
    let row: String = sqlx::query_scalar("select row_to_json(k)::text from audit_keys k")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert!(row.contains(id.as_str()), "{row}");
    assert!(!row.contains(&secret), "{row}");

    // It works until its end, that instant not included, and once revoked it
    // is revoked and not expired.
    assert_eq!(key.state(before), KeyState::Active);
    assert_eq!(
        key.state(key.expires_at - Duration::seconds(1)),
        KeyState::Active
    );
    assert_eq!(key.state(key.expires_at), KeyState::Expired);
    store.revoke_audit_key(&id, &ctx).await.unwrap();
    let (revoked, _) = store.find_audit_key(&id).await.unwrap().unwrap();
    assert!(revoked.revoked_at.is_some());
    assert_eq!(revoked.state(key.expires_at), KeyState::Revoked);

    // A year at most, and never in the past.
    let year = now() + Duration::days(365);
    let (long, _) = store
        .create_audit_key("long", &admin, Some(year), &ctx)
        .await
        .unwrap();
    assert!((long.expires_at - year).abs() < Duration::milliseconds(1));
    for (at, message) in [
        (
            now() + Duration::days(366),
            "an audit key lasts at most 365 days",
        ),
        (now() - Duration::seconds(1), "must be in the future"),
    ] {
        let refused = store
            .create_audit_key("siem", &admin, Some(at), &ctx)
            .await
            .unwrap_err();
        assert_eq!(the_refusal(refused), ("expires_at".into(), message.into()));
    }
    let nameless = store.create_audit_key(" ", &admin, None, &ctx).await;
    assert_eq!(the_refusal(nameless.unwrap_err()).0, "name");
    assert_eq!(store.list_audit_keys().await.unwrap().len(), 2);

    let nobody = AuditKeyId::parse("abcdefghijk2").unwrap();
    assert!(store.find_audit_key(&nobody).await.unwrap().is_none());
}

#[tokio::test]
async fn two_audit_keys_may_share_a_name() {
    let (store, _) = common::store().await;
    let admin = people::admin(&store, "root@example.com").await;
    let old = made(&store, "siem", admin).await;
    let new = made(&store, "siem", admin).await;
    assert_ne!(old.id, new.id);
    // Newest first.
    assert_eq!(store.list_audit_keys().await.unwrap(), [new.clone(), old]);

    // One record each, about the key and naming it, never its hash.
    let created = of(store.pool(), "audit_key.created").await;
    assert_eq!(created.len(), 2);
    let row = &created[1];
    assert_eq!(row.actor_id, Some(admin));
    assert_eq!(row.target_kind.as_deref(), Some("audit_key"));
    assert_eq!(row.target_id.as_deref(), Some(new.id.as_str()));
    assert_eq!(row.target_name.as_deref(), Some("siem"));
    let ends = new.expires_at.format(&Rfc3339).unwrap();
    assert_eq!(
        row.detail(),
        json!({"key_id": new.id.as_str(), "expires_at": ends})
    );
}

#[tokio::test]
async fn revoking_an_audit_key_is_recorded_once() {
    let (store, _) = common::store().await;
    let admin = people::admin(&store, "root@example.com").await;
    let ctx = by(admin, "root@example.com");
    let key = made(&store, "siem", admin).await;
    store.revoke_audit_key(&key.id, &ctx).await.unwrap();
    let (first, _) = store.find_audit_key(&key.id).await.unwrap().unwrap();
    store.revoke_audit_key(&key.id, &ctx).await.unwrap();
    let (second, _) = store.find_audit_key(&key.id).await.unwrap().unwrap();
    assert_eq!(first, second);

    let revoked = of(store.pool(), "audit_key.revoked").await;
    assert_eq!(revoked.len(), 1, "{revoked:#?}");
    assert_eq!(revoked[0].target_id.as_deref(), Some(key.id.as_str()));
    assert_eq!(revoked[0].target_name.as_deref(), Some("siem"));
    assert_eq!(revoked[0].detail()["key_id"], key.id.as_str());
    assert_eq!(revoked[0].actor_id, Some(admin));

    let before = rows(store.pool()).await.len();
    let nobody = AuditKeyId::parse("abcdefghijk2").unwrap();
    let missing = store.revoke_audit_key(&nobody, &ctx).await;
    assert!(matches!(missing, Err(StoreError::NotFound)), "{missing:?}");
    assert_eq!(rows(store.pool()).await.len(), before);
}

#[tokio::test]
async fn a_disabled_admin_makes_no_audit_key() {
    let (store, _) = common::store().await;
    let admin = people::admin(&store, "root@example.com").await;
    let ctx = by(admin, "root@example.com");
    store.set_disabled(&admin, true, now(), &ctx).await.unwrap();
    let refused = store.create_audit_key("siem", &admin, None, &ctx).await;
    match refused {
        Err(StoreError::Conflict(why)) => {
            assert_eq!(why, "a disabled person can't make an audit key");
        }
        other => panic!("expected a conflict, got {other:?}"),
    }
    assert!(store.list_audit_keys().await.unwrap().is_empty());
    assert!(of(store.pool(), "audit_key.created").await.is_empty());
}

/// A key made while its maker is offboarded is either in the list the admin
/// reads, or not made.
#[tokio::test]
async fn offboarding_and_a_new_audit_key_never_miss_each_other() {
    let (store, _) = common::store().await;
    let root = people::admin(&store, "root@example.com").await;
    let ctx = by(root, "root@example.com");

    // Ada's offboarding holds her row and waits for a key of hers, which is
    // locked here. A creation then waits for the offboarding.
    let ada = people::admin(&store, "ada@example.com").await;
    let env = EnvName::parse("team").unwrap();
    store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into()],
                ..EnvironmentSpec::new(env.clone())
            },
            root,
            &ctx,
        )
        .await
        .unwrap();
    people::person(&store, "ada@example.com", &["eng"]).await;
    let (hers, _) = store
        .create_key(&env, ada, "laptop", in_a_month(), &ctx)
        .await
        .unwrap();
    let mut held = store.pool().begin().await.unwrap();
    sqlx::query("select 1 from env_keys where id = $1 for update")
        .bind(hers.id.as_str())
        .execute(&mut *held)
        .await
        .unwrap();
    let leaving = {
        let (store, ctx) = (Store::clone(&store), ctx.clone());
        tokio::spawn(async move { store.offboard(&ada, None, now(), &ctx).await })
    };
    waiting(&store, 1).await;
    let making = {
        let (store, ctx) = (Store::clone(&store), by(ada, "ada@example.com"));
        tokio::spawn(async move { store.create_audit_key("late", &ada, None, &ctx).await })
    };
    waiting(&store, 2).await;
    held.rollback().await.unwrap();
    let out = leaving.await.unwrap().unwrap();
    assert!(out.audit_keys_made.is_empty(), "{out:?}");
    let refused = making.await.unwrap();
    assert!(
        matches!(refused, Err(StoreError::Conflict(_))),
        "{refused:?}"
    );
    assert!(store.list_audit_keys().await.unwrap().is_empty());

    // The other way round: Bob's creation has made the key and waits to
    // record it, and his offboarding waits for the creation.
    let bob = people::admin(&store, "bob@example.com").await;
    let mut held = store.pool().begin().await.unwrap();
    sqlx::query("lock table audit_events in share row exclusive mode")
        .execute(&mut *held)
        .await
        .unwrap();
    let making = {
        let (store, ctx) = (Store::clone(&store), by(bob, "bob@example.com"));
        tokio::spawn(async move { store.create_audit_key("early", &bob, None, &ctx).await })
    };
    waiting(&store, 1).await;
    let leaving = {
        let (store, ctx) = (Store::clone(&store), ctx.clone());
        tokio::spawn(async move { store.offboard(&bob, None, now(), &ctx).await })
    };
    waiting(&store, 2).await;
    held.rollback().await.unwrap();
    let (key, _) = making.await.unwrap().unwrap();
    let out = leaving.await.unwrap().unwrap();
    assert_eq!(out.audit_keys_made, [key]);
}
