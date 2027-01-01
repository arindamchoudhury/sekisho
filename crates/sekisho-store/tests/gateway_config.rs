mod common;

use std::collections::HashSet;
use std::time::Duration;

use sekisho_core::secret_box::SecretBox;
use sekisho_store::{Saved, Store, StoreError};

const LIMIT: Duration = Duration::from_secs(60);

/// Saves `yaml` as a replica does that no other one gets ahead of.
async fn save(store: &Store, sb: &SecretBox, yaml: &str) -> i64 {
    let mark = store.gateway_config_mark().await.unwrap();
    match store
        .save_gateway_config(sb, yaml, mark, LIMIT)
        .await
        .unwrap()
    {
        Saved::Newest(version) => version,
        Saved::Stale => panic!("another version was saved meanwhile"),
    }
}

#[tokio::test]
async fn versions_change_only_with_content() {
    let (store, sb) = common::store().await;
    assert_eq!(store.gateway_config_after(&sb, 0).await.unwrap(), None);
    let v1 = save(&store, &sb, "binds: []\n").await;
    assert!(v1 > 0);
    assert_eq!(save(&store, &sb, "binds: []\n").await, v1); // same content
    let v2 = save(&store, &sb, "binds: [] # changed\n").await;
    assert!(v2 > v1);
    assert_eq!(save(&store, &sb, "binds: []\n").await, v2 + 1); // back again is a change
    let latest = v2 + 1;

    assert_eq!(
        store.gateway_config_after(&sb, 0).await.unwrap(),
        Some((latest, "binds: []\n".into()))
    );
    assert_eq!(
        store
            .gateway_config_after(&sb, v1)
            .await
            .unwrap()
            .unwrap()
            .0,
        latest
    ); // newest, not next
    assert_eq!(store.gateway_config_after(&sb, latest).await.unwrap(), None);
    // An agent ahead of the database (re-created since) gets the newest too.
    assert_eq!(
        store.gateway_config_after(&sb, latest + 5).await.unwrap(),
        Some((latest, "binds: []\n".into()))
    );
}

/// Replica A reads the store, a change lands, B reads and saves, and A saves
/// last: its config is older than the newest version (#61).
#[tokio::test]
async fn a_config_from_before_another_save_is_refused() {
    let (store, sb) = common::store().await;
    save(&store, &sb, "binds: [] # first\n").await;
    let a = store.gateway_config_mark().await.unwrap();
    let newer = save(&store, &sb, "binds: [] # with the change\n").await;
    let refused = store
        .save_gateway_config(&sb, "binds: [] # without it\n", a, LIMIT)
        .await
        .unwrap();
    assert_eq!(refused, Saved::Stale);
    assert_eq!(
        store.gateway_config_after(&sb, 0).await.unwrap(),
        Some((newer, "binds: [] # with the change\n".into()))
    );
    // Two replicas that built the same change don't get in each other's way.
    let same = store
        .save_gateway_config(&sb, "binds: [] # with the change\n", a, LIMIT)
        .await
        .unwrap();
    assert_eq!(same, Saved::Newest(newer));
    // Built again, from a new read, it is saved.
    assert_eq!(save(&store, &sb, "binds: [] # again\n").await, newer + 1);
}

/// A reads a state that is undone again before B reads the store. B finds the
/// newest version is right as it is and saves no new one, and A's config is
/// the older one all the same.
#[tokio::test]
async fn a_config_from_before_the_newest_was_confirmed_is_refused() {
    let (store, sb) = common::store().await;
    let newest = save(&store, &sb, "binds: []\n").await;
    let a = store.gateway_config_mark().await.unwrap();
    assert_eq!(save(&store, &sb, "binds: []\n").await, newest);
    let refused = store
        .save_gateway_config(&sb, "binds: [] # undone since\n", a, LIMIT)
        .await
        .unwrap();
    assert_eq!(refused, Saved::Stale);
    assert_eq!(
        store.gateway_config_after(&sb, 0).await.unwrap(),
        Some((newest, "binds: []\n".into()))
    );
}

/// The same when it is A that confirms, after B did and before B saves what it
/// read in between: A's read ended last, so B's config is the older one.
#[tokio::test]
async fn a_late_confirmation_refuses_an_older_config_too() {
    let (store, sb) = common::store().await;
    let newest = save(&store, &sb, "binds: []\n").await;
    let a = store.gateway_config_mark().await.unwrap();
    save(&store, &sb, "binds: []\n").await;
    let b = store.gateway_config_mark().await.unwrap();
    let confirmed = store.save_gateway_config(&sb, "binds: []\n", a, LIMIT);
    assert_eq!(confirmed.await.unwrap(), Saved::Newest(newest));
    let refused = store.save_gateway_config(&sb, "binds: [] # undone since\n", b, LIMIT);
    assert_eq!(refused.await.unwrap(), Saved::Stale);
}

/// A replica whose mark is of versions that are gone, as after a restore.
#[tokio::test]
async fn a_mark_from_another_database_is_refused() {
    let (store, sb) = common::store().await;
    let empty = store.gateway_config_mark().await.unwrap();
    save(&store, &sb, "binds: []\n").await;
    let mark = store.gateway_config_mark().await.unwrap();
    assert_eq!(
        store
            .save_gateway_config(&sb, "binds: [] # old\n", empty, LIMIT)
            .await
            .unwrap(),
        Saved::Stale
    );
    sqlx::query("delete from gateway_config")
        .execute(store.pool())
        .await
        .unwrap();
    assert_eq!(
        store
            .save_gateway_config(&sb, "binds: [] # old\n", mark, LIMIT)
            .await
            .unwrap(),
        Saved::Stale
    );
}

