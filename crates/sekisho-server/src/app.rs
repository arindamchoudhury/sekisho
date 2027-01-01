//! Shared server state, the HTTP router, the gateway config publisher, and
//! sign-in's background work: registering with Dex, rotating signing keys
//! and the daily check of key owners and makers at Dex.

use std::fmt;
use std::net::SocketAddr;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::Router;
use axum::extract::connect_info::IntoMakeServiceWithConnectInfo;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use ipnet::IpNet;
use sekisho_auth::connect::EnvironmentServers;
use sekisho_auth::dex::{DEX_TIMEOUT, Dex};
use sekisho_auth::{AuthState, McpSignIn};
use sekisho_core::audit::AuditContext;
use sekisho_core::keys::hash_secret;
use sekisho_core::secret_box::SecretBox;
use sekisho_gateway::{HookTargets, RenderOptions, build_snapshot, render, validate};
use sekisho_hooks::cache::AuthCache;
use sekisho_mcp::McpState;
use sekisho_outbound::{Outbound, OwnAddresses};
use sekisho_store::audit::AuditWriter;
use sekisho_store::{
    ChangeKind, KeysWithoutAccess, OwnConnection, Patience, Saved, Store, StoreError, retry_pause,
};
use time::OffsetDateTime;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio_stream::StreamExt;
use url::Url;

use crate::alerts::deliver::{DEADLINE, Deliverer};
use crate::catalog::CatalogSettings;
use crate::log::LogHandle;

/// What the server needs besides the store and the encryption key.
#[derive(Clone)]
pub struct Settings {
    /// Only for `/setup`, until the first admin exists.
    pub bootstrap_token: String,
    /// Bearer token of the gateway agents.
    pub gateway_token: String,
    pub hooks: HookTargets,
    pub render: RenderOptions,
    /// How long a gateway config long poll waits before answering 204.
    pub long_poll: Duration,
    /// How often the publisher re-renders even without a change, so a lost
    /// notification or a failed publish is caught up.
    pub republish: Duration,
    /// `SEKISHO_PUBLIC_URL`, without a trailing slash: the issuer.
    pub public_url: Url,
    /// `SEKISHO_GATEWAY_URL`, without a trailing slash: where clients reach
    /// agentgateway's `/env/<name>/` routes. `SEKISHO_PUBLIC_URL` by default.
    pub gateway_url: Url,
    /// `SEKISHO_ADMIN_GROUPS`: members of these groups are admins.
    pub admin_groups: Vec<String>,
    /// `SEKISHO_AUDITOR_GROUPS`: members of these groups read all of the audit.
    pub auditor_groups: Vec<String>,
    /// How catalog sources are synced.
    pub catalog: CatalogSettings,
    /// How long an access token lasts: an hour, shorter only in an
    /// end-to-end build (`SEKISHO_E2E_ACCESS_TOKEN_SECONDS`).
    pub access_token_lifetime: time::Duration,
    /// `SEKISHO_TRUSTED_PROXIES`: proxies whose `X-Forwarded-For` names the
    /// client (D277).
    pub trusted_proxies: Vec<IpNet>,
    /// How long an export of the audit waits for a client that takes nothing
    /// ([`EXPORT_STALL`]; shorter in tests).
    pub export_stall: Duration,
}

/// How long an export of the audit waits for a client that takes nothing.
pub const EXPORT_STALL: Duration = Duration::from_secs(30);

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("hooks", &self.hooks)
            .field("render", &self.render)
            .field("long_poll", &self.long_poll)
            .field("republish", &self.republish)
            .field("public_url", &self.public_url.as_str())
            .field("gateway_url", &self.gateway_url.as_str())
            .field("admin_groups", &self.admin_groups)
            .field("auditor_groups", &self.auditor_groups)
            .field("catalog", &self.catalog)
            .field("access_token_lifetime", &self.access_token_lifetime)
            .field("trusted_proxies", &self.trusted_proxies)
            .field("export_stall", &self.export_stall)
            .finish_non_exhaustive()
    }
}

