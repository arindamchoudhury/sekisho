//! How Sekisho connects to PostgreSQL.

mod common;

use std::future::poll_fn;
use std::pin::pin;
use std::task::Poll;
use std::time::Duration;

use sekisho_store::{ChangeKind, OwnConnection, Patience, Store, StoreOptions};
use sekisho_testkit::proxy::Proxy;
use sqlx::Connection;
use tokio_stream::StreamExt;

async fn show(store: &Store, setting: &str) -> String {
    sqlx::query_scalar("select current_setting($1)")
        .bind(setting)
        .fetch_one(store.pool())
        .await
        .unwrap()
}

/// A transaction left idle, or a lock waited on, too long ends in an error
/// instead of holding a connection: a backstop for a wait that passes
/// through Sekisho, which PostgreSQL can't see as a deadlock.
#[tokio::test]
async fn connections_bound_idle_transactions_and_lock_waits() {
    let (store, _) = common::store().await;
    assert_eq!(
        show(&store, "idle_in_transaction_session_timeout").await,
        "1min"
    );
    assert_eq!(show(&store, "lock_timeout").await, "30s");
    assert_eq!(
        store.pool().options().get_max_connections(),
        StoreOptions::default().max_connections
    );
    assert_eq!(StoreOptions::default().max_connections, 20);
}

/// A caller can be dropped while it starts a transaction: a long agent call
/// that becomes a task drops the call's work, wherever that is. sqlx 0.9.0
/// then put the connection back inside the open transaction, and later writes
/// on it reported success without being committed (sqlx#4394).
#[tokio::test]
async fn a_transaction_dropped_as_it_starts_loses_no_later_write() {
    let (store, _) = common::store().await;
    let options = StoreOptions { max_connections: 1 };
    let one = Store::connect(store.database_url(), options).await.unwrap();
    sqlx::query("create table writes (n int)")
        .execute(one.pool())
        .await
        .unwrap();
    let mut conn = one.pool().acquire().await.unwrap();
    let mut tries = 0;
    loop {
        // One step sends BEGIN and waits for the answer. When PostgreSQL
        // answers within it, there was nothing to drop: again.
        let mut begin = pin!(conn.begin());
        if poll_fn(|cx| Poll::Ready(begin.as_mut().poll(cx).is_pending())).await {
            break;
        }
        tries += 1;
        assert!(tries < 100, "each transaction started before its drop");
    }
    drop(conn);
    sqlx::query("insert into writes values (1)")
        .execute(one.pool())
        .await
        .unwrap();
    // Asked on another connection, which sees only what was committed.
    let seen: i64 = sqlx::query_scalar("select count(*) from writes")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(seen, 1, "the write is lost");
}

/// sqlx 0.9.1's own reconnecting tries again at once after most errors, so
/// the change listener does it itself.
#[tokio::test]
async fn the_change_listener_waits_between_tries_to_reconnect() {
    let (store, _) = common::store().await;
    let (proxy, through) = Proxy::before(&store, StoreOptions::default()).await;
    let mut changes = through.listen().await.unwrap();

    proxy.set_down(true);
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let tries = proxy.refused();
    assert!(
        (1..=5).contains(&tries),
        "{tries} tries to reconnect in 2.5 s"
    );
    proxy.set_down(false);

    // Changes made meanwhile are lost, so each kind is reported once.
    let mut next = async || {
        tokio::time::timeout(Duration::from_secs(20), changes.next())
            .await
            .expect("no change was reported")
            .unwrap()
    };
    for kind in ChangeKind::ALL {
        assert_eq!(next().await, kind);
    }
    sqlx::query("select pg_notify($1, 'keys')")
        .bind(sekisho_store::notify::CHANNEL)
        .execute(store.pool())
        .await
        .unwrap();
    assert_eq!(next().await, ChangeKind::Keys);
}

/// A connection can be dropped without being closed, by a NAT that forgets
/// idle ones or a database host that disappears. Nothing arrives on it then,
/// and no error either.
#[tokio::test]
async fn the_change_listener_notices_a_connection_that_went_silent() {
    let (store, _) = common::store().await;
    let (proxy, through) = Proxy::before(&store, StoreOptions::default()).await;
    let mut changes = through.listen().await.unwrap();

    proxy.stall();
    // Changes made meanwhile are lost, so each kind is reported once.
    for kind in ChangeKind::ALL {
        let reported = tokio::time::timeout(Duration::from_secs(20), changes.next())
            .await
            .expect("the silent connection was not noticed");
        assert_eq!(reported, Some(kind));
    }
    sqlx::query("select pg_notify($1, 'keys')")
        .bind(sekisho_store::notify::CHANNEL)
        .execute(store.pool())
        .await
        .unwrap();
    let next = tokio::time::timeout(Duration::from_secs(5), changes.next()).await;
    assert_eq!(
        next.expect("no change was reported"),
        Some(ChangeKind::Keys)
    );
}

/// A database host that stopped answers no new connection either. Each try is
/// given up, and the listener is back once the host is.
#[tokio::test]
async fn the_change_listener_gives_up_a_reconnect_that_hangs() {
    let (store, _) = common::store().await;
    let (proxy, through) = Proxy::before(&store, StoreOptions::default()).await;
    let mut changes = through.listen().await.unwrap();

    proxy.set_mute(true);
    proxy.stall();
    // A second try means that the first was given up.
    let tried_again = async {
        while proxy.unanswered() < 2 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), tried_again)
        .await
        .expect("the listener waits on its first try to reconnect");
    proxy.set_mute(false);
    for kind in ChangeKind::ALL {
        let reported = tokio::time::timeout(Duration::from_secs(15), changes.next()).await;
        assert_eq!(reported.expect("the listener isn't back"), Some(kind));
    }
}