/// However many replicas save at once, each from a store that changed since
/// the others read it, one of them gets through every time.
#[tokio::test]
async fn of_many_different_saves_one_always_succeeds() {
    let (store, sb) = common::store().await;
    for round in 0..5 {
        let mark = store.gateway_config_mark().await.unwrap();
        let tasks: Vec<_> = (0..8)
            .map(|replica| {
                let (store, sb) = (store.clone(), sb.clone());
                tokio::spawn(async move {
                    let yaml = format!("binds: [] # {round} {replica}\n");
                    store.save_gateway_config(&sb, &yaml, mark, LIMIT).await
                })
            })
            .collect();
        let mut saved = 0;
        for task in tasks {
            if let Saved::Newest(_) = task.await.unwrap().unwrap() {
                saved += 1;
            }
        }
        assert_eq!(saved, 1, "round {round}");
    }
}

/// Rendered configs carry decrypted provider keys, so they are sealed like
/// the keys themselves.
#[tokio::test]
async fn configs_are_sealed_at_rest() {
    let (store, sb) = common::store().await;
    let yaml = "binds: []\n# backendAuth: sk-provider-secret-123\n";
    let version = save(&store, &sb, yaml).await;
    let rows: Vec<String> = sqlx::query_scalar("select row_to_json(g)::text from gateway_config g")
        .fetch_all(store.pool())
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert!(
        !rows[0].contains("sk-provider-secret-123") && !rows[0].contains("binds"),
        "{}",
        rows[0]
    );
    assert_eq!(
        store.gateway_config_after(&sb, 0).await.unwrap(),
        Some((version, yaml.into()))
    );

    // Another encryption key can't read it.
    let other = SecretBox::from_base64_key("CAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAg=").unwrap();
    assert!(matches!(
        store.gateway_config_after(&other, 0).await,
        Err(StoreError::Secret(_))
    ));
}

/// The versions that are stored, oldest first.
async fn stored(store: &Store) -> Vec<i64> {
    sqlx::query_scalar("select version from gateway_config order by version")
        .fetch_all(store.pool())
        .await
        .unwrap()
}

/// An older version may hold a provider key that was replaced since (#65).
#[tokio::test]
async fn only_the_newest_version_is_kept() {
    let (store, sb) = common::store().await;
    let first = save(&store, &sb, "binds: [] # old key\n").await;
    let latest = save(&store, &sb, "binds: [] # new key\n").await;
    assert_eq!(stored(&store).await, [latest]);
    // An agent that has the deleted version still gets the newest.
    assert_eq!(
        store.gateway_config_after(&sb, first).await.unwrap(),
        Some((latest, "binds: [] # new key\n".into()))
    );
}

/// Older versions that an earlier release kept go at the first save, also if
/// the config hasn't changed since.
#[tokio::test]
async fn a_save_of_the_same_config_deletes_older_versions_too() {
    let (store, sb) = common::store().await;
    for yaml in ["binds: [] # old key\n", "binds: []\n"] {
        sqlx::query("insert into gateway_config (yaml_ciphertext) values ($1)")
            .bind(sb.seal(yaml.as_bytes()))
            .execute(store.pool())
            .await
            .unwrap();
    }
    let newest = stored(&store).await[1];
    assert_eq!(save(&store, &sb, "binds: []\n").await, newest);
    assert_eq!(stored(&store).await, [newest]);
}

/// A table that was copied without its sequence counts from 1 again.
#[tokio::test]
async fn a_version_with_a_higher_number_is_deleted_too() {
    let (store, sb) = common::store().await;
    sqlx::query(
        "insert into gateway_config (version, yaml_ciphertext) overriding system value \
         values (1000, $1)",
    )
    .bind(sb.seal(b"binds: [] # old key\n"))
    .execute(store.pool())
    .await
    .unwrap();
    let newest = save(&store, &sb, "binds: [] # new key\n").await;
    assert!(newest < 1000);
    assert_eq!(stored(&store).await, [newest]);
    assert_eq!(
        store.gateway_config_after(&sb, 1000).await.unwrap(),
        Some((newest, "binds: [] # new key\n".into()))
    );
}

#[tokio::test]
async fn concurrent_saves_of_one_config_make_one_version() {
    let (store, sb) = common::store().await;
    let tasks: Vec<_> = (0..10)
        .map(|_| {
            let s = store.clone();
            let sb = sb.clone();
            tokio::spawn(async move {
                let mark = s.gateway_config_mark().await.unwrap();
                s.save_gateway_config(&sb, "binds: [] # replicas\n", mark, LIMIT)
                    .await
            })
        })
        .collect();
    let mut versions = HashSet::new();
    for t in tasks {
        match t.await.unwrap().unwrap() {
            Saved::Newest(version) => versions.insert(version),
            Saved::Stale => panic!("the newest version holds the same config"),
        };
    }
    assert_eq!(versions.len(), 1);
    let count: i64 = sqlx::query_scalar("select count(*) from gateway_config")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(count, 1);
}