/// Cheap to clone; clones share one state.
#[derive(Clone)]
pub struct AppState {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    secret_box: SecretBox,
    /// Tokens are kept only as hashes and compared in constant time.
    bootstrap_sha256: [u8; 32],
    gateway_sha256: [u8; 32],
    /// The sign-in routes' state: Dex, the hooks' cache, the public URL.
    auth: AuthState,
    admin_groups: Vec<String>,
    auditor_groups: Vec<String>,
    /// Whether Sekisho's client is registered at Dex; sign-ins wait for it.
    dex_ready: AtomicBool,
    hooks: HookTargets,
    render: RenderOptions,
    long_poll: Duration,
    republish: Duration,
    /// The newest gateway config version this replica has seen saved.
    published: watch::Sender<i64>,
    /// Whether shutdown has begun.
    stopping: watch::Sender<bool>,
    catalog: CatalogSettings,
    gateway_url: Url,
    /// Where refusals are recorded (D354).
    audit: AuditWriter,
    trusted_proxies: Vec<IpNet>,
    export_stall: Duration,
    /// How many exports of the audit are running.
    exports: watch::Sender<usize>,
}

/// One running export of the audit, until it is dropped.
pub(crate) struct RunningExport(AppState);

impl Drop for RunningExport {
    fn drop(&mut self) {
        self.0.inner.exports.send_modify(|n| *n -= 1);
    }
}

impl AppState {
    pub fn new(
        store: Store,
        secret_box: SecretBox,
        settings: Settings,
        cache: Arc<AuthCache>,
        dex: Arc<dyn Dex>,
        audit: AuditWriter,
    ) -> Self {
        let bootstrap_sha256 = hash_secret(&settings.bootstrap_token);
        // By name here; `start_mcp_upkeep` adds what the names resolve to.
        let own = own_addresses(&settings);
        let connections = McpState::new(
            store.clone(),
            secret_box.clone(),
            Outbound::new(settings.catalog.allow_plain_http),
            settings.public_url.clone(),
            Arc::new(own),
        )
        .with_audit(audit.clone());
        let auth = AuthState {
            consent_servers: Arc::new(EnvironmentServers(connections.clone())),
            connections,
            store: store.clone(),
            secret_box: secret_box.clone(),
            dex,
            cache,
            public_url: settings.public_url,
            bootstrap_sha256,
            bootstrap_check: Arc::default(),
            clock: Arc::new(OffsetDateTime::now_utc),
            access_lifetime: settings.access_token_lifetime,
            mcp: Arc::new(McpSignIn::new(settings.trusted_proxies.clone(), false)),
            audit: audit.clone(),
        };
        Self {
            inner: Arc::new(Inner {
                store,
                secret_box,
                bootstrap_sha256,
                gateway_sha256: hash_secret(&settings.gateway_token),
                auth,
                admin_groups: settings.admin_groups,
                auditor_groups: settings.auditor_groups,
                dex_ready: AtomicBool::new(false),
                hooks: settings.hooks,
                render: settings.render,
                long_poll: settings.long_poll,
                republish: settings.republish,
                published: watch::channel(0).0,
                stopping: watch::channel(false).0,
                catalog: settings.catalog,
                gateway_url: settings.gateway_url,
                audit,
                trusted_proxies: settings.trusted_proxies,
                export_stall: settings.export_stall,
                exports: watch::channel(0).0,
            }),
        }
    }

    pub fn store(&self) -> &Store {
        &self.inner.store
    }

    /// `SEKISHO_GATEWAY_URL`, without a trailing slash.
    pub(crate) fn gateway_url(&self) -> &Url {
        &self.inner.gateway_url
    }

    pub(crate) fn secret_box(&self) -> &SecretBox {
        &self.inner.secret_box
    }

    pub(crate) fn bootstrap_sha256(&self) -> &[u8; 32] {
        &self.inner.bootstrap_sha256
    }

    pub(crate) fn gateway_sha256(&self) -> &[u8; 32] {
        &self.inner.gateway_sha256
    }

    pub(crate) fn long_poll(&self) -> Duration {
        self.inner.long_poll
    }

    pub(crate) fn published(&self) -> watch::Receiver<i64> {
        self.inner.published.subscribe()
    }

    /// Begins shutdown: every server's graceful shutdown starts, and
    /// waiting long polls answer at once.
    pub fn stop(&self) {
        self.inner.stopping.send_replace(true);
    }

    /// Resolves once shutdown has begun.
    pub fn stopped(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut stopping = self.inner.stopping.subscribe();
        async move {
            let _ = stopping.wait_for(|s| *s).await;
        }
    }