/// An outage says nothing about how long the work takes, so it doesn't raise
/// the work's limit, and work that fails gets another connection.
#[tokio::test]
async fn an_outage_leaves_the_limit_of_repeated_work_alone() {
    let (store, _) = common::store().await;
    let (proxy, through) = Proxy::before(&store, StoreOptions::default()).await;
    let mut connection = OwnConnection::new(&through);
    let mut patience = Patience::new("test");
    let ask = async |store: Store, limit: Duration| {
        let asked = sqlx::query("select 1").execute(store.pool()).await;
        asked.ok().map(|_| limit)
    };
    let least = Some(Duration::from_secs(5));
    assert_eq!(connection.within(&mut patience, ask).await, least);

    proxy.set_mute(true);
    proxy.stall();
    for _ in 0..2 {
        assert_eq!(connection.within(&mut patience, ask).await, None);
    }
    // The first try may still be waiting for the old connection's check.
    assert!(proxy.unanswered() >= 1, "no new connection was tried");
    proxy.set_mute(false);
    assert_eq!(connection.within(&mut patience, ask).await, least);

    // Work doesn't go on once the shared pool is closed.
    through.pool().close().await;
    assert_eq!(connection.within(&mut patience, ask).await, None);
}

/// A connection that works isn't taken for lost after a quiet time, and still
/// brings changes.
#[tokio::test]
async fn a_quiet_change_listener_stays_connected() {
    let (store, _) = common::store().await;
    let mut changes = store.listen().await.unwrap();
    let quiet = tokio::time::timeout(Duration::from_secs(13), changes.next()).await;
    assert!(quiet.is_err(), "reported {quiet:?} without a change");
    sqlx::query("select pg_notify($1, 'keys')")
        .bind(sekisho_store::notify::CHANNEL)
        .execute(store.pool())
        .await
        .unwrap();
    let next = tokio::time::timeout(Duration::from_secs(5), changes.next()).await;
    assert_eq!(
        next.expect("no change was reported"),
        Some(ChangeKind::Keys)
    );
}

/// The listener's connection is its own: a small pool keeps every one of its
/// connections for queries.
#[tokio::test]
async fn the_change_listener_takes_none_of_the_pools_connections() {
    let (store, _) = common::store().await;
    let options = StoreOptions { max_connections: 1 };
    let one = Store::connect(store.database_url(), options).await.unwrap();
    let _changes = one.listen().await.unwrap();
    let asked = sqlx::query("select 1").execute(one.pool());
    tokio::time::timeout(Duration::from_secs(5), asked)
        .await
        .expect("the listener holds the only connection")
        .unwrap();
}

/// Closing the pool ends the stream, though the listener's connection isn't
/// the pool's.
#[tokio::test]
async fn closing_the_pool_ends_the_change_listener() {
    let (store, _) = common::store().await;
    let mut changes = store.listen().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), store.pool().close())
        .await
        .expect("the listener holds one of the pool's connections");
    let end = tokio::time::timeout(Duration::from_secs(5), changes.next()).await;
    assert_eq!(end.expect("the stream goes on"), None);
    assert!(store.listen().await.is_err());
}

/// Idle connections that went silent are replaced soon, each after a short
/// check, instead of using up the 30 s a query may wait for a connection.
#[tokio::test]
async fn a_silent_idle_connection_is_replaced_soon() {
    let (store, _) = common::store().await;
    let (proxy, through) = Proxy::before(&store, StoreOptions::default()).await;
    sqlx::query("select 1")
        .execute(through.pool())
        .await
        .unwrap();
    // The connection goes back to the pool in the background.
    while through.pool().num_idle() == 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    proxy.stall();
    let asked = sqlx::query("select 1").execute(through.pool());
    tokio::time::timeout(Duration::from_secs(5), asked)
        .await
        .expect("the query waits on the silent connection")
        .unwrap();
}

/// A query given up on a connection that went silent leaves its place in the
/// pool to a new connection soon, not when TCP gives up (sqlx#4349).
#[tokio::test]
async fn queries_given_up_on_silent_connections_cost_no_place_in_the_pool() {
    let (store, _) = common::store().await;
    let options = StoreOptions { max_connections: 3 };
    let (proxy, through) = Proxy::before(&store, options).await;
    let query = || {
        let pool = through.pool().clone();
        tokio::spawn(async move {
            let asked = sqlx::query("select pg_sleep(600)").execute(&pool);
            tokio::time::timeout(Duration::from_secs(2), asked).await
        })
    };
    let given_up = [query(), query(), query()];
    tokio::time::sleep(Duration::from_secs(1)).await;
    proxy.stall();
    for query in given_up {
        assert!(query.await.unwrap().is_err(), "the query was meant to hang");
    }
    let all = async {
        let mut held = Vec::new();
        for _ in 0..3 {
            held.push(through.pool().acquire().await.unwrap());
        }
    };
    tokio::time::timeout(Duration::from_secs(20), all)
        .await
        .expect("the given-up queries hold the pool's places");
}
