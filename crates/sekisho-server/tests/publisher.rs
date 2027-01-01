//! Publishing the gateway's config when the database misbehaves.

mod common;

use std::time::{Duration, Instant};

use common::{TestApp, app, app_behind_proxy, app_from, settings};
use sekisho_gateway::{build_snapshot, render};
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

/// The lock every save takes (`GATEWAY_CONFIG_LOCK` in `sekisho-store`).
const SAVE_LOCK: i64 = 0x0073_656b_6973_686f;

/// The config another replica with the same settings would build now.
async fn built_now(app: &TestApp) -> String {
    let settings = settings();
    let snapshot = build_snapshot(
        &app.store,
        &app.sb,
        &settings.hooks,
        settings.public_url.as_str(),
        settings.gateway_url.as_str(),
    )
    .await
    .unwrap();
    render(&snapshot, &settings.render)
}

/// Every saved version from `first` on, oldest first.
async fn saved_from(app: &TestApp, first: i64) -> Vec<(i64, String)> {
    let rows: Vec<(i64, Vec<u8>)> = sqlx::query_as(
        "select version, yaml_ciphertext from gateway_config where version >= $1 order by version",
    )
    .bind(first)
    .fetch_all(app.store.pool())
    .await
    .unwrap();
    rows.into_iter()
        .map(|(version, sealed)| {
            let yaml = app.sb.open(&sealed).unwrap();
            (version, String::from_utf8(yaml).unwrap())
        })
        .collect()
}

/// The save that waits for the lock: its connection, and since when.
async fn waiting_save(app: &TestApp) -> Option<(i32, String)> {
    sqlx::query_as(
        "select pid, query_start::text from pg_locks join pg_stat_activity using (pid) \
         where locktype = 'advisory' and not granted and datname = current_database() \
         and (classid::bigint << 32) | objid::bigint = $1",
    )
    .bind(SAVE_LOCK)
    .fetch_optional(app.store.pool())
    .await
    .unwrap()
}

