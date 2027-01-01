//! Keys, environments with their models and MCP servers, people, their connections, recently ended sessions and Sekisho's
//! published signing keys in memory, for checking requests without a
//! database round trip. Every replica keeps its own copy and refreshes it on
//! change notifications from any replica.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::pin::pin;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};
use std::time::Duration;

use sekisho_core::access::{Access, can_use, is_admin};
use sekisho_core::agents::{AccessGrant, AgentLevel, creator_keeps_key, held};
use sekisho_core::audit::EnvRef;
use sekisho_core::caller_token::CallerKind;
use sekisho_core::delegated_token::DelegatedClaims;
use sekisho_core::formats::ProviderKind;
use sekisho_core::key_limits::{
    AgentReachable, KeyLimits, Reach, Reachable, Tools, agent_reach, reach,
};
use sekisho_core::keys::EnvKeyId;
use sekisho_core::names::EnvName;
use sekisho_core::session_token::{PublicKey, SessionClaims};
use sekisho_store::{
    AuthSnapshot, ChangeKind, ConnectionKey, EnvAgent, EnvServer, GrantRef, OwnConnection,
    Patience, QuarantinedTargets, ServerSignIn, Store, StoreError, ToolAccess, retry_pause,
};
use time::OffsetDateTime;
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;
use tokio_stream::StreamExt;
use uuid::Uuid;

use crate::key_uses::KeyUses;
use crate::mcp_guard::Caller;

/// How often the cache reloads even without notifications, in case one was
/// lost.
pub const SAFETY_NET: Duration = Duration::from_secs(30);

/// How many verified session tokens the cache remembers (D343).
pub const VERIFIED_TOKENS: usize = 10_000;

/// What the hooks need to know about a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedKey {
    pub id: EnvKeyId,
    pub environment: EnvName,
    /// The user the key belongs to.
    pub owner: Uuid,
    pub secret_sha256: [u8; 32],
    pub expires_at: Option<OffsetDateTime>,
    pub suspended: bool,
    pub revoked: bool,
    /// May use its owner's connected accounts.
    pub personal_connections: bool,
    /// The person who made an agent's key (D336), who must still hold Run on
    /// the agent and use the environment for the key to work: see
    /// [`AuthCache::key_refusal`]. `None` for everyone else's keys.
    pub creator: Option<Uuid>,
    /// What the key is limited to beyond its environment (D337); no limit
    /// for a key that has none. Boxed to keep the enum small.
    pub limits: Box<KeyLimits>,
}

/// What the hooks need to know about a person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedUser {
    pub id: Uuid,
    pub access: Access,
    /// The admin's mark only; admin groups are applied by the server.
    pub admin_mark: bool,
    /// As a record names them: a person's email, an agent's name.
    pub name: String,
    /// The agent's name when this user is an agent (D334) and not a person:
    /// an agent never holds a level on an agent and is never an admin.
    pub agent: Option<String>,
}

impl CachedUser {
    /// What kind of principal this is, as a caller token names it.
    pub fn kind(&self) -> CallerKind {
        if self.agent.is_some() {
            CallerKind::Agent
        } else {
            CallerKind::Person
        }
    }
}

/// What the hooks need to know about an environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedEnvironment {
    pub id: Uuid,
    pub name: EnvName,
    pub access_groups: Vec<String>,
    pub owner: Option<Uuid>,
    /// The admin's labels, for the record of a model call (D364).
    pub labels: serde_json::Value,
    /// The models the environment lists, by name.
    pub models: HashMap<String, CachedModel>,
}

/// What the hooks need to know about a model an environment lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CachedModel {
    /// The provider's ID: a second model a request names must be of the same
    /// provider, which gets the name as it is (D393).
    pub provider: Uuid,
    pub kind: ProviderKind,
}

#[derive(Default)]
struct Data {
    keys: HashMap<EnvKeyId, CachedKey>,
    environments: HashMap<EnvName, CachedEnvironment>,
    users: HashMap<Uuid, CachedUser>,
    /// Sessions ended within the last 65 minutes: any access token of an
    /// earlier-ended session has expired anyway.
    ended_sessions: HashSet<Uuid>,
    /// Sekisho's published signing keys, by `kid`.
    public_keys: HashMap<String, PublicKey>,
    /// Each environment's remote MCP servers.
    mcp_servers: HashMap<EnvName, Vec<EnvServer>>,
    /// Each environment's A2A agents, without their cards.
    a2a_agents: HashMap<EnvName, Vec<EnvAgent>>,
    /// What quarantine keeps out of each environment's two lists above, read
    /// by the record of a refusal alone.
    quarantined: HashMap<EnvName, QuarantinedTargets>,
    /// The connections that can be used now.
    connected: HashSet<ConnectionKey>,
    /// Who holds which level on each agent, by the agent's user ID (D335).
    agent_grants: HashMap<Uuid, Vec<AccessGrant>>,
    /// What the probes saw of MCP servers' tools and the agents' fresh
    /// grants (D339, D340).
    tools: ToolAccess,
    /// The reload this was read by ([`ReloadStart`]); 0 before the first.
    start: u64,
}