    /// Whether shutdown has begun.
    fn stopping(&self) -> bool {
        *self.inner.stopping.borrow()
    }

    pub(crate) fn export_stall(&self) -> Duration {
        self.inner.export_stall
    }

    /// Counts an export of the audit, for [`exports_ended`](Self::exports_ended).
    pub(crate) fn export_begins(&self) -> RunningExport {
        self.inner.exports.send_modify(|n| *n += 1);
        RunningExport(self.clone())
    }

    /// Resolves once no export of the audit runs, and so each has left its
    /// record with the audit writer. A stop ends those that run.
    pub fn exports_ended(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut exports = self.inner.exports.subscribe();
        async move {
            let _ = exports.wait_for(|n| *n == 0).await;
        }
    }

    /// The sign-in routes' state.
    pub fn auth(&self) -> &AuthState {
        &self.inner.auth
    }

    pub(crate) fn cache(&self) -> &AuthCache {
        &self.inner.auth.cache
    }

    pub(crate) fn audit(&self) -> &AuditWriter {
        &self.inner.audit
    }

    pub(crate) fn trusted_proxies(&self) -> &[IpNet] {
        &self.inner.trusted_proxies
    }

    pub(crate) fn dex(&self) -> &dyn Dex {
        self.inner.auth.dex.as_ref()
    }

    pub(crate) fn admin_groups(&self) -> &[String] {
        &self.inner.admin_groups
    }

    pub(crate) fn auditor_groups(&self) -> &[String] {
        &self.inner.auditor_groups
    }

    /// How catalog sources are synced.
    pub fn catalog(&self) -> &CatalogSettings {
        &self.inner.catalog
    }

    /// Whether Sekisho's client is registered at Dex, so sign-ins can start.
    pub fn dex_ready(&self) -> bool {
        self.inner.dex_ready.load(Ordering::Acquire)
    }
}

/// [`router`] as it is served: each request knows its connection's address,
/// which registration is limited by.
pub fn service(state: AppState) -> IntoMakeServiceWithConnectInfo<Router, SocketAddr> {
    router(state).into_make_service_with_connect_info()
}

/// The admin API, the gateway config endpoint, and the sign-in routes
/// (`sekisho_auth::router`), whose sign-ins wait until Sekisho is registered
/// at Dex.
pub fn router(state: AppState) -> Router {
    let sign_in = sekisho_auth::router(state.auth().clone())
        .layer(middleware::from_fn_with_state(state.clone(), wait_for_dex));
    crate::api::router(state).merge(sign_in)
}

/// The routes that send a browser to Dex, or start a device's sign-in.
fn starts_a_sign_in(path: &str) -> bool {
    matches!(
        path,
        "/oauth/authorize" | "/oauth/device_authorization" | "/oauth/device/confirm"
    ) || path
        .strip_prefix("/connect/")
        .is_some_and(|rest| rest != "callback" && !rest.contains('/'))
}

/// Until Sekisho's client is registered at Dex, no sign-in can start: 503, a
/// page for browsers and RFC 6749 JSON for the device endpoint.
async fn wait_for_dex(State(state): State<AppState>, req: Request, next: Next) -> Response {
    if state.dex_ready() || !starts_a_sign_in(req.uri().path()) {
        return next.run(req).await;
    }
    if req.uri().path() == "/oauth/device_authorization" {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CACHE_CONTROL, "no-store")],
            axum::Json(serde_json::json!({
                "error": "temporarily_unavailable",
                "error_description": "Sekisho is still connecting to its sign-in service",
            })),
        )
            .into_response();
    }
    sekisho_auth::pages::error(
        StatusCode::SERVICE_UNAVAILABLE,
        "Sign-in is starting",
        "Sekisho is still connecting to its sign-in service. Try again in a minute.",
    )
}

/// Registers Sekisho's client at Dex, trying again every `retry` until it
/// works; sign-ins can start from then on.
pub fn register_with_dex(state: &AppState, retry: Duration) -> JoinHandle<()> {
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            match tokio::time::timeout(DEX_TIMEOUT, state.dex().ensure_client()).await {
                Ok(Ok(())) => {
                    state.inner.dex_ready.store(true, Ordering::Release);
                    tracing::info!("registered with Dex; sign-in is open");
                    return;
                }
                Ok(Err(error)) => {
                    tracing::warn!(%error, "couldn't register with Dex; trying again");
                }
                Err(_) => tracing::warn!("Dex didn't answer the registration; trying again"),
            }
            tokio::time::sleep(retry).await;
        }
    })
}

