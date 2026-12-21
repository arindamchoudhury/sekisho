//! The two throwaway stores: the plain one has no extension, and the
//! TimescaleDB one has the Apache-2.0 build, preloaded, with its telemetry
//! off.

use sekisho_testkit::{store, store_with_timescaledb};

#[tokio::test]
async fn timescaledb_store_has_the_extension() {
    let (store, _) = store_with_timescaledb().await;

    let version: String =
        sqlx::query_scalar("select extversion from pg_extension where extname = 'timescaledb'")
            .fetch_one(store.pool())
            .await
            .expect("the timescaledb extension is created");
    assert!(version.starts_with("2.32."), "extension version {version}");

    let telemetry: String = sqlx::query_scalar("show timescaledb.telemetry_level")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(telemetry, "off");

    let license: String = sqlx::query_scalar("show timescaledb.license")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(
        license, "apache",
        "the -oss build allows only Apache-2.0 code"
    );
}

#[tokio::test]
async fn plain_store_has_no_extension() {
    let (store, _) = store().await;

    let rows: Vec<String> =
        sqlx::query_scalar("select extname from pg_extension where extname = 'timescaledb'")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert!(rows.is_empty(), "plain postgres has {rows:?}");
}