/// A session token whose signature was checked.
struct VerifiedToken {
    /// The key that signed it: the entry is dropped when that key is no
    /// longer published.
    kid: String,
    claims: SessionClaims,
}

/// A delegated token whose signature was checked (D342).
struct VerifiedDelegated {
    kid: String,
    claims: DelegatedClaims,
}

/// What a caller reaches of one tool, for the record of a call to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolReach {
    Reached,
    /// The server is there for them, and the tool isn't: the key's limits,
    /// the agent's grants or the environment's list of tools leave it out.
    NotGranted,
    /// No such server for this caller: not listed, or they aren't connected.
    NoServer,
}

/// When a reload began, from [`AuthCache::begin_reload`].
#[derive(Debug)]
pub struct ReloadStart(u64);

pub struct AuthCache {
    /// Replaced as a whole on reload, so readers never see a partial update.
    data: RwLock<Arc<Data>>,
    /// Users read from the database since the last reload (they signed in on
    /// another replica a moment ago), each with the count of reloads begun
    /// when their read began.
    loaded: Mutex<HashMap<Uuid, (u64, CachedUser)>>,
    /// How many reloads have begun.
    reloads: AtomicU64,
    /// Session tokens whose signature was checked, by the SHA-256 of the
    /// token (D343): ES384 costs about a millisecond a check, and a model
    /// call is checked in `extAuthz` and again in `ext_proc`. Holds nothing
    /// about the session or the person, which stay live on every request.
    verified: Mutex<HashMap<[u8; 32], VerifiedToken>>,
    /// The same for delegated tokens (D342): the signature and the claims'
    /// time only, never past the token's `exp`.
    verified_delegated: Mutex<HashMap<[u8; 32], VerifiedDelegated>>,
    /// How many tokens were verified in full, not found in `verified`.
    verifications: AtomicU64,
    /// When (Unix seconds) the verified tokens were last swept for expired
    /// ones, and how many sweeps there were.
    last_sweep: AtomicI64,
    /// The same for the delegated tokens, which are swept on their own clock.
    last_delegated_sweep: AtomicI64,
    sweeps: AtomicU64,
    /// `SEKISHO_PUBLIC_URL`, every session token's `iss`.
    issuer: String,
    gateway_url: String,
    /// `SEKISHO_ADMIN_GROUPS`: members hold every level on every agent, so an
    /// agent key's creator may be one (D336).
    admin_groups: Vec<String>,
    key_uses: KeyUses,
}

fn changes_auth(kind: ChangeKind) -> bool {
    matches!(
        kind,
        ChangeKind::Keys
            | ChangeKind::Environments
            | ChangeKind::Users
            | ChangeKind::Sessions
            | ChangeKind::SigningKeys
            | ChangeKind::Catalog
            | ChangeKind::McpServers
            | ChangeKind::McpConnections
            | ChangeKind::Agents
    )
}

impl AuthCache {
    /// Loads everything; session tokens must name `issuer`, and an MCP
    /// endpoint's are bound to its URL under `gateway_url`.
    pub async fn load(
        store: &Store,
        issuer: String,
        gateway_url: String,
    ) -> Result<Arc<Self>, StoreError> {
        Self::load_with_admin_groups(store, issuer, gateway_url, Vec::new()).await
    }

    /// [`AuthCache::load`] knowing the admin groups (`SEKISHO_ADMIN_GROUPS`),
    /// which the store doesn't: an admin holds Run on every agent, so an
    /// agent key's creator in an admin group needs no grant (D336).
    pub async fn load_with_admin_groups(
        store: &Store,
        issuer: String,
        gateway_url: String,
        admin_groups: Vec<String>,
    ) -> Result<Arc<Self>, StoreError> {
        let cache = Arc::new(Self {
            data: RwLock::new(Arc::default()),
            loaded: Mutex::new(HashMap::new()),
            reloads: AtomicU64::new(0),
            verified: Mutex::new(HashMap::new()),
            verified_delegated: Mutex::new(HashMap::new()),
            verifications: AtomicU64::new(0),
            last_sweep: AtomicI64::new(i64::MIN),
            last_delegated_sweep: AtomicI64::new(i64::MIN),
            sweeps: AtomicU64::new(0),
            issuer,
            gateway_url,
            admin_groups,
            key_uses: KeyUses::default(),
        });
        cache.reload(store).await?;
        Ok(cache)
    }

    /// Reads everything again and swaps it in. On error the old data stays.
    pub async fn reload(&self, store: &Store) -> Result<(), StoreError> {
        let start = self.begin_reload();
        let snapshot = store.auth_snapshot(OffsetDateTime::now_utc()).await?;
        self.finish_reload(start, snapshot);
        Ok(())
    }