/// Where Sekisho itself answers, by name: an MCP server or A2A agent there is
/// refused.
pub fn own_addresses(settings: &Settings) -> OwnAddresses {
    OwnAddresses {
        urls: vec![settings.public_url.clone(), settings.gateway_url.clone()],
        internal: internal_targets(&settings.hooks),
    }
}

fn internal_targets(hooks: &HookTargets) -> Vec<(String, u16)> {
    [&hooks.authz_http, &hooks.grpc, &hooks.services]
        .into_iter()
        .filter_map(|target| target.rsplit_once(':'))
        .filter_map(|(host, port)| Some((host.to_owned(), port.parse().ok()?)))
        .collect()
}

/// How often servers due a check are asked and retired tokens revoked.
pub const MCP_UPKEEP_EVERY: Duration = Duration::from_secs(30);

/// Finds out which MCP servers sign people in, and revokes the tokens of
/// connections that went, every `every`.
pub fn start_mcp_upkeep(state: &AppState, every: Duration) -> JoinHandle<()> {
    let state = state.clone();
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(every);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            timer.tick().await;
            let mut mcp = state.auth().connections.clone();
            let own = &mcp.own;
            mcp.own = Arc::new(OwnAddresses::resolve(own.urls.clone(), own.internal.clone()).await);
            if let Err(error) = sekisho_mcp::probe::check_due(&mcp).await {
                tracing::error!(%error, "checking MCP servers failed");
            }
            if let Err(error) = sekisho_mcp::revoke_retired(&mcp).await {
                tracing::error!(%error, "revoking retired MCP tokens failed");
            }
        }
    })
}

/// How often the audit tables get their next months' partitions (D357). The
/// store makes the current month and two ahead, so a day is far inside the
/// margin.
pub const PARTITION_UPKEEP_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// Keeps the audit tables' partitions ahead of the calendar, in a task of its
/// own. A failure is logged and tried again at the next tick.
pub fn start_partition_upkeep(store: sekisho_store::Store, every: Duration) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(every);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // The start-up already made them.
        timer.tick().await;
        loop {
            timer.tick().await;
            if let Err(error) = store
                .ensure_partitions(time::OffsetDateTime::now_utc())
                .await
            {
                tracing::error!(%error, "making the audit partitions failed");
            }
        }
    })
}

/// How often what is too old is deleted (D351).
pub const RETENTION_EVERY: Duration = Duration::from_secs(60 * 60);

/// Deletes the records whose time is over, `every` so often, in a task of its
/// own. The first run comes one `every` after the start, so that an admin who
/// restored an old backup can turn a legal hold on first. A failure is logged
/// and tried again at the next tick.
pub fn start_retention(store: Store, every: Duration) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(every);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        timer.tick().await;
        loop {
            timer.tick().await;
            if let Err(error) = apply_retention(&store).await {
                tracing::error!(%error, "deleting old records failed");
            }
        }
    })
}

async fn apply_retention(store: &Store) -> Result<(), StoreError> {
    let now = store.database_time().await?;
    let report = store.apply_retention(now).await?;
    if report.ids > 0 {
        tracing::info!(
            ids = report.ids,
            "deleted the request IDs of old model calls"
        );
    }
    if report.webhook_messages > 0 {
        tracing::info!(
            messages = report.webhook_messages,
            "deleted old webhook messages and their delivery log"
        );
    }
    if !report.busy.is_empty() {
        tracing::warn!(
            tables = ?report.busy,
            "old records stay for now: their tables were in use"
        );
    }
    Ok(())
}

/// How often due webhook deliveries are looked for.
pub const WEBHOOKS_EVERY: Duration = Duration::from_secs(1);

