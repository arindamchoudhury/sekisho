//! Sekisho's PostgreSQL store, shared by every replica.
//!
//! Each write that changes what the gateway or the hooks see announces a
//! [`ChangeKind`] in the same transaction (see [`notify`]).

pub mod address;
mod agent_keys;
mod agents;
pub mod audit;
mod audit_keys;
mod budgets;
mod catalog;
mod consents;
mod dex_tokens;
mod environments;
mod error;
mod gateway_config;
mod groups;
mod install;
mod key_life;
mod key_limits;
mod key_uses;
mod keys;
mod lost_access;
mod mcp;
pub mod model_calls;
mod models;
pub mod notify;
mod oauth_clients;
mod oauth_state;
mod offboarding;
mod patience;
mod providers;
pub mod replicas;
mod sessions;
mod setup_links;
mod signing_keys;
mod tool_grants;
mod users;
pub mod webhooks;

use std::sync::Arc;
use std::time::Duration;

use sekisho_core::audit::AuditContext;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{Connection, PgConnection, PgPool};
use tokio::sync::Semaphore;

use crate::address::OwnAddresses;
use crate::audit::query::{AUDIT_DELAY, HeldBack};

pub use agents::Agent;
pub use audit::RetentionReport;
pub use audit_keys::AuditKey;
pub use budgets::{Budget, BudgetScope, BudgetStatus, Charged, NewBudget};
pub use catalog::{
    Applied, Entry, EntryKey, FileMeta, FoundEntry, GitMode, GitModeSettings, NewSource,
    Quarantine, QuarantineRecord, ResolveError, Revision, Source, SourcePatch, SyncFound,
    SyncOutcome, SyncOutcomeKind, SyncRecord, SyncReport, SyncSummary, ToolkitMember,
};
pub use consents::{CONSENT_LIFETIME, Consent, ConsentAbout, NewConsent, consent_event};
pub use dex_tokens::{
    DEX_EXCHANGE_LIMIT, DexTokenLock, DexTokenSeen, IDP_CHECK_EVERY, SignedInVia,
};
pub use environments::{Delivered, EffectiveDefaults, EnvEntry, Environment, EnvironmentSpec};
pub use error::{FieldError, StoreError};
pub use gateway_config::{ConfigMark, Saved};
pub use install::{GatewaySecrets, LegalHold, LogLevel, PackageRegistries, Retention};
pub use key_limits::{LimitEntry, LimitTools, LimitsSpec, LimitsView};
pub use keys::{AuthSnapshot, EnvAccess, EnvKey, EnvModel};
pub use lost_access::KeysWithoutAccess;
pub use mcp::{
    A2A_ID_LIFETIME, AgentCredential, CONNECT_LINK_LIFETIME, ConnectFlow, ConnectLink,
    ConnectionInfo, ConnectionKey, ConnectionLock, Conversation, Disconnected, EnvAgent, EnvServer,
    IdsAdmitted, IssuedBy, NewConnection, OAuthServerClient, QuarantinedTargets, RegisteredKind,
    RemoteServer, RevocationClient, ScopeCap, ServerSignIn, ServerState, check_credential_header,
    check_credential_value, effective_cap, named, targets,
};
pub use models::{Model, ModelPricing, NewModel};
pub use notify::ChangeKind;
pub use oauth_clients::{McpSettings, OAuthClient};
pub use oauth_state::{
    AUTH_REQUEST_LIFETIME, AuthFlow, AuthRequest, CODE_LIFETIME, CodeGrant, DEVICE_CODE_LIFETIME,
    DEVICE_INTERVAL, Device, DevicePoll, DeviceStart, NewAuthRequest, NewCode, SLOW_DOWN_STEP,
};
pub use offboarding::{AgentCover, Offboarded};
pub use patience::{OwnConnection, Patience, retry_pause};
pub use providers::{
    CredentialKind, NewProvider, Provider, ProviderCredential, ProviderOptions, ProviderUpdate,
};
pub use sessions::{
    ENDED_SESSIONS_KEPT, REUSE_GRACE, RefreshCheck, RefreshLock, SIGN_IN_RECORDS_KEPT, Session,
};
pub use setup_links::{SETUP_LINK_LIFETIME, SetupClaim};
pub use signing_keys::{KEY_LEAD, KEY_ROTATION, KEY_TAIL};
pub use tool_grants::{
    Decided, Grant, GrantRef, GrantState, ProbeTarget, ProbedTool, ProbedTools, ToolAccess, ToolDef,
};
pub use users::{
    AdminVia, Confirmation, LOCAL_CONNECTOR, SignIn, SignInOutcome, User, UserAccess, UserChange,
};

pub type Result<T, E = StoreError> = std::result::Result<T, E>;

/// How Sekisho connects to PostgreSQL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoreOptions {
    /// The pool's size, shared by the API, the hooks and sign-in
    /// (`SEKISHO_DATABASE_MAX_CONNECTIONS`).
    pub max_connections: u32,
}

impl Default for StoreOptions {
    fn default() -> Self {
        Self {
            max_connections: 20,
        }
    }
}

/// Every connection's limits: a transaction left idle this long, or a lock
/// waited on this long, ends in an error instead of holding a connection.
/// A backstop for a wait that passes through Sekisho, which PostgreSQL
/// can't see as a deadlock. A refresh holds its session for about 45 s at most
/// while it waits on Dex and for sign-ins there.
const CONNECTION_LIMITS: [(&str, &str); 2] = [
    ("idle_in_transaction_session_timeout", "60s"),
    ("lock_timeout", "30s"),
];