    /// [`AuthCache::reload`], which PostgreSQL gives up soon after `limit`.
    async fn reload_within(&self, store: &Store, limit: Duration) -> Result<(), StoreError> {
        let start = self.begin_reload();
        let now = OffsetDateTime::now_utc();
        let snapshot = store.auth_snapshot_within(now, limit).await?;
        self.finish_reload(start, snapshot);
        Ok(())
    }

    /// [`AuthCache::reload`]'s first step, taken before its snapshot is
    /// read.
    pub fn begin_reload(&self) -> ReloadStart {
        ReloadStart(self.reloads.fetch_add(1, Ordering::SeqCst) + 1)
    }

    /// [`AuthCache::reload`]'s second step: swaps in a snapshot read after
    /// `start`.
    pub fn finish_reload(&self, start: ReloadStart, snapshot: AuthSnapshot) {
        let ReloadStart(start) = start;
        let keys = snapshot
            .keys
            .into_iter()
            .map(|(key, secret_sha256)| {
                let cached = CachedKey {
                    id: key.id.clone(),
                    environment: key.environment,
                    owner: key.owner,
                    secret_sha256,
                    expires_at: key.expires_at,
                    suspended: key.suspended,
                    revoked: key.revoked_at.is_some(),
                    personal_connections: key.personal_connections,
                    creator: key.creator,
                    limits: Box::new(key.limits),
                };
                (key.id, cached)
            })
            .collect();
        let data = Arc::new(Data {
            keys,
            environments: snapshot
                .environments
                .into_iter()
                .map(|e| {
                    let cached = CachedEnvironment {
                        id: e.id,
                        name: e.name.clone(),
                        access_groups: e.access_groups,
                        owner: e.owner,
                        labels: e.labels,
                        models: e
                            .models
                            .into_iter()
                            .map(|m| {
                                let model = CachedModel {
                                    provider: m.provider,
                                    kind: m.kind,
                                };
                                (m.name.as_str().to_owned(), model)
                            })
                            .collect(),
                    };
                    (e.name, cached)
                })
                .collect(),
            users: snapshot
                .users
                .into_iter()
                .map(|u| {
                    let cached = CachedUser {
                        id: u.id,
                        access: u.access,
                        admin_mark: u.admin_mark,
                        agent: u.agent,
                        name: u.name,
                    };
                    (u.id, cached)
                })
                .collect(),
            ended_sessions: snapshot.ended_sessions.into_iter().collect(),
            public_keys: snapshot
                .public_keys
                .into_iter()
                .map(|k| (k.kid.clone(), k))
                .collect(),
            mcp_servers: snapshot.mcp_servers,
            a2a_agents: snapshot.a2a_agents,
            quarantined: snapshot.quarantined,
            connected: snapshot.connected.into_iter().collect(),
            agent_grants: snapshot.agent_grants.into_iter().collect(),
            tools: snapshot.tool_access,
            start,
        });
        {
            let mut current = self.data.write().unwrap_or_else(PoisonError::into_inner);
            // Reloads overlap (a notification during another reload): one
            // whose read began earlier but finishes later must not undo the
            // newer one, such as a user's disabling.
            if current.start > start {
                return;
            }
            *current = data;
        }
        // A token of a key that is no longer published is verified (and
        // refused) again.
        {
            let published = self.data();
            self.verified
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|_, token| published.public_keys.contains_key(&token.kid));
            self.verified_delegated
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|_, token| published.public_keys.contains_key(&token.kid));
        }
        // The snapshot has everyone whose read began before it; those whose
        // read began later may be newer than it.
        self.loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|_, (seen, _)| *seen >= start);
    }

    fn data(&self) -> Arc<Data> {
        Arc::clone(&self.data.read().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn key(&self, id: &EnvKeyId) -> Option<CachedKey> {
        self.data().keys.get(id).cloned()
    }

    pub fn environment_exists(&self, name: &EnvName) -> bool {
        self.data().environments.contains_key(name)
    }

    pub fn environment(&self, name: &EnvName) -> Option<CachedEnvironment> {
        self.data().environments.get(name).cloned()
    }

    /// Whether `user` may use the environment now: not one that isn't there.
    /// A running stream asks for every chunk, so nothing is copied.
    pub fn may_use(&self, user: &CachedUser, env: &EnvName) -> bool {
        self.data()
            .environments
            .get(env)
            .is_some_and(|env| can_use(&user.access, &env.access_groups))
    }

    /// The environment as a record names it. A replica that hasn't read an
    /// environment yet knows its name alone, and then the ID is nil: no
    /// record is lost for it.
    pub fn environment_ref(&self, name: &EnvName) -> EnvRef {
        EnvRef {
            id: self
                .data()
                .environments
                .get(name)
                .map_or(Uuid::nil(), |env| env.id),
            name: name.to_string(),
        }
    }

    /// The environment as the record of a model call keeps it: what it is
    /// and its labels now. Every call asks, so the models aren't copied.
    pub fn environment_labels(&self, name: &EnvName) -> Option<(EnvRef, serde_json::Value)> {
        let data = self.data();
        let env = data.environments.get(name)?;
        let of = EnvRef {
            id: env.id,
            name: env.name.to_string(),
        };
        Some((of, env.labels.clone()))
    }

    /// The user as cached, or as read since the last reload.
    pub fn user(&self, id: &Uuid) -> Option<CachedUser> {
        if let Some(user) = self.data().users.get(id) {
            return Some(user.clone());
        }
        self.loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .map(|(_, user)| user.clone())
    }

    /// Whether `caller` may call the entry (D341): a person may when the
    /// entry isn't a Sekisho agent's address, otherwise only a person who
    /// holds Call on that agent (an admin, or a member of an admin group,
    /// holds every level). An agent principal, meaning a key owned by an
    /// agent, never may call a Sekisho agent, whatever it or its groups were
    /// granted, and may call another A2A agent only with a grant that the
    /// entry's owner or an admin approved for the revision in force (D340).
    /// A caller the cache doesn't know fails closed. The one judgment the
    /// route, the card, the tools and a running call all use.
    pub fn may_call(&self, caller: &Caller, entry: &EnvAgent) -> bool {
        // A key limited to some servers and agents reaches only those, a
        // limit that only narrows (D337). A key the cache doesn't know fails
        // closed.
        if let Some(id) = &caller.key
            && !self
                .key(id)
                .is_some_and(|key| key.limits.allows_entry(entry.entry_id))
        {
            return false;
        }
        let Some(user) = self.user(&caller.user) else {
            return false;
        };
        if user.agent.is_some() {
            // An agent calls another agent only with a grant that its owner
            // or an admin approved for the revision in force (D340); an
            // agent that is a Sekisho agent's address is never called by one.
            return entry.linked.is_none() && self.data().tools.may_call(user.id, entry.entry_id);
        }
        let Some(linked) = entry.linked else {
            return true;
        };
        let data = self.data();
        let grants = data
            .agent_grants
            .get(&linked)
            .map_or(&[][..], Vec::as_slice);
        let admin = is_admin(user.admin_mark, &user.access, &self.admin_groups);
        held(grants, user.id, &user.access, admin).contains(&AgentLevel::Call)
    }

    /// The name of the Sekisho agent an entry is the address of, if any.
    pub fn linked_agent_name(&self, entry: &EnvAgent) -> Option<String> {
        self.user(&entry.linked?)?.agent
    }

    /// The user, read from the database once if the cache doesn't have them
    /// yet (they signed in since the last reload); kept until the next
    /// reload. `None` for an unknown user.
    pub async fn user_or_load(
        &self,
        store: &Store,
        id: &Uuid,
    ) -> Result<Option<CachedUser>, StoreError> {
        if let Some(user) = self.user(id) {
            return Ok(Some(user));
        }
        let seen = self.reloads.load(Ordering::SeqCst);
        let user = match store.user(id).await {
            Ok(user) => user,
            Err(StoreError::NotFound) => return Ok(None),
            Err(error) => return Err(error),
        };
        let cached = CachedUser {
            id: user.id,
            access: user.access(),
            admin_mark: user.admin,
            agent: user.agent.then(|| user.name.clone()),
            name: if user.agent { user.name } else { user.email },
        };
        self.loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(cached.id, (seen, cached.clone()));
        Ok(Some(cached))
    }

    /// Why `key` may not be used at `now`, if it may not: its own state, then
    /// whether its owner may use the environment, and for an agent's key
    /// (D336) whether its creator still may make it work. The one judgment
    /// every path uses (models, MCP, A2A and a running stream), so none
    /// can forget a part of it.
    ///
    /// An agent's key is `invalid` unless its creator exists, is a person,
    /// isn't disabled or refused by the identity provider, holds Run on the
    /// agent (an admin or a member of an admin group holds every level), and
    /// may use the environment. Every other reading fails closed: a key owned
    /// by an agent with no creator, or a creator on a person's key, is
    /// `invalid`.
    pub fn key_refusal(
        &self,
        key: &CachedKey,
        owner: &CachedUser,
        env: &CachedEnvironment,
        now: OffsetDateTime,
    ) -> Option<&'static str> {
        if let Some(reason) = crate::credential::refusal(key, now) {
            return Some(reason);
        }
        if !can_use(&owner.access, &env.access_groups) {
            return Some("invalid");
        }
        match (&owner.agent, key.creator) {
            (None, None) => None,
            (Some(_), Some(creator)) => {
                let usable = self
                    .user(&creator)
                    .is_some_and(|creator| self.may_run(owner.id, &creator, env));
                (!usable).then_some("invalid")
            }
            _ => Some("invalid"),
        }
    }

    /// Whether `person` holds Run on the agent with this user ID and may use
    /// `env`: the one judgment an agent's key and a delegated token (D342)
    /// both depend on. An agent principal never holds Run on an agent, and an
    /// admin (marked, or in one of the admin groups) holds it on every one.
    fn may_run(&self, agent: Uuid, person: &CachedUser, env: &CachedEnvironment) -> bool {
        let data = self.data();
        let grants = data.agent_grants.get(&agent).map_or(&[][..], Vec::as_slice);
        creator_keeps_key(
            grants,
            person.id,
            person.agent.is_some(),
            &person.access,
            person.admin_mark,
            &self.admin_groups,
            &env.access_groups,
        )
    }

    /// Why a person may not act as an agent in `env` now (D342), if they may
    /// not: they must hold Run on the agent and use the environment, and the
    /// agent must be an agent that may use it too (so not disabled). The one
    /// reason, `delegation_refused`, for every part, so a refusal tells
    /// nothing about which part failed. Shared by the exchange and every
    /// route, so the two cannot disagree.
    pub fn delegation_refusal(
        &self,
        person: &CachedUser,
        agent: &CachedUser,
        env: &CachedEnvironment,
    ) -> Option<&'static str> {
        let usable = agent.agent.is_some()
            && can_use(&agent.access, &env.access_groups)
            && self.may_run(agent.id, person, env);
        (!usable).then_some("delegation_refused")
    }

    /// The keys accepted since they were last saved (D407). Every route that
    /// accepts a key marks it there, and a running stream doesn't.
    pub fn key_uses(&self) -> &KeyUses {
        &self.key_uses
    }

    /// Whether the session ended within the last 65 minutes.
    pub fn session_ended(&self, id: &Uuid) -> bool {
        self.data().ended_sessions.contains(id)
    }

    /// The claims of a session token whose signature was checked, by the
    /// SHA-256 of the token: `None` if it wasn't, or it has expired at `now`,
    /// or the key that signed it is no longer published. Only the signature
    /// and the claims' time are remembered: who the person is, whether the
    /// session ended and every other check still run on each request.
    pub fn verified_token(&self, sha256: [u8; 32], now: OffsetDateTime) -> Option<SessionClaims> {
        let published = self.data();
        let mut verified = self.verified.lock().unwrap_or_else(PoisonError::into_inner);
        let token = verified.get(&sha256)?;
        if token.claims.exp <= now.unix_timestamp()
            || !published.public_keys.contains_key(&token.kid)
        {
            verified.remove(&sha256);
            return None;
        }
        Some(token.claims.clone())
    }

    /// Remembers that the signature of the session token with this SHA-256
    /// was checked, for [`AuthCache::verified_token`]. Not a token that has
    /// expired at `now` or whose key `kid` isn't published. At
    /// [`VERIFIED_TOKENS`] entries, the expired ones go first (swept at most
    /// once a second, so a cache full of live tokens isn't scanned on every
    /// insert), then an arbitrary one: what is forgotten is only verified
    /// again.
    pub fn remember_token(
        &self,
        sha256: [u8; 32],
        kid: &str,
        claims: SessionClaims,
        now: OffsetDateTime,
    ) {
        let now = now.unix_timestamp();
        if claims.exp <= now || !self.data().public_keys.contains_key(kid) {
            return;
        }
        let mut verified = self.verified.lock().unwrap_or_else(PoisonError::into_inner);
        if verified.len() >= VERIFIED_TOKENS && !verified.contains_key(&sha256) {
            if now.saturating_sub(self.last_sweep.load(Ordering::Relaxed)) >= 1 {
                verified.retain(|_, token| token.claims.exp > now);
                self.last_sweep.store(now, Ordering::Relaxed);
                self.sweeps.fetch_add(1, Ordering::Relaxed);
            }
            if verified.len() >= VERIFIED_TOKENS
                && let Some(evicted) = verified.keys().next().copied()
            {
                verified.remove(&evicted);
            }
        }
        verified.insert(
            sha256,
            VerifiedToken {
                kid: kid.to_owned(),
                claims,
            },
        );
    }

    /// The claims of a delegated token whose signature was checked, by the
    /// SHA-256 of the token (D342): `None` if it wasn't, or it has expired
    /// at `now`, or its key is no longer published. As for a session token,
    /// everything else is checked again on each request.
    pub fn verified_delegated(
        &self,
        sha256: [u8; 32],
        now: OffsetDateTime,
    ) -> Option<DelegatedClaims> {
        let published = self.data();
        let mut verified = self
            .verified_delegated
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let token = verified.get(&sha256)?;
        if token.claims.exp <= now.unix_timestamp()
            || !published.public_keys.contains_key(&token.kid)
        {
            verified.remove(&sha256);
            return None;
        }
        Some(token.claims.clone())
    }

    /// Remembers that the signature of the delegated token with this SHA-256
    /// was checked. Never past the token's own `exp`: nothing is kept for an
    /// expired token, and a read after `exp` forgets it.
    pub fn remember_delegated(
        &self,
        sha256: [u8; 32],
        kid: &str,
        claims: DelegatedClaims,
        now: OffsetDateTime,
    ) {
        let now = now.unix_timestamp();
        if claims.exp <= now || !self.data().public_keys.contains_key(kid) {
            return;
        }
        let mut verified = self
            .verified_delegated
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // As for session tokens: at the limit, the expired go first, swept at
        // most once a second, then an arbitrary one.
        if verified.len() >= VERIFIED_TOKENS && !verified.contains_key(&sha256) {
            if now.saturating_sub(self.last_delegated_sweep.load(Ordering::Relaxed)) >= 1 {
                verified.retain(|_, token| token.claims.exp > now);
                self.last_delegated_sweep.store(now, Ordering::Relaxed);
                self.sweeps.fetch_add(1, Ordering::Relaxed);
            }
            if verified.len() >= VERIFIED_TOKENS
                && let Some(evicted) = verified.keys().next().copied()
            {
                verified.remove(&evicted);
            }
        }
        verified.insert(
            sha256,
            VerifiedDelegated {
                kid: kid.to_owned(),
                claims,
            },
        );
    }

    /// How many session tokens are remembered.
    pub fn remembered_tokens(&self) -> usize {
        self.verified
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// How many delegated tokens are remembered.
    pub fn remembered_delegated(&self) -> usize {
        self.verified_delegated
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// How many times the remembered tokens were swept for expired ones, for
    /// tests.
    pub fn token_sweeps(&self) -> u64 {
        self.sweeps.load(Ordering::Relaxed)
    }

    /// How many session tokens were verified in full (found in no cache), for
    /// tests and diagnostics.
    pub fn token_verifications(&self) -> u64 {
        self.verifications.load(Ordering::Relaxed)
    }

    pub(crate) fn count_token_verification(&self) {
        self.verifications.fetch_add(1, Ordering::Relaxed);
    }

    /// A published signing key by its `kid`.
    pub fn public_key(&self, kid: &str) -> Option<PublicKey> {
        self.data().public_keys.get(kid).cloned()
    }

    /// The environment's MCP servers `user` can use now, sorted by target:
    /// those that need no sign-in and, where `personal` allows the person's
    /// own accounts, those they are connected to. `pick` keeps what it wants
    /// of each.
    fn usable_servers<T>(
        &self,
        env: &EnvName,
        user: Uuid,
        personal: bool,
        pick: impl Fn(&EnvServer) -> Option<T>,
    ) -> Vec<(String, T)> {
        let data = self.data();
        let usable = |server: &&EnvServer| match server.sign_in {
            ServerSignIn::None => true,
            ServerSignIn::OAuth | ServerSignIn::PersonalHeader { .. } => {
                personal
                    && data.connected.contains(&ConnectionKey {
                        user,
                        entry: server.entry_id,
                        url: server.url.clone(),
                        cap: server.cap.clone(),
                    })
            }
            ServerSignIn::Unknown | ServerSignIn::Unsupported(_) => false,
        };
        let mut servers: Vec<(String, T)> = data
            .mcp_servers
            .get(env)
            .into_iter()
            .flatten()
            .filter(usable)
            .filter_map(|server| pick(server).map(|t| (server.target.clone(), t)))
            .collect();
        servers.sort_by(|a, b| a.0.cmp(&b.0));
        servers
    }

    /// What `user` reaches on the environment's MCP endpoint now (D337):
    /// the servers they can use, narrowed by the key's limits (`None` for a
    /// session, which is never narrowed).
    pub fn mcp_reach(
        &self,
        key: Option<&CachedKey>,
        env: &EnvName,
        user: Uuid,
        personal: bool,
    ) -> Reach {
        let usable = self.usable_servers(env, user, personal, |s| {
            Some((s.entry_id, s.tools.clone(), s.url.clone()))
        });
        // An agent (D339) reaches the read-only tools of the servers that
        // were probed and the tools of its fresh grants, never everything. A
        // user the cache doesn't know is treated as one: fail closed.
        let agent = self.user(&user).is_none_or(|u| u.agent.is_some());
        if agent {
            let data = self.data();
            let sets: Vec<BTreeSet<String>> = usable
                .iter()
                .map(|(_, (entry, _, url))| data.tools.tools_of(user, *entry, url))
                .collect();
            let servers: Vec<AgentReachable<'_>> = usable
                .iter()
                .zip(&sets)
                .map(|((target, (entry, tools, _)), set)| AgentReachable {
                    server: Reachable {
                        target,
                        entry: *entry,
                        env_tools: tools.as_deref(),
                    },
                    tools: Some(set),
                })
                .collect();
            return agent_reach(key.map(|k| &*k.limits), &servers);
        }
        let servers: Vec<Reachable<'_>> = usable
            .iter()
            .map(|(target, (entry, tools, _))| Reachable {
                target,
                entry: *entry,
                env_tools: tools.as_deref(),
            })
            .collect();
        reach(key.map(|k| &*k.limits), &servers)
    }

    /// Whether `user` reaches `tool` of `env`'s server `target` now, as the
    /// gateway's rules judge it. For the record of a call alone: nothing is
    /// allowed by it.
    pub(crate) fn mcp_tool_reach(
        &self,
        key: Option<&CachedKey>,
        env: &EnvName,
        (user, personal): (Uuid, bool),
        (target, tool): (&str, &str),
    ) -> ToolReach {
        let usable = self.usable_servers(env, user, personal, |server| {
            (server.target == target).then(|| server.tools.clone())
        });
        let Some((_, listed)) = usable.into_iter().next() else {
            return ToolReach::NoServer;
        };
        let reach = self.mcp_reach(key, env, user, personal);
        let granted = if reach.unlimited {
            listed.is_none_or(|tools| tools.iter().any(|name| name == tool))
        } else {
            match reach.servers.get(target) {
                Some(Tools::All) => true,
                Some(Tools::Only(tools)) => tools.contains(tool),
                None => false,
            }
        };
        if granted {
            ToolReach::Reached
        } else {
            ToolReach::NotGranted
        }
    }

    /// The entry behind `env`'s server `target`, while it is listed.
    pub(crate) fn mcp_entry(&self, env: &EnvName, target: &str) -> Option<Uuid> {
        self.data()
            .mcp_servers
            .get(env)?
            .iter()
            .find(|server| server.target == target)
            .map(|server| server.entry_id)
    }

    /// The grant `user`, an agent, holds for `tool` of `env`'s server
    /// `target`, and the SHA-256 of the tool's definition (D365). Nothing for
    /// a person, who needs neither.
    pub(crate) fn mcp_grant(
        &self,
        env: &EnvName,
        user: Uuid,
        target: &str,
        tool: &str,
    ) -> (Option<Uuid>, Option<[u8; 32]>) {
        if self.user(&user).is_none_or(|user| user.agent.is_none()) {
            return (None, None);
        }
        let data = self.data();
        data.mcp_servers
            .get(env)
            .into_iter()
            .flatten()
            .find(|server| server.target == target)
            .map_or((None, None), |server| {
                data.tools
                    .granted_by(user, server.entry_id, &server.url, tool)
            })
    }

    /// The grant the agent `user` calls the A2A entry with, and the SHA-256
    /// of the revision it was approved for.
    pub(crate) fn a2a_grant(&self, user: Uuid, entry: Uuid) -> Option<GrantRef> {
        self.data().tools.a2a.get(&(user, entry)).copied()
    }

    /// The names of the environment's MCP servers `user` can use now, sorted:
    /// those that need no sign-in and, where `personal` allows the person's
    /// own accounts, those they are connected to.
    pub fn mcp_targets(&self, env: &EnvName, user: Uuid, personal: bool) -> Vec<String> {
        self.usable_servers(env, user, personal, |_| Some(()))
            .into_iter()
            .map(|(target, ())| target)
            .collect()
    }

    /// The servers among those `user` can use now whose entries keep their
    /// `instructions` (D296): target, entry and URL, in target order.
    pub fn mcp_kept(
        &self,
        env: &EnvName,
        user: Uuid,
        personal: bool,
    ) -> Vec<(String, Uuid, String)> {
        self.usable_servers(env, user, personal, |server| {
            server
                .keep_instructions
                .then(|| (server.entry_id, server.url.clone()))
        })
        .into_iter()
        .map(|(target, (entry, url))| (target, entry, url))
        .collect()
    }

    /// The names of every server `env` lists: not those quarantined or
    /// removed, and whether or not anyone is connected to them.
    pub fn mcp_listed(&self, env: &EnvName) -> Vec<String> {
        self.data()
            .mcp_servers
            .get(env)
            .into_iter()
            .flatten()
            .map(|server| server.target.clone())
            .collect()
    }

    /// Whether `env` lists a server called `target`.
    pub fn mcp_server_listed(&self, env: &EnvName, target: &str) -> bool {
        self.data()
            .mcp_servers
            .get(env)
            .into_iter()
            .flatten()
            .any(|server| server.target == target)
    }

    /// Whether people sign in to `env`'s server `target`, so that the gateway
    /// gets a token for each call to it.
    pub(crate) fn mcp_signed_in_to(&self, env: &EnvName, target: &str) -> bool {
        let data = self.data();
        let servers = data.mcp_servers.get(env).into_iter().flatten();
        servers.filter(|s| s.target == target).any(|s| {
            matches!(
                s.sign_in,
                ServerSignIn::OAuth | ServerSignIn::PersonalHeader { .. }
            )
        })
    }

    /// The agent `env` lists as `target`: not one quarantined or removed. It
    /// may have no interface (see [`EnvAgent::interface`]).
    pub fn a2a_agent(&self, env: &EnvName, target: &str) -> Option<EnvAgent> {
        self.data()
            .a2a_agents
            .get(env)
            .into_iter()
            .flatten()
            .find(|agent| agent.target == target)
            .cloned()
    }

    /// Whether quarantine is what keeps a server called `target` off `env`'s
    /// endpoint. For the record of a refusal only: nothing is allowed by it.
    pub fn mcp_quarantined(&self, env: &EnvName, target: &str) -> bool {
        self.data()
            .quarantined
            .get(env)
            .is_some_and(|held| held.mcp_servers.contains(target))
    }

    /// [`mcp_quarantined`](Self::mcp_quarantined), for an A2A agent.
    pub fn a2a_quarantined(&self, env: &EnvName, target: &str) -> bool {
        self.data()
            .quarantined
            .get(env)
            .is_some_and(|held| held.a2a_agents.contains(target))
    }

    /// `None` while `env` lists every one of `targets` on its MCP endpoint;
    /// otherwise whether quarantine holds one that is gone. One read, so a
    /// reload can't part the two answers.
    pub(crate) fn mcp_gone<'a>(
        &self,
        env: &EnvName,
        targets: impl IntoIterator<Item = &'a str>,
    ) -> Option<bool> {
        let data = self.data();
        let listed = data.mcp_servers.get(env);
        let held = data.quarantined.get(env);
        targets
            .into_iter()
            .filter(|target| !listed.into_iter().flatten().any(|s| s.target == *target))
            .map(|target| held.is_some_and(|held| held.mcp_servers.contains(target)))
            .reduce(|one, other| one || other)
    }

    /// [`a2a_agent`](Self::a2a_agent), or where there is none whether
    /// quarantine is why, from one read.
    pub(crate) fn a2a_agent_or_held(&self, env: &EnvName, target: &str) -> Result<EnvAgent, bool> {
        let data = self.data();
        data.a2a_agents
            .get(env)
            .into_iter()
            .flatten()
            .find(|agent| agent.target == target)
            .cloned()
            .ok_or_else(|| {
                data.quarantined
                    .get(env)
                    .is_some_and(|held| held.a2a_agents.contains(target))
            })
    }

    /// Every session token's `iss`.
    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    /// Where clients reach the gateway.
    pub fn gateway_url(&self) -> &str {
        &self.gateway_url
    }

    /// Reloads on `Keys`, `Environments`, `Users`, `Sessions`, `SigningKeys`,
    /// `Catalog`, `McpServers` and `McpConnections` notifications from any replica, every
    /// [`SAFETY_NET`] regardless, and about a second after a reload that failed
    /// or took too long ([`Patience`]).
    pub fn spawn_refresh(self: &Arc<Self>, store: Store) -> JoinHandle<()> {
        self.spawn_refresh_every(store, SAFETY_NET)
    }

    /// [`AuthCache::spawn_refresh`] with another safety-net period. The task
    /// ends when the cache is dropped or the store's pool is closed.
    pub fn spawn_refresh_every(
        self: &Arc<Self>,
        store: Store,
        safety_net: Duration,
    ) -> JoinHandle<()> {
        let cache = Arc::downgrade(self);
        tokio::spawn(refresh(cache, store, safety_net))
    }
}