/// Sends the webhook deliveries that are due, `every` so often, in a task of
/// its own, until shutdown begins. A delivery that is being sent then is sent
/// again by another replica, or after the start, unless it still ends in time.
pub fn start_webhook_delivery(state: &AppState, every: Duration) -> JoinHandle<()> {
    let state = state.clone();
    let deliverer = Deliverer::new(
        state.store().clone(),
        state.secret_box().clone(),
        Outbound::new(state.catalog().allow_plain_http),
        state.auth().connections.own.clone(),
        DEADLINE,
    );
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(every);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut stopped = std::pin::pin!(state.stopped());
        loop {
            tokio::select! {
                biased;
                () = &mut stopped => return,
                _ = timer.tick() => {}
            }
            let sent = async {
                // One clock for every replica: the database's.
                let now = state.store().database_time().await?;
                deliverer.run_due_while(now, || !state.stopping()).await
            };
            if let Err(error) = sent.await {
                tracing::error!(%error, "looking for due webhook deliveries failed");
            }
        }
    })
}

/// How often the log level an admin set is read, and so how soon every
/// replica follows (D354).
pub const LOG_LEVEL_EVERY: Duration = Duration::from_secs(10);

/// Logs at the level an admin set, at once and then as it changes, in a task
/// of its own. A level that can't be read leaves the one in use.
pub fn start_log_level(store: Store, handle: LogHandle, every: Duration) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(every);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            timer.tick().await;
            match store.log_level().await {
                Ok(level) => handle.apply(level),
                Err(error) => tracing::error!(%error, "reading the log level failed"),
            }
        }
    })
}

/// Probes the tools of the MCP servers that are due every `tick` (D339), in a
/// task of its own: a server that hangs costs 30 s, which must not delay the
/// checks and revocations of [`start_mcp_upkeep`].
pub fn start_tool_probes(state: &AppState, tick: Duration) -> JoinHandle<()> {
    let state = state.clone();
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(tick);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            timer.tick().await;
            let mut mcp = state.auth().connections.clone();
            let own = &mcp.own;
            mcp.own = Arc::new(OwnAddresses::resolve(own.urls.clone(), own.internal.clone()).await);
            let every = time::Duration::try_from(state.catalog().tool_probe_every)
                .unwrap_or(time::Duration::minutes(10));
            if let Err(error) = sekisho_mcp::probe::probe_tools_due(&mcp, every).await {
                tracing::error!(%error, "probing MCP servers' tools failed");
            }
        }
    })
}

/// How often the signing key's age is checked (it rotates every 30 days).
pub const KEY_ROTATION_CHECK: Duration = Duration::from_secs(60 * 60);
/// How often key owners and makers due their daily check are checked at Dex.
pub const IDP_SWEEP_EVERY: Duration = Duration::from_secs(10 * 60);

/// Rotates the signing key when it is due, every `rotation_check`, and
/// checks key owners and makers at Dex every `sweep_every`.
pub fn start_sign_in_upkeep(
    state: &AppState,
    rotation_check: Duration,
    sweep_every: Duration,
) -> JoinHandle<()> {
    let state = state.clone();
    tokio::spawn(async move {
        let mut rotation = tokio::time::interval(rotation_check);
        let mut sweep = tokio::time::interval(sweep_every);
        for timer in [&mut rotation, &mut sweep] {
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        }
        loop {
            tokio::select! {
                _ = rotation.tick() => {
                    let now = OffsetDateTime::now_utc();
                    let rotated = state.store().rotate_signing_key(state.secret_box(), now, false, &AuditContext::system()).await;
                    if let Err(error) = rotated {
                        tracing::error!(%error, "rotating the signing key failed");
                    }
                    // Hourly too: what signing in no longer needs.
                    match state.store().purge_sign_in_records(now).await {
                        Ok(0) => {}
                        Ok(purged) => tracing::info!(purged, "purged old sign-in records"),
                        Err(error) => tracing::error!(%error, "purging old sign-in records failed"),
                    }
                    // And the A2A task and context IDs nobody has used for 30
                    // days (D290).
                    match state.store().prune_a2a_ids(now).await {
                        Ok(0) => {}
                        Ok(pruned) => tracing::info!(pruned, "pruned old A2A task and context IDs"),
                        Err(error) => tracing::error!(%error, "pruning old A2A IDs failed"),
                    }
                }
                _ = sweep.tick() => {
                    let swept = sekisho_auth::sweep::check_key_owners(state.auth(), OffsetDateTime::now_utc()).await;
                    if let Err(error) = swept {
                        tracing::error!(%error, "checking key owners and makers at Dex failed");
                    }
                }
            }
        }
    })
}