/// How long an idle connection may take to show that it still works before it
/// is used. One that went silent never answers. agentgateway gives a hook 2 s,
/// so a request that meets one such connection still has time for a new one.
const PING_BEFORE: Duration = Duration::from_secs(1);

/// The same for a connection that comes back. Nobody waits for it, and one
/// whose query was given up answers only once PostgreSQL has ended that query.
const PING_AFTER: Duration = Duration::from_secs(10);

/// `work`, or an error that says what didn't happen once `limit` has passed.
async fn limited<T>(
    limit: Duration,
    what: &str,
    work: impl Future<Output = Result<T, sqlx::Error>>,
) -> Result<T, sqlx::Error> {
    tokio::time::timeout(limit, work).await.unwrap_or_else(|_| {
        let late = format!("{what} within {} s", limit.as_secs());
        let late = std::io::Error::new(std::io::ErrorKind::TimedOut, late);
        Err(sqlx::Error::Io(late))
    })
}

async fn ping(conn: &mut PgConnection, limit: Duration) -> Result<(), sqlx::Error> {
    limited(limit, "the connection didn't answer", conn.ping()).await
}

/// A pool of up to `connections`, whose checks have limits.
fn pool_options(connections: u32) -> PgPoolOptions {
    PgPoolOptions::new()
        .max_connections(connections)
        // sqlx's own check before use has no limit, so one connection that
        // went silent would use up the 30 s a query may wait for one.
        .test_before_acquire(false)
        .before_acquire(|conn, _| {
            Box::pin(async move { ping(conn, PING_BEFORE).await.map(|()| true) })
        })
        // Nor has its check of a returned connection: one given up while it
        // waited for an answer would keep its place in the pool until TCP
        // gives up, after many minutes (sqlx#4349). One given up while it
        // still had much to send keeps it all the same.
        .after_release(|conn, _| {
            Box::pin(async move { ping(conn, PING_AFTER).await.map(|()| true) })
        })
}

/// How many charges may run at once in a pool of `connections`, and how many
/// reads of the audit: a quarter of it for each, so waiting on one busy
/// budget, or many exports, leaves the rest to everything else.
fn a_quarter(connections: u32) -> usize {
    (connections as usize / 4).max(1)
}

/// A handle on the database. Cheap to clone; clones share one pool.
#[derive(Clone, Debug)]
pub struct Store {
    pool: PgPool,
    /// Room for the charges running at once. They wait for each other on a
    /// budget's row, each holding a connection, while `extAuthz` needs one
    /// from the same pool for every request.
    charges: Arc<Semaphore>,
    /// Room for the reads of the audit running at once, as for `charges`.
    audit_reads: Arc<Semaphore>,
    /// How far behind the clock a pull of the audit stays.
    audit_delay: Duration,
    audit_held_back: Arc<HeldBack>,
    own: Arc<OwnAddresses>,
}

/// The migrations embedded at build time, which [`Store::migrate`] applies.
pub static MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

impl Store {
    pub async fn connect(url: &str, options: StoreOptions) -> Result<Self> {
        let connect = url.parse::<PgConnectOptions>()?.options(CONNECTION_LIMITS);
        let pool = pool_options(options.max_connections)
            .connect_with(connect)
            .await?;
        Ok(Self {
            pool,
            charges: Arc::new(Semaphore::new(a_quarter(options.max_connections))),
            audit_reads: Arc::new(Semaphore::new(a_quarter(options.max_connections))),
            audit_delay: AUDIT_DELAY,
            audit_held_back: Arc::default(),
            own: Arc::default(),
        })
    }

    /// This handle with one connection of its own instead of the pool, opened
    /// when first needed. It stays open while it works: PostgreSQL may have no
    /// room for a new one just when a revocation must be read.
    fn with_own_pool(&self) -> Self {
        let connect = (*self.pool.connect_options()).clone();
        Self {
            pool: pool_options(1)
                .max_lifetime(None)
                .idle_timeout(None)
                .connect_lazy_with(connect),
            ..self.clone()
        }
    }

    /// This handle, told where Sekisho itself answers: an A2A agent at one of
    /// these addresses has no interface (D265). Left out, nothing counts as
    /// Sekisho's own.
    pub fn with_own_addresses(mut self, own: OwnAddresses) -> Self {
        self.own = Arc::new(own);
        self
    }

    /// This handle, with pulls of the audit `delay` behind the clock instead
    /// of 5 s ([`audit::query::AUDIT_DELAY`]). For tests; it is no setting.
    pub fn with_audit_delay(mut self, delay: Duration) -> Self {
        self.audit_delay = delay;
        self
    }

    pub fn own_addresses(&self) -> &OwnAddresses {
        &self.own
    }

    /// Applies the migrations embedded at build time. Already-applied ones
    /// are skipped.
    pub async fn migrate(&self) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        // Another replica may hold the migration lock for longer than the
        // usual lock limit.
        sqlx::query("set lock_timeout = 0")
            .execute(&mut *conn)
            .await?;
        let ran = MIGRATIONS.run(&mut *conn).await.map_err(sqlx::Error::from);
        sqlx::query("reset lock_timeout")
            .execute(&mut *conn)
            .await?;
        ran?;
        drop(conn);
        let now = time::OffsetDateTime::now_utc();
        // The audit tables take no record without a monthly partition (they
        // have no default one), so a database that was just migrated gets the
        // current months'. First, since pruning records what it ends.
        self.ensure_partitions(now).await?;
        let mut tx = self.pool.begin().await?;
        mcp::prune(&mut tx, &AuditContext::system(), now).await?;
        tx.commit().await?;
        self.prune_a2a_ids(now).await?;
        Ok(())
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
}
