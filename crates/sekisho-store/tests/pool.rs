//! How Sekisho connects to PostgreSQL.

mod common;

use std::future::poll_fn;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::Poll;
use std::time::Duration;

use sekisho_store::{ChangeKind, Store, StoreOptions};
use sqlx::Connection;
use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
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

/// Passes connections on to PostgreSQL. While `down`, it cuts them and closes
/// every new one at once, like a proxy whose database is gone.
struct Proxy {
    port: u16,
    down: watch::Sender<bool>,
    closed: Arc<AtomicUsize>,
}

impl Proxy {
    async fn start(to: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (down, is_down) = watch::channel(false);
        let closed = Arc::new(AtomicUsize::new(0));
        let count = closed.clone();
        tokio::spawn(async move {
            while let Ok((mut from, _)) = listener.accept().await {
                if *is_down.borrow() {
                    count.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let (to, mut cut) = (to.clone(), is_down.clone());
                tokio::spawn(async move {
                    let mut to = TcpStream::connect(to).await.unwrap();
                    tokio::select! {
                        _ = copy_bidirectional(&mut from, &mut to) => {}
                        _ = cut.wait_for(|down| *down) => {}
                    }
                });
            }
        });
        Self { port, down, closed }
    }
}

/// sqlx 0.9.1's own reconnecting tries again at once after most errors, so
/// the change listener does it itself.
#[tokio::test]
async fn the_change_listener_waits_between_tries_to_reconnect() {
    let (store, _) = common::store().await;
    let mut url = url::Url::parse(store.database_url()).unwrap();
    let to = format!("{}:{}", url.host_str().unwrap(), url.port().unwrap());
    let proxy = Proxy::start(to).await;
    url.set_host(Some("127.0.0.1")).unwrap();
    url.set_port(Some(proxy.port)).unwrap();
    let through = Store::connect(url.as_str(), StoreOptions::default())
        .await
        .unwrap();
    let mut changes = through.listen().await.unwrap();

    proxy.down.send_replace(true);
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let tries = proxy.closed.load(Ordering::Relaxed);
    assert!(
        (1..=5).contains(&tries),
        "{tries} tries to reconnect in 2.5 s"
    );
    proxy.down.send_replace(false);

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