/// Replica A (the app) reads the store, a change lands, replica B (the test)
/// saves the config with it, and only then A saves. A's config is older than
/// the newest version, so it must not become one (#61).
#[tokio::test]
async fn a_config_read_before_a_change_never_replaces_a_newer_one() {
    let app = app().await;
    app.provider_and_model().await;
    app.settled_version().await;

    // The timer has A read and render again soon; its save then waits here.
    let mut b = app.store.pool().begin().await.unwrap();
    sqlx::query("select pg_advisory_xact_lock($1)")
        .bind(SAVE_LOCK)
        .execute(&mut *b)
        .await
        .unwrap();
    let started = Instant::now();
    let held = loop {
        if let Some(held) = waiting_save(&app).await {
            break held;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "A never saves");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };

    let late = "/env/late-team/";
    let put = app.put_env("late-team", &["mock-model"]).await;
    assert_eq!(put.status, 200, "{}", put.text);
    let newer = built_now(&app).await;
    assert!(newer.contains(late));
    let b_version: i64 = sqlx::query_scalar(
        "insert into gateway_config (yaml_ciphertext) values ($1) returning version",
    )
    .bind(app.sb.seal(newer.as_bytes()))
    .fetch_one(&mut *b)
    .await
    .unwrap();
    // A didn't give up meanwhile and read again.
    assert_eq!(waiting_save(&app).await, Some(held));
    b.commit().await.unwrap();

    // A saves, then publishes the change itself: a version after B's that
    // has the next environment shows that A's held save is over.
    let put = app.put_env("last-team", &["mock-model"]).await;
    assert_eq!(put.status, 200, "{}", put.text);
    let started = Instant::now();
    let saved = loop {
        let saved = saved_from(&app, b_version).await;
        if saved.last().unwrap().1.contains("/env/last-team/") {
            break saved;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "A never published again"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    for (version, yaml) in saved {
        assert!(
            yaml.contains(late),
            "version {version} was built before B's {b_version} was"
        );
    }
}

/// The same when B saves while A is still reading: A has read the models, one
/// gets another price, B saves, and A reads on.
#[tokio::test]
async fn a_save_during_the_read_counts_too() {
    let app = app().await;
    app.provider_and_model().await;
    assert_eq!(app.put_env("a-team", &["mock-model"]).await.status, 200);
    let before = app.settled_version().await;
    let old = saved_from(&app, before).await.remove(0).1;

    let mut held = app.store.pool().begin().await.unwrap();
    sqlx::query("lock table environments in access exclusive mode")
        .execute(&mut *held)
        .await
        .unwrap();
    waits_for(&app.store, "environments").await; // A, past the models
    sqlx::query("update models set input_price_micro_usd = 7000000")
        .execute(app.store.pool())
        .await
        .unwrap();
    // What B saves only has to differ from what A is building.
    let b_version: i64 = sqlx::query_scalar(
        "insert into gateway_config (yaml_ciphertext) values ($1) returning version",
    )
    .bind(app.sb.seal(format!("{old}# B\n").as_bytes()))
    .fetch_one(app.store.pool())
    .await
    .unwrap();
    held.rollback().await.unwrap();

    let started = Instant::now();
    let saved = loop {
        let saved = saved_from(&app, b_version + 1).await;
        if saved.iter().any(|(_, yaml)| *yaml != old) {
            break saved;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the new price was not published"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    for (version, yaml) in saved {
        assert!(yaml != old, "version {version} has the price from before B");
    }
}

/// While other replicas save between every read and save of this one, and
/// changes never stop, it builds three times and then pauses, and gets its
/// config through once they stop.
#[tokio::test]
async fn saves_refused_again_and_again_are_tried_with_pauses() {
    let mut settings = settings();
    settings.republish = Duration::from_secs(3600); // only the retries count
    let app = app_from(settings).await;
    let before = app.settled_version().await;

    // Every look at the newest version finds another one confirmed. Only a
    // build's first look is kept: a refused save rolls its own back.
    for statement in [
        "create sequence confirmations",
        "create table looks (id bigint generated always as identity, \
         at timestamptz not null default clock_timestamp())",
        "create function confirmed_again() returns bigint language sql volatile \
         as $$ insert into looks default values; select nextval('confirmations') $$",
        "alter table gateway_config rename to saved_configs",
        "create view gateway_config as select version, confirmed_again() as confirmed, \
         yaml_ciphertext from (select * from saved_configs order by version desc limit 1) newest",
    ] {
        sqlx::query(statement)
            .execute(app.store.pool())
            .await
            .unwrap();
    }
    assert_eq!(app.put_env("busy-team", &[]).await.status, 200);
    let pool = app.store.pool().clone();
    let changes = tokio::spawn(async move {
        loop {
            sqlx::query("select pg_notify('sekisho_changes', 'environments')")
                .execute(&pool)
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });

    let started = Instant::now();
    let pauses: Vec<f64> = loop {
        let pauses = sqlx::query_scalar(
            "select extract(epoch from at - lag(at) over (order by id))::float8 \
             from looks order by id offset 1",
        )
        .fetch_all(app.store.pool())
        .await
        .unwrap();
        if pauses.len() >= 8 {
            break pauses;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the config was built {} times",
            pauses.len() + 1
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    // After the third build and the sixth: `retry_pause` is at least 0.5 s.
    for third in [2, 5] {
        assert!(pauses[third] >= 0.5, "no pause: {pauses:?}");
    }
    // The others follow each other at once. A busy machine may slow some.
    let least = [0, 1, 3, 4]
        .map(|n| pauses[n])
        .into_iter()
        .fold(f64::MAX, f64::min);
    assert!(least < 0.5, "fewer than three builds in a row: {pauses:?}");
    changes.abort();

    let mut back = app.store.pool().begin().await.unwrap();
    for statement in [
        "drop view gateway_config",
        "alter table saved_configs rename to gateway_config",
    ] {
        sqlx::query(statement).execute(&mut *back).await.unwrap();
    }
    back.commit().await.unwrap();
    let started = Instant::now();
    loop {
        let saved = saved_from(&app, before + 1).await;
        if saved
            .iter()
            .any(|(_, yaml)| yaml.contains("/env/busy-team/"))
        {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the change was not published"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