/// Reloads the cache within its limits and says whether that worked; `None`
/// once the cache is gone.
async fn reload(
    cache: &Weak<AuthCache>,
    connection: &mut OwnConnection,
    patience: &mut Patience,
) -> Option<bool> {
    let cache = cache.upgrade()?;
    let reloaded = connection
        .within(patience, async |store, limit| {
            cache
                .reload_within(&store, limit)
                .await
                .inspect_err(|error| tracing::warn!(%error, "auth cache reload failed"))
                .ok()
        })
        .await;
    if reloaded.is_none() {
        tracing::warn!("the auth cache keeps its previous data; reloading again in about a second");
    }
    Some(reloaded.is_some())
}

async fn refresh(cache: Weak<AuthCache>, store: Store, safety_net: Duration) {
    // Never behind the requests: on a busy replica a revocation would wait
    // with them.
    let mut connection = OwnConnection::new(&store);
    let mut patience = Patience::new("auth cache reload");
    let mut changes = loop {
        match store.listen().await {
            Ok(changes) => break changes,
            Err(error) => {
                tracing::warn!(%error, "auth cache cannot listen for changes; retrying");
                // Until it can, it looks for changes itself.
                if store.pool().is_closed()
                    || reload(&cache, &mut connection, &mut patience)
                        .await
                        .is_none()
                {
                    return;
                }
                tokio::time::sleep(retry_pause()).await;
            }
        }
    };
    let mut ticker = tokio::time::interval(safety_net);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ticker.tick().await; // the first tick is immediate
    loop {
        // The first time too: changes between load() and the subscription
        // were not announced to us.
        let Some(reloaded) = reload(&cache, &mut connection, &mut patience).await else {
            return;
        };
        let mut retry = pin!(tokio::time::sleep(retry_pause()));
        loop {
            tokio::select! {
                change = changes.next() => match change {
                    Some(kind) if changes_auth(kind) => {
                        // Take whatever else is already queued, so a burst reloads once.
                        while let Ok(Some(_)) = tokio::time::timeout(Duration::ZERO, changes.next()).await {}
                        break;
                    }
                    Some(_) => {}
                    None => return, // the pool was closed
                },
                _ = ticker.tick() => break,
                () = &mut retry, if !reloaded => break,
            }
        }
    }
}