/// How often sessions whose time is up are looked for. A stream that runs is
/// cut only once its session has ended, so this is how long one can go on
/// past that.
pub const SESSION_END_EVERY: Duration = Duration::from_secs(60);

/// Ends the sessions whose time is up, at once and then `every`, in a task of
/// its own: [`start_sign_in_upkeep`] waits for the daily check at Dex, which
/// must not delay it.
pub fn start_session_ends(store: Store, every: Duration) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(every);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            timer.tick().await;
            let now = OffsetDateTime::now_utc();
            match store
                .end_expired_sessions(now, &AuditContext::system())
                .await
            {
                Ok(0) => {}
                Ok(ended) => tracing::info!(ended, "ended sessions whose time was up"),
                Err(error) => {
                    tracing::error!(%error, "ending sessions whose time is up failed");
                }
            }
        }
    })
}

/// How often the keys used for the first time today are saved (D407).
pub const KEY_USES_EVERY: Duration = Duration::from_secs(60);

/// Saves which keys were used today, `every` so often, in a task of its own.
/// What a failure leaves is saved at a later tick.
pub fn start_key_uses(state: &AppState, every: Duration) -> JoinHandle<()> {
    let state = state.clone();
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(every);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            timer.tick().await;
            if let Err(error) = state.cache().key_uses().save(state.store()).await {
                tracing::error!(%error, "saving the day keys were used failed");
            }
        }
    })
}

/// How often keys without access are looked for (D408, D409).
pub const LOST_ACCESS_EVERY: Duration = Duration::from_secs(60 * 60);

/// Revokes the keys that have been without access for a week, `every` so
/// often, in a task of its own. The first check comes one `every` after the
/// start, so that an admin who restored an old backup can give people their
/// access back first. A failure changes nothing, and is logged.
pub fn start_lost_access(state: &AppState, every: Duration) -> JoinHandle<()> {
    let state = state.clone();
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(every);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        timer.tick().await;
        loop {
            timer.tick().await;
            match revoke_keys_without_access(&state).await {
                Ok(KeysWithoutAccess { revoked: 0, .. }) => {}
                Ok(KeysWithoutAccess { revoked, .. }) => {
                    tracing::info!(revoked, "revoked keys that had no access for 7 days");
                }
                Err(error) => {
                    tracing::error!(%error, "looking for keys without access failed");
                }
            }
        }
    })
}

async fn revoke_keys_without_access(state: &AppState) -> Result<KeysWithoutAccess, StoreError> {
    let store = state.store();
    let now = store.database_time().await?;
    store
        .revoke_keys_without_access(now, state.admin_groups(), &AuditContext::system())
        .await
}

/// Kinds of change that alter the gateway config. Keys and budgets are
/// checked by the hooks at request time instead.
fn changes_config(kind: ChangeKind) -> bool {
    matches!(
        kind,
        ChangeKind::Providers
            | ChangeKind::Models
            | ChangeKind::Environments
            | ChangeKind::Catalog
            | ChangeKind::McpServers
    )
}

/// The publisher's connection, and how long a publish's two parts on the
/// database may take. Rendering and validating between them aren't limited:
/// they wait on nothing.
struct Publishing {
    connection: OwnConnection,
    read: Patience,
    save: Patience,
}

/// Publishes the current config, then again after every change that alters
/// it, every `republish` regardless (an unchanged config makes no new version,
/// so this costs a render, a compare and a count), and about a second after a
/// failure. Subscribes before the first publish, so no change is missed.
pub async fn start_publisher(state: &AppState) -> Result<JoinHandle<()>, StoreError> {
    let mut changes = state.store().listen().await?;
    let mut publishing = Publishing {
        connection: OwnConnection::new(state.store()),
        read: Patience::new("reading the store for the gateway config"),
        save: Patience::new("saving the gateway config"),
    };
    let mut last = publish(state, &mut publishing).await;
    let state = state.clone();
    Ok(tokio::spawn(async move {
        let mut timer = tokio::time::interval(state.inner.republish);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        timer.tick().await; // the first tick is immediate
        'publishes: loop {
            if last == Published::Outrun {
                // Changes wait too, or ones that never stop would have this
                // replica build without a pause. What outran it is published.
                tokio::time::sleep(retry_pause()).await;
                last = publish(&state, &mut publishing).await;
                continue;
            }
            // Changes that don't matter here don't put the retry off.
            let mut retry = pin!(tokio::time::sleep(retry_pause()));
            loop {
                tokio::select! {
                    change = changes.next() => match change {
                        Some(kind) if changes_config(kind) => {
                            // Take whatever else is already queued, so a burst renders once.
                            while let Ok(Some(_)) = tokio::time::timeout(Duration::ZERO, changes.next()).await {}
                            break;
                        }
                        Some(_) => {}
                        None => break 'publishes,
                    },
                    _ = timer.tick() => break,
                    () = &mut retry, if last == Published::Failed => break,
                }
            }
            last = publish(&state, &mut publishing).await;
        }
        tracing::warn!("change notifications ended; gateway config publishing stopped");
    }))
}

