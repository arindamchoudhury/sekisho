//! Publishing the gateway's config when the database misbehaves.

mod common;

use std::time::{Duration, Instant};

use common::app_behind_proxy;
use sekisho_testkit::proxy::waits_for;

/// A save whose connection goes silent is given up, here and in PostgreSQL,
/// where it holds the lock every replica's save needs, and is tried again.
#[tokio::test]
async fn a_save_that_hangs_is_given_up_and_tried_again() {
    let (app, proxy) = app_behind_proxy().await;
    let before = app.settled_version().await;
    let latest = async || -> i64 {
        sqlx::query_scalar("select coalesce(max(version), 0) from gateway_config")
            .fetch_one(app.store.pool())
            .await
            .unwrap()
    };
    assert_eq!(latest().await, before);

    // Holds the next save in its query until the connection is silent.
    let mut held = app.store.pool().begin().await.unwrap();
    sqlx::query("lock table gateway_config in access exclusive mode")
        .execute(&mut *held)
        .await
        .unwrap();
    assert_eq!(app.put_env("data-team", &[]).await.status, 200);
    waits_for(&app.store, "gateway_config").await;
    proxy.stall();
    held.rollback().await.unwrap();

    let started = Instant::now();
    while latest().await == before {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the change was not published"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
