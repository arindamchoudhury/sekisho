//! When keys were last used (D407).

mod common;

use std::time::Duration as StdDuration;

use sekisho_core::audit::AuditContext;
use sekisho_core::keys::{EnvKeyId, generate_key};
use sekisho_core::names::EnvName;
use sekisho_store::{ChangeKind, EnvironmentSpec};
use sekisho_testkit::TestStore;
use sekisho_testkit::keys::in_a_month;
use time::{Date, Month};
use tokio_stream::StreamExt;

fn system() -> AuditContext {
    AuditContext::system()
}

fn january(day: u8) -> Date {
    Date::from_calendar_date(2027, Month::January, day).unwrap()
}

/// A store with two of Ada's keys.
async fn two_keys() -> (TestStore, EnvKeyId, EnvKeyId) {
    let (store, _) = common::store().await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let team = EnvName::parse("team").unwrap();
    store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into()],
                ..EnvironmentSpec::new(team.clone())
            },
            ada,
            &system(),
        )
        .await
        .unwrap();
    let mut ids = Vec::new();
    for name in ["a", "b"] {
        let (key, _) = store
            .create_key(&team, ada, name, in_a_month(), &system())
            .await
            .unwrap();
        assert_eq!(key.last_used_on, None, "a new key was never used");
        ids.push(key.id);
    }
    let b = ids.pop().unwrap();
    (store, ids.pop().unwrap(), b)
}

async fn day_of(store: &TestStore, id: &EnvKeyId) -> Option<Date> {
    let (key, _) = store.find_key(id).await.unwrap().unwrap();
    key.last_used_on
}

#[tokio::test]
async fn the_last_day_a_key_was_used_is_kept() {
    let (store, a, b) = two_keys().await;
    let first = january(2);
    let left = store
        .record_key_uses(&[(a.clone(), first), (b.clone(), january(5))])
        .await
        .unwrap();
    assert_eq!(left, []);
    assert_eq!(day_of(&store, &a).await, Some(first));
    assert_eq!(day_of(&store, &b).await, Some(january(5)));
    // Each list shows it.
    let listed = store
        .list_keys(&EnvName::parse("team").unwrap())
        .await
        .unwrap();
    assert!(listed.iter().all(|k| k.last_used_on.is_some()));

    // A later day replaces it; an earlier one, from a replica that was slow
    // to save, doesn't.
    store
        .record_key_uses(&[(a.clone(), january(3)), (b.clone(), january(4))])
        .await
        .unwrap();
    assert_eq!(day_of(&store, &a).await, Some(january(3)));
    assert_eq!(day_of(&store, &b).await, Some(january(5)));
}

/// At most one write per key and day, whatever a replica sends.
#[tokio::test]
async fn the_same_day_again_writes_nothing() {
    let (store, a, _) = two_keys().await;
    let day = january(2);
    let version = async || -> String {
        sqlx::query_scalar("select xmin::text from env_keys where id = $1")
            .bind(a.as_str())
            .fetch_one(store.pool())
            .await
            .unwrap()
    };
    store.record_key_uses(&[(a.clone(), day)]).await.unwrap();
    let written = version().await;
    store.record_key_uses(&[(a.clone(), day)]).await.unwrap();
    assert_eq!(version().await, written);
}

/// The hooks don't judge a key by its last use, so saving it makes no replica
/// reload.
#[tokio::test]
async fn saving_uses_tells_no_replica() {
    let (store, a, b) = two_keys().await;
    let mut changes = store.listen().await.unwrap();
    store
        .record_key_uses(&[(a.clone(), january(2))])
        .await
        .unwrap();
    store.revoke_key(&b, &system()).await.unwrap();
    let heard = tokio::time::timeout(StdDuration::from_secs(5), changes.next()).await;
    assert_eq!(heard.unwrap(), Some(ChangeKind::Keys), "the revocation");
    let more = tokio::time::timeout(StdDuration::from_millis(300), changes.next()).await;
    assert!(more.is_err(), "one change was told of, not {more:?} too");
}

#[tokio::test]
async fn a_key_being_changed_is_left_for_the_next_time() {
    let (store, a, b) = two_keys().await;
    let day = january(2);
    let mut changing = store.pool().begin().await.unwrap();
    sqlx::query("update env_keys set suspended = true where id = $1")
        .bind(a.as_str())
        .execute(&mut *changing)
        .await
        .unwrap();
    // A key that isn't there any more is nobody's to save.
    let gone = generate_key().id;
    let uses = [(a.clone(), day), (b.clone(), day), (gone, day)];
    let left = tokio::time::timeout(StdDuration::from_secs(5), store.record_key_uses(&uses))
        .await
        .expect("it doesn't wait for the change")
        .unwrap();
    assert_eq!(left, [(a.clone(), day)]);
    assert_eq!(day_of(&store, &b).await, Some(day));
    changing.commit().await.unwrap();
    assert_eq!(store.record_key_uses(&left).await.unwrap(), []);
    assert_eq!(day_of(&store, &a).await, Some(day));
}
