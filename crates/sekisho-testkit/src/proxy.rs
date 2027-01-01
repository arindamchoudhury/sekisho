//! A proxy before a test's PostgreSQL that can fail the way networks do.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use sekisho_store::{Store, StoreOptions};
use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use crate::TestStore;

/// Passes connections on to PostgreSQL until told otherwise.
pub struct Proxy {
    port: u16,
    down: watch::Sender<bool>,
    /// How many times [`Proxy::stall`] was called.
    stalls: watch::Sender<usize>,
    refused: Arc<AtomicUsize>,
    mute: watch::Sender<bool>,
    unanswered: Arc<AtomicUsize>,
}

impl Proxy {
    /// A proxy before `store`'s server, and a handle on its database that
    /// connects through it.
    pub async fn before(store: &TestStore, options: StoreOptions) -> (Self, Store) {
        let mut url = url::Url::parse(store.database_url()).unwrap();
        let to = format!("{}:{}", url.host_str().unwrap(), url.port().unwrap());
        let proxy = Self::start(to).await;
        url.set_host(Some("127.0.0.1")).unwrap();
        url.set_port(Some(proxy.port)).unwrap();
        let through = Store::connect(url.as_str(), options).await.unwrap();
        (proxy, through)
    }

    async fn start(to: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (down, is_down) = watch::channel(false);
        let (stalls, stalled) = watch::channel(0);
        let refused = Arc::new(AtomicUsize::new(0));
        let (mute, is_mute) = watch::channel(false);
        let unanswered = Arc::new(AtomicUsize::new(0));
        let (count, count_unanswered) = (refused.clone(), unanswered.clone());
        tokio::spawn(async move {
            while let Ok((mut from, _)) = listener.accept().await {
                if *is_down.borrow() {
                    count.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                if *is_mute.borrow() {
                    count_unanswered.fetch_add(1, Ordering::Relaxed);
                    let mut is_mute = is_mute.clone();
                    tokio::spawn(async move {
                        let _ = is_mute.wait_for(|mute| !*mute).await;
                        drop(from);
                    });
                    continue;
                }
                let (to, mut cut, mut stalled) = (to.clone(), is_down.clone(), stalled.clone());
                let before = *stalled.borrow();
                tokio::spawn(async move {
                    let mut to = TcpStream::connect(to).await.unwrap();
                    tokio::select! {
                        _ = copy_bidirectional(&mut from, &mut to) => return,
                        _ = cut.wait_for(|down| *down) => return,
                        _ = stalled.wait_for(|stalls| *stalls > before) => {}
                    }
                    // Both sides stay open, and nothing passes any more.
                    let _ = cut.wait_for(|down| *down).await;
                });
            }
        });
        Self {
            port,
            down,
            stalls,
            refused,
            mute,
            unanswered,
        }
    }

    /// While `down`, cuts the connections and closes every new one at once,
    /// like a proxy whose database is gone.
    pub fn set_down(&self, down: bool) {
        self.down.send_replace(down);
    }

    /// Stops passing anything on over the connections there are, without
    /// closing them, like a NAT that forgot them. New ones work.
    pub fn stall(&self) {
        self.stalls.send_modify(|stalls| *stalls += 1);
    }

    /// While `mute`, accepts new connections and never answers on them, like a
    /// host that stopped. Those there are go on.
    pub fn set_mute(&self, mute: bool) {
        self.mute.send_replace(mute);
    }

    /// How many connections were opened while mute.
    pub fn unanswered(&self) -> usize {
        self.unanswered.load(Ordering::Relaxed)
    }

    /// How many connections were closed at once while down.
    pub fn refused(&self) -> usize {
        self.refused.load(Ordering::Relaxed)
    }
}

/// Waits until a statement waits for a lock on `table`, as one does once a
/// test holds that table.
pub async fn waits_for(store: &Store, table: &str) {
    let started = Instant::now();
    let waiting = "select exists (select from pg_locks where not granted \
         and relation = to_regclass($1) \
         and database = (select oid from pg_database where datname = current_database()))";
    while !sqlx::query_scalar::<_, bool>(waiting)
        .bind(table)
        .fetch_one(store.pool())
        .await
        .unwrap()
    {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "nothing waits for {table}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