/// How many times in a row one publish builds the config when other replicas
/// save theirs meanwhile, before it pauses.
const BUILDS: usize = 3;

/// How a publish ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Published {
    /// The config is the newest version.
    Done,
    /// It couldn't be built or saved, which is logged.
    Failed,
    /// Other replicas saved theirs first, [`BUILDS`] times in a row.
    Outrun,
}

/// Builds and saves the gateway config, again from the start if another
/// replica saved one meanwhile. An invalid render keeps the previous version.
async fn publish(state: &AppState, publishing: &mut Publishing) -> Published {
    for _ in 0..BUILDS {
        let version = match build_and_save(&state.inner, publishing).await {
            None => return Published::Failed,
            Some(Saved::Newest(version)) => version,
            Some(Saved::Stale) => {
                tracing::debug!("another replica saved the gateway config first; building again");
                continue;
            }
        };
        let newer = state.inner.published.send_if_modified(|current| {
            let newer = version > *current;
            if newer {
                *current = version;
            }
            newer
        });
        if newer {
            tracing::info!(version, "gateway config published");
        }
        return Published::Done;
    }
    tracing::info!(
        builds = BUILDS,
        "other replicas kept saving the gateway config first; trying again shortly"
    );
    Published::Outrun
}

/// One build of the config from a read of the store, and its save, which is
/// refused if another replica's came in between. `None` on failure.
async fn build_and_save(inner: &Inner, publishing: &mut Publishing) -> Option<Saved> {
    let Publishing {
        connection,
        read,
        save,
    } = publishing;
    let (mark, snapshot) = connection
        .within(read, async |store, _| {
            let built = async {
                // Before the first read, or a save in between goes unnoticed.
                let mark = store.gateway_config_mark().await?;
                let snapshot = build_snapshot(
                    &store,
                    &inner.secret_box,
                    &inner.hooks,
                    inner.auth.public_url.as_str(),
                    inner.gateway_url.as_str(),
                )
                .await?;
                Ok::<_, StoreError>((mark, snapshot))
            };
            built
                .await
                .inspect_err(|error| {
                    tracing::error!(%error, "reading the store for the gateway config failed");
                })
                .ok()
        })
        .await?;
    let yaml = render(&snapshot, &inner.render);
    if let Err(errors) = validate(&yaml) {
        tracing::error!(
            ?errors,
            "rendered gateway config fails agentgateway's schema; keeping the previous version"
        );
        return None;
    }
    // A save given up after PostgreSQL committed it is no harm: the next one
    // finds the same config and returns its version.
    connection
        .within(save, async |store, limit| {
            store
                .save_gateway_config(&inner.secret_box, &yaml, mark, limit)
                .await
                .inspect_err(|error| tracing::error!(%error, "saving the gateway config failed"))
                .ok()
        })
        .await
}

#[cfg(test)]
mod publisher_tests {
    use super::*;

    /// Servers come from the catalog and their checks; connections are read
    /// by the hooks at request time.
    #[test]
    fn servers_change_the_config_and_connections_dont() {
        assert!(changes_config(ChangeKind::Catalog));
        assert!(changes_config(ChangeKind::McpServers));
        assert!(!changes_config(ChangeKind::McpConnections));
        // An agent's link and access are read by the hooks: the route passes the
        // caller token on whenever the hooks send one (D341).
        assert!(!changes_config(ChangeKind::Agents));
    }
}
