//! How long repeated work on the database may take before it is given up,
//! such as reloading the auth cache or saving the gateway's config.

use std::time::Duration;

use rand::RngExt;
use sqlx::{AssertSqlSafe, PgConnection};
use tokio::time::{Instant, timeout};

use crate::{Result, Store};

/// How long getting a working connection may take. It never grows: an outage
/// says nothing about how long the work takes. It has room for finding the
/// idle connection dead and for opening a new one.
const CONNECT_LIMIT: Duration = Duration::from_secs(5);

/// The work's first limit, and its least.
const LEAST: Duration = Duration::from_secs(5);

/// The work's greatest limit.
pub(crate) const MOST: Duration = Duration::from_secs(300);

/// How much later than the caller PostgreSQL gives up, so that the caller
/// always sees its own limit run out and raises it.
const SERVER_MARGIN: Duration = Duration::from_secs(1);

/// The limit of one kind of repeated work. A connection that went silent
/// answers nothing, and the work must not wait on it for ever. But a fixed
/// limit would keep a large install, whose work takes longer, from ever
/// finishing, so the limit doubles each time it runs out, and a success sets
/// it to three times what the work took.
#[derive(Debug)]
pub struct Patience {
    what: &'static str,
    limit: Duration,
}

impl Patience {
    /// For `what`, as the log names it.
    pub fn new(what: &'static str) -> Self {
        Self { what, limit: LEAST }
    }

    async fn run<T, F>(
        &mut self,
        store: &Store,
        work: impl FnOnce(Store, Duration) -> F,
    ) -> Option<T>
    where
        F: Future<Output = Option<T>>,
    {
        let what = self.what;
        match timeout(CONNECT_LIMIT, store.pool().acquire()).await {
            Ok(Ok(connection)) => drop(connection),
            Ok(Err(error)) => {
                tracing::warn!(%error, "{what}: no connection to the database");
                return None;
            }
            Err(_) => {
                tracing::warn!(limit = ?CONNECT_LIMIT, "{what}: no working connection to the database in time");
                return None;
            }
        }
        let started = Instant::now();
        if let Ok(done) = timeout(self.limit, work(store.clone(), self.limit)).await {
            if done.is_some() {
                self.took(started.elapsed());
            }
            return done;
        }
        tracing::warn!(limit = ?self.limit, "{what}: given up, since the database took too long");
        self.ran_out();
        None
    }

    fn took(&mut self, time: Duration) {
        self.limit = (time * 3).clamp(LEAST, MOST);
    }

    fn ran_out(&mut self) {
        self.limit = (self.limit * 2).min(MOST);
    }
}

/// A connection for one task's repeated work, outside the pool the requests
/// use: however busy they are, the work never waits behind them. One task
/// uses it, for one piece of work at a time, and that work must need only one
/// connection at once.
#[derive(Debug)]
pub struct OwnConnection {
    shared: Store,
    own: Store,
}

impl OwnConnection {
    /// Connects to `store`'s database when first used.
    pub fn new(store: &Store) -> Self {
        Self {
            shared: store.clone(),
            own: store.with_own_pool(),
        }
    }

    /// Runs `work` within `patience`'s limit, once the connection works. It is
    /// given a handle that uses this connection, and its limit. `None` when
    /// there was no connection in time, when the limit ran out (both are
    /// logged), when the work itself failed or when `store`'s pool closed.
    pub async fn within<T, F>(
        &mut self,
        patience: &mut Patience,
        work: impl FnOnce(Store, Duration) -> F,
    ) -> Option<T>
    where
        F: Future<Output = Option<T>>,
    {
        let mut closed = self.shared.pool().close_event();
        let done = closed.do_until(patience.run(&self.own, work)).await;
        let done = done.ok().flatten();
        if done.is_none() {
            // The next try gets a new connection. This one may have gone
            // silent, and sqlx closes it only once what it still had to send
            // is sent, which can take until TCP gives up.
            self.own = self.shared.with_own_pool();
        }
        done
    }
}

/// The pause before something that failed is tried again: about a second, a
/// little different each time, so replicas don't all try at once.
pub fn retry_pause() -> Duration {
    Duration::from_millis(rand::rng().random_range(500..=1500))
}

/// Has PostgreSQL end the transaction, and the session with it, a little
/// after `limit`. Work that was given up, or whose connection went silent,
/// then holds no lock. It must come after the transaction's isolation level
/// is set.
pub(crate) async fn limit_transaction(tx: &mut PgConnection, limit: Duration) -> Result<()> {
    let ms = (limit + SERVER_MARGIN).as_millis();
    let set = format!("set local transaction_timeout = {ms}");
    // The text changes with the limit, so it isn't worth preparing.
    sqlx::query(AssertSqlSafe(set))
        .persistent(false)
        .execute(tx)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limit_grows_until_slow_work_fits_and_then_follows_it() {
        let mut patience = Patience::new("test");
        assert_eq!(patience.limit, Duration::from_secs(5));
        patience.ran_out();
        patience.ran_out();
        assert_eq!(patience.limit, Duration::from_secs(20));
        patience.took(Duration::from_secs(12));
        assert_eq!(patience.limit, Duration::from_secs(36));
        patience.took(Duration::from_millis(40));
        assert_eq!(patience.limit, LEAST);
        for _ in 0..20 {
            patience.ran_out();
        }
        assert_eq!(patience.limit, MOST);
    }

    #[test]
    fn a_retry_waits_about_a_second() {
        for _ in 0..100 {
            let pause = retry_pause().as_millis();
            assert!((500..=1500).contains(&pause), "{pause} ms");
        }
    }
}
