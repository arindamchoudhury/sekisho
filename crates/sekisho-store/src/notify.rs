//! Change notifications between replicas, over PostgreSQL `LISTEN/NOTIFY`.

use std::pin::pin;
use std::time::Duration;

use sqlx::postgres::{PgListener, PgNotification, PgPoolOptions};
use sqlx::{Acquire, Connection, PgConnection, PgPool};
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_stream::Stream;
use tokio_stream::wrappers::ReceiverStream;

use crate::patience::retry_pause;
use crate::{Result, Store, limited};

/// The PostgreSQL channel every change is announced on.
pub const CHANNEL: &str = "sekisho_changes";

/// What changed. Listeners reload that kind of data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    Providers,
    Models,
    Environments,
    Keys,
    Budgets,
    /// Users, their groups, admin marks, disabling and refusals.
    Users,
    /// A session ended.
    Sessions,
    /// Signing keys were made or deleted.
    SigningKeys,
    /// Catalog sources, syncs, entries, revisions, quarantine and registry
    /// credentials.
    Catalog,
    /// MCP servers' sign-in modes and admins' OAuth clients, which change
    /// the gateway config.
    McpServers,
    /// People's MCP connections, which don't.
    McpConnections,
    /// Agents, who may Run, Call and Manage them, and their A2A links
    /// (D334, D335), and the tools agents may call: what probes saw of
    /// servers' tools and the grants for them (D339, D340).
    Agents,
}

impl ChangeKind {
    pub const ALL: [ChangeKind; 12] = [
        ChangeKind::Providers,
        ChangeKind::Models,
        ChangeKind::Environments,
        ChangeKind::Keys,
        ChangeKind::Budgets,
        ChangeKind::Users,
        ChangeKind::Sessions,
        ChangeKind::SigningKeys,
        ChangeKind::Catalog,
        ChangeKind::McpServers,
        ChangeKind::McpConnections,
        ChangeKind::Agents,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ChangeKind::Providers => "providers",
            ChangeKind::Models => "models",
            ChangeKind::Environments => "environments",
            ChangeKind::Keys => "keys",
            ChangeKind::Budgets => "budgets",
            ChangeKind::Users => "users",
            ChangeKind::Sessions => "sessions",
            ChangeKind::SigningKeys => "signing_keys",
            ChangeKind::Catalog => "catalog",
            ChangeKind::McpServers => "mcp_servers",
            ChangeKind::McpConnections => "mcp_connections",
            ChangeKind::Agents => "agents",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// Announces `kind` from inside a transaction. PostgreSQL delivers it only if
/// the transaction commits, so a rolled-back write announces nothing.
pub async fn notify(conn: &mut PgConnection, kind: ChangeKind) -> Result<()> {
    sqlx::query("select pg_notify($1, $2)")
        .bind(CHANNEL)
        .bind(kind.as_str())
        .execute(conn)
        .await?;
    Ok(())
}

impl Store {
    /// Streams changes committed by any replica. Notifications sent while the
    /// listening connection is down are lost, so after it reconnects every
    /// kind is reported once and listeners reload everything. A connection
    /// that went silent is noticed within [`QUIET`] and [`LISTEN_LIMIT`]
    /// together, 10 s.
    ///
    /// The stream has a connection of its own besides the pool's, and ends
    /// when the pool is closed.
    pub async fn listen(&self) -> Result<impl Stream<Item = ChangeKind> + Send + Unpin + 'static> {
        if self.pool.is_closed() {
            return Err(sqlx::Error::PoolClosed.into());
        }
        let listener = subscribe(&self.pool).await?;
        let (tx, rx) = mpsc::channel(64);
        tokio::spawn(forward(self.pool.clone(), listener, tx));
        Ok(ReceiverStream::new(rx))
    }
}

/// How long a listening connection may be quiet before it is asked whether it
/// still works.
const QUIET: Duration = Duration::from_secs(5);

/// How long that answer may take, and how long connecting and subscribing may.
const LISTEN_LIMIT: Duration = Duration::from_secs(5);

/// A new listener on a new connection: one whose `LISTEN` failed can lose
/// notifications when it is used again (sqlx#4592).
async fn subscribe(pool: &PgPool) -> Result<PgListener, sqlx::Error> {
    // A `PgListener` takes its connection from a pool. This one is its own:
    // dropping a listener whose connection went silent holds that connection
    // until TCP gives up, which would take a place in the shared pool.
    let own = PgPoolOptions::new()
        .max_connections(1)
        .max_lifetime(None)
        .idle_timeout(None)
        .connect_lazy_with((*pool.connect_options()).clone());
    let connect = async {
        let mut listener = PgListener::connect_with(&own).await?;
        // `forward` reconnects: sqlx 0.9.1 tries again without a pause after
        // most errors.
        listener.eager_reconnect(false);
        listener.listen(CHANNEL).await?;
        Ok(listener)
    };
    limited(LISTEN_LIMIT, "couldn't connect and subscribe", connect).await
}

/// The next notification, or `None` when the connection was closed. A quiet
/// connection is asked for an answer now and then: one that was dropped
/// without being closed, by a NAT or a host that disappeared, never reports
/// an error.
async fn receive(listener: &mut PgListener) -> Result<Option<PgNotification>, sqlx::Error> {
    loop {
        // Giving up waiting loses nothing: sqlx takes only whole messages
        // from its buffer. The ping keeps the notifications it meets.
        if let Ok(received) = timeout(QUIET, listener.try_recv()).await {
            return received;
        }
        let ping = async { listener.acquire().await?.ping().await };
        limited(LISTEN_LIMIT, "the connection didn't answer", ping).await?;
    }
}

/// Runs until the stream is dropped or the pool is closed.
async fn forward(pool: PgPool, mut listener: PgListener, tx: mpsc::Sender<ChangeKind>) {
    let mut closed = pin!(pool.close_event());
    loop {
        let received = tokio::select! {
            () = tx.closed() => return,
            () = &mut closed => return,
            received = receive(&mut listener) => received,
        };
        let kinds = match received {
            Ok(Some(n)) => ChangeKind::parse(n.payload()).into_iter().collect(),
            // The connection is lost, or listening failed. Only a lost
            // connection's first try to reconnect comes at once.
            lost => {
                let mut wait = false;
                if let Err(error) = lost {
                    tracing::warn!(%error, "change listener failed; reconnecting");
                    wait = true;
                }
                listener = loop {
                    if pool.is_closed() {
                        return;
                    }
                    if wait {
                        tokio::select! {
                            () = tx.closed() => return,
                            () = tokio::time::sleep(retry_pause()) => {}
                        }
                    }
                    match subscribe(&pool).await {
                        Ok(listener) => break listener,
                        Err(error) => tracing::warn!(%error, "change listener reconnect failed"),
                    }
                    wait = true;
                };
                ChangeKind::ALL.to_vec()
            }
        };
        for kind in kinds {
            if tx.send(kind).await.is_err() {
                return;
            }
        }
    }
}
