use std::collections::HashMap;
use std::time::Duration;

use sekisho_core::access::{Access, can_use};
use sekisho_core::agents::AccessGrant;
use sekisho_core::audit::{AuditContext, AuditEvent, EnvRef};
use sekisho_core::formats::ProviderKind;
use sekisho_core::key_limits::KeyLimits;
use sekisho_core::keys::{EnvKeyId, KeyState, effective_state, generate_key, with_access};
use sekisho_core::names::{EnvName, ModelName};
use sekisho_core::session_token::PublicKey;
use serde_json::{Value, json};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::agents::grants_by_agent;
use crate::audit::change::{KeyRecord, Who, change_event, who};
use crate::audit::record;
use crate::error::{FieldError, bad_column, check, check_label, violates};
use crate::key_life;
use crate::key_limits::{self, LimitsSpec};
use crate::mcp::{
    ConnectionKey, EnvAgent, EnvServer, QuarantinedTargets, agents_in, connected_keys_in,
    env_servers_in, quarantined_in,
};
use crate::notify::{ChangeKind, notify};
use crate::sessions::ENDED_SESSIONS_KEPT;
use crate::signing_keys;
use crate::tool_grants::{ToolAccess, tool_access_in};
use crate::users::{UserAccess, accesses, user_accesses};
use crate::{Result, Store, StoreError, patience};

/// An environment key, without its secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvKey {
    pub id: EnvKeyId,
    pub environment: EnvName,
    /// The user the key belongs to.
    pub owner: Uuid,
    pub name: String,
    pub expires_at: Option<OffsetDateTime>,
    pub suspended: bool,
    /// An admin suspended the key: only an admin resumes it.
    pub suspended_by_admin: bool,
    pub revoked_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
    /// The last UTC day the key was used (D407), up to about a minute late;
    /// `None` when none was recorded.
    pub last_used_on: Option<Date>,
    /// Whether the key may use its owner's connected accounts. Set when the
    /// key is made, and never changed.
    pub personal_connections: bool,
    /// For an agent's key, the person who made it (D336); `None` for a
    /// person's own. The hooks judge the key by this person too
    /// (`AuthCache::key_refusal`): [`EnvKey::state`] can't, since who holds
    /// Run depends on `SEKISHO_ADMIN_GROUPS`, which the store doesn't know.
    pub creator: Option<Uuid>,
    /// What the key is limited to, beyond its environment (D337). Fixed when
    /// the key is made.
    pub limits: KeyLimits,
    /// Whether the owner may use the key's environment, as read: not
    /// disabled, not refused at the identity provider, and in one of its
    /// access groups.
    pub owner_can_use: bool,
}

impl EnvKey {
    /// The key's state at `now`; an active key is `Invalid` while its owner
    /// may not use the environment.
    pub fn state(&self, now: OffsetDateTime) -> KeyState {
        with_access(
            effective_state(self.revoked_at, self.suspended, self.expires_at, now),
            self.owner_can_use,
        )
    }
}

/// An environment as the auth cache needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvAccess {
    pub id: Uuid,
    pub name: EnvName,
    pub access_groups: Vec<String>,
    pub owner: Option<Uuid>,
    /// The admin's labels, copied to the record of each model call (D364).
    pub labels: Value,
    /// The models the environment lists, in its order.
    pub models: Vec<EnvModel>,
}

/// A model an environment lists, with its provider and that one's kind, for
/// checking which client APIs reach it and which other models a request to
/// it may name. A model's name and provider never change, so
/// [`ChangeKind::Environments`] covers every change to these lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvModel {
    pub name: ModelName,
    pub provider: Uuid,
    pub kind: ProviderKind,
}

/// Everything the hooks' auth cache holds, read at one point in time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthSnapshot {
    /// Every key, revoked ones included, with the SHA-256 of its secret.
    pub keys: Vec<(EnvKey, [u8; 32])>,
    /// Every environment, by name.
    pub environments: Vec<EnvAccess>,
    /// Every user, by ID.
    pub users: Vec<UserAccess>,
    /// Sessions ended within [`ENDED_SESSIONS_KEPT`], by ID.
    pub ended_sessions: Vec<Uuid>,
    /// The signing keys published at the snapshot's time.
    pub public_keys: Vec<PublicKey>,
    /// Each environment's remote MCP servers ([`Store::env_servers`]); none
    /// where its names clash.
    pub mcp_servers: HashMap<EnvName, Vec<EnvServer>>,
    /// Each environment's A2A agents ([`Store::env_agents`], without cards);
    /// none where its names clash.
    pub a2a_agents: HashMap<EnvName, Vec<EnvAgent>>,
    /// What quarantine keeps out of each environment, for the record of a
    /// refusal alone: nothing is allowed by it.
    pub quarantined: HashMap<EnvName, QuarantinedTargets>,
    /// [`Store::connected_keys`].
    pub connected: Vec<ConnectionKey>,
    /// Who holds which level on each agent, by the agent's user ID (D335):
    /// the agents that have any grant, sorted by ID.
    pub agent_grants: Vec<(Uuid, Vec<AccessGrant>)>,
    /// What the probes saw of MCP servers' tools and which agents hold
    /// fresh grants (D339, D340).
    pub tool_access: ToolAccess,
}

/// Expands to the key query up to its filter.
macro_rules! select_keys {
    () => {
        "select k.id, k.environment_id, e.name as environment, e.access_groups, k.owner_id, k.name, k.expires_at, \
         k.suspended, k.suspended_by_admin, k.revoked_at, k.created_at, k.last_used_on, k.secret_sha256, \
         k.personal_connections, k.created_by, k.models, k.entries, k.tools_limited \
         from env_keys k join environments e on e.id = k.environment_id"
    };
}

fn validate(name: &str, expires_at: Option<OffsetDateTime>) -> Vec<FieldError> {
    let mut errors = Vec::new();
    check_label(&mut errors, "name", name);
    if expires_at.is_some_and(|at| at <= OffsetDateTime::now_utc()) {
        errors.push(FieldError::new("expires_at", "must be in the future"));
    }
    errors
}

/// A key as read, before its owner's access is known.
struct KeyRow {
    key: EnvKey,
    secret_sha256: [u8; 32],
    access_groups: Vec<String>,
}

fn from_row(row: &PgRow) -> Result<KeyRow> {
    let id: String = row.try_get("id")?;
    let environment: String = row.try_get("environment")?;
    let sha: Vec<u8> = row.try_get("secret_sha256")?;
    let key = EnvKey {
        id: EnvKeyId::parse(&id).ok_or_else(|| bad_column("key id", &id))?,
        environment: EnvName::parse(&environment)
            .map_err(|_| bad_column("environment name", &environment))?,
        owner: row.try_get("owner_id")?,
        name: row.try_get("name")?,
        expires_at: row.try_get("expires_at")?,
        suspended: row.try_get("suspended")?,
        suspended_by_admin: row.try_get("suspended_by_admin")?,
        revoked_at: row.try_get("revoked_at")?,
        created_at: row.try_get("created_at")?,
        last_used_on: row.try_get("last_used_on")?,
        personal_connections: row.try_get("personal_connections")?,
        creator: row.try_get("created_by")?,
        limits: key_limits::from_columns(
            row.try_get("models")?,
            row.try_get("entries")?,
            row.try_get("tools_limited")?,
        )?,
        owner_can_use: false,
    };
    let secret_sha256 = sha
        .try_into()
        .map_err(|_| bad_column("secret hash", "not 32 bytes"))?;
    Ok(KeyRow {
        key,
        secret_sha256,
        access_groups: row.try_get("access_groups")?,
    })
}

/// Fills in each key's `owner_can_use` from its owner's access.
fn with_owners(rows: Vec<KeyRow>, access: &HashMap<Uuid, Access>) -> Vec<(EnvKey, [u8; 32])> {
    rows.into_iter()
        .map(|mut r| {
            r.key.owner_can_use = access
                .get(&r.key.owner)
                .is_some_and(|a| can_use(a, &r.access_groups));
            (r.key, r.secret_sha256)
        })
        .collect()
}

/// The keys `rows` read, with their owners' access read on `conn`.
async fn keys_with_owners(
    conn: &mut PgConnection,
    rows: &[PgRow],
) -> Result<Vec<(EnvKey, [u8; 32])>> {
    let mut rows = rows.iter().map(from_row).collect::<Result<Vec<_>>>()?;
    key_limits::fill_tools(conn, rows.iter_mut().map(|r| &mut r.key)).await?;
    let mut owners: Vec<Uuid> = rows.iter().map(|r| r.key.owner).collect();
    owners.sort();
    owners.dedup();
    let access = accesses(conn, &owners).await?;
    Ok(with_owners(rows, &access))
}

/// The key as read on `conn`, with its owner's access.
pub(crate) async fn read_key(conn: &mut PgConnection, id: &EnvKeyId) -> Result<EnvKey> {
    let rows = sqlx::query(concat!(select_keys!(), " where k.id = $1"))
        .bind(id.as_str())
        .fetch_all(&mut *conn)
        .await?;
    keys_with_owners(conn, &rows)
        .await?
        .pop()
        .map(|(key, _)| key)
        .ok_or(StoreError::NotFound)
}

/// What a change to a key records: whose it is, who made it, and the key as
/// it stands.
pub(crate) struct KeyAbout {
    pub id: String,
    pub name: String,
    /// The person or the agent the key belongs to, whom the record is about.
    pub owner: Who,
    /// For an agent's key, the person who made it.
    pub creator: Option<Who>,
    pub expires_at: Option<OffsetDateTime>,
    environment: EnvRef,
    pub state: KeyRecord,
}

/// What happens to a key: a person's is recorded as `key.*`, an agent's as
/// `agent_key.*`.
#[derive(Clone, Copy)]
pub(crate) enum KeyChange {
    Created,
    Suspended,
    Resumed,
    Revoked,
    Rotated,
}

impl KeyAbout {
    /// The record of `change`, made by `ctx`, with `before` as the key was
    /// and `extra` beside what every key's record says.
    pub fn event(
        &self,
        ctx: &AuditContext,
        change: KeyChange,
        before: Option<&KeyRecord>,
        extra: Value,
        now: OffsetDateTime,
    ) -> AuditEvent {
        let agent = self.owner.agent;
        let name = match change {
            KeyChange::Created if agent => "agent_key.created",
            KeyChange::Created => "key.created",
            KeyChange::Suspended if agent => "agent_key.suspended",
            KeyChange::Suspended => "key.suspended",
            KeyChange::Resumed if agent => "agent_key.resumed",
            KeyChange::Resumed => "key.resumed",
            KeyChange::Revoked if agent => "agent_key.revoked",
            KeyChange::Revoked => "key.revoked",
            // Only an agent's key is rotated.
            KeyChange::Rotated => "agent_key.rotated",
        };
        let mut details = serde_json::Map::new();
        details.insert("key_id".into(), self.id.as_str().into());
        details.insert("key_name".into(), self.name.as_str().into());
        if let Some(creator) = &self.creator {
            details.insert("created_by".into(), creator.id.to_string().into());
            details.insert("creator".into(), creator.name.as_str().into());
        }
        if let Value::Object(extra) = extra {
            details.extend(extra);
        }
        change_event(
            ctx,
            name,
            self.owner.target(),
            before,
            Some(&self.state),
            now,
        )
        .with_environment(self.environment.clone())
        .with_details(Value::Object(details))
    }

    /// The record of its revocation, for `reason`, once it is revoked.
    pub fn revoked(
        &self,
        ctx: &AuditContext,
        reason: &'static str,
        now: OffsetDateTime,
    ) -> AuditEvent {
        let before = KeyRecord {
            revoked: false,
            ..self.state.clone()
        };
        self.event(ctx, KeyChange::Revoked, Some(&before), Value::Null, now)
            .with_reason(reason)
    }
}

/// The keys as they stand on `conn`, for their records.
pub(crate) async fn about_keys(conn: &mut PgConnection, ids: &[String]) -> Result<Vec<KeyAbout>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(concat!(
        select_keys!(),
        " where k.id = any($1) order by k.created_at, k.id"
    ))
    .bind(ids)
    .fetch_all(&mut *conn)
    .await?;
    let mut keys = Vec::with_capacity(rows.len());
    let mut environments: Vec<Uuid> = Vec::with_capacity(rows.len());
    for row in &rows {
        keys.push(from_row(row)?.key);
        environments.push(row.try_get("environment_id")?);
    }
    key_limits::fill_tools(conn, keys.iter_mut()).await?;
    let limits = key_limits::views_in(conn, &keys).await?;
    let mut people: Vec<Uuid> = keys.iter().map(|k| k.owner).collect();
    people.extend(keys.iter().filter_map(|k| k.creator));
    let known = who(conn, &people).await?;
    keys.iter()
        .zip(&limits)
        .zip(environments)
        .map(|((key, limits), environment)| {
            Ok(KeyAbout {
                id: key.id.to_string(),
                name: key.name.clone(),
                owner: known.get(&key.owner).cloned().ok_or(StoreError::NotFound)?,
                creator: key.creator.and_then(|id| known.get(&id).cloned()),
                expires_at: key.expires_at,
                environment: EnvRef {
                    id: environment,
                    name: key.environment.to_string(),
                },
                state: KeyRecord::new(key, limits),
            })
        })
        .collect()
}

/// [`about_keys`] for one key.
pub(crate) async fn about_key(conn: &mut PgConnection, id: &EnvKeyId) -> Result<KeyAbout> {
    about_keys(conn, &[id.to_string()])
        .await?
        .pop()
        .ok_or(StoreError::NotFound)
}

/// An environment's ID, name, access groups, owner and labels.
type EnvironmentRow = (Uuid, String, Vec<String>, Option<Uuid>, Value);

impl Store {
    /// Makes a key for `environment`, owned by `owner`, who must be able to
    /// use it. The token is returned once, here; only the hash of its secret
    /// is stored.
    pub async fn create_key(
        &self,
        environment: &EnvName,
        owner: Uuid,
        name: &str,
        expires_at: Option<OffsetDateTime>,
        ctx: &AuditContext,
    ) -> Result<(EnvKey, String)> {
        self.create_key_with(environment, owner, name, expires_at, false, ctx)
            .await
    }

    /// [`Store::create_key`], saying whether the key may use its owner's
    /// connected accounts.
    pub async fn create_key_with(
        &self,
        environment: &EnvName,
        owner: Uuid,
        name: &str,
        expires_at: Option<OffsetDateTime>,
        personal_connections: bool,
        ctx: &AuditContext,
    ) -> Result<(EnvKey, String)> {
        self.create_key_inner(
            environment,
            owner,
            name,
            expires_at,
            personal_connections,
            &LimitsSpec::default(),
            ctx,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn create_key_inner(
        &self,
        environment: &EnvName,
        owner: Uuid,
        name: &str,
        expires_at: Option<OffsetDateTime>,
        personal_connections: bool,
        limits: &LimitsSpec,
        ctx: &AuditContext,
    ) -> Result<(EnvKey, String)> {
        let mut errors = validate(name, expires_at);
        let mut tx = self.pool.begin().await?;
        let expires_at = key_life::end_of_new_key(&mut tx, expires_at)
            .await?
            .unwrap_or_else(|e| {
                errors.push(e);
                None
            });
        check(errors)?;
        // Users before environments: offboarding the owner waits for this
        // key, then revokes it.
        let known: Option<String> =
            sqlx::query_scalar("select kind from users where id = $1 for share")
                .bind(owner)
                .fetch_optional(&mut *tx)
                .await?;
        let env: Option<(Uuid, Vec<String>)> = sqlx::query_as(
            "select id, access_groups from environments where name = $1 for key share",
        )
        .bind(environment.as_str())
        .fetch_optional(&mut *tx)
        .await?;
        let (environment_id, access_groups) = env.ok_or(StoreError::NotFound)?;
        match known.as_deref() {
            None => {
                return Err(StoreError::Validation(vec![FieldError::new(
                    "owner",
                    format!("no user {owner}"),
                )]));
            }
            // An agent's keys name the person who made them and last at
            // most 90 days (D336): `create_agent_key` makes them.
            Some("agent") => {
                return Err(StoreError::Validation(vec![FieldError::new(
                    "owner",
                    "an agent's keys are made for the agent, naming who made them",
                )]));
            }
            Some(_) => {}
        }
        let access = accesses(&mut tx, &[owner])
            .await?
            .remove(&owner)
            .unwrap_or_default();
        if !can_use(&access, &access_groups) {
            let why = if access.disabled {
                "the owner is disabled".to_owned()
            } else if access.idp_refused {
                "the owner was refused at their identity provider".to_owned()
            } else {
                format!("the owner is in none of {environment}'s access groups")
            };
            return Err(StoreError::Validation(vec![FieldError::new(
                "environment",
                why,
            )]));
        }
        let generated = generate_key();
        sqlx::query(
            "insert into env_keys (id, environment_id, owner_id, name, secret_sha256, expires_at, \
             personal_connections) values ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(generated.id.as_str())
        .bind(environment_id)
        .bind(owner)
        .bind(name)
        .bind(&generated.secret_sha256[..])
        .bind(expires_at)
        .bind(personal_connections)
        .execute(&mut *tx)
        .await
        .map_err(|e| {
            if violates(&e, "env_keys_environment_id_name_key") {
                StoreError::Conflict(format!("{environment} already has a key named {name}"))
            } else {
                e.into()
            }
        })?;
        let resolved = key_limits::resolve(&mut tx, environment_id, environment, limits).await?;
        key_limits::write(&mut tx, &generated.id, &resolved).await?;
        notify(&mut tx, ChangeKind::Keys).await?;
        // Read back so timestamps carry the database's precision.
        let rows = sqlx::query(concat!(select_keys!(), " where k.id = $1"))
            .bind(generated.id.as_str())
            .fetch_all(&mut *tx)
            .await?;
        let (key, _) = keys_with_owners(&mut tx, &rows)
            .await?
            .pop()
            .ok_or(StoreError::NotFound)?;
        let extra = json!({ "personal_connections": personal_connections });
        let now = OffsetDateTime::now_utc();
        let made = about_key(&mut tx, &key.id).await?;
        let event = made.event(ctx, KeyChange::Created, None, extra, now);
        record(&mut tx, &event).await?;
        tx.commit().await?;
        Ok((key, generated.token))
    }

    /// The environment's keys, oldest first.
    pub async fn list_keys(&self, environment: &EnvName) -> Result<Vec<EnvKey>> {
        let mut tx = self.pool.begin().await?;
        let exists: bool =
            sqlx::query_scalar("select exists (select 1 from environments where name = $1)")
                .bind(environment.as_str())
                .fetch_one(&mut *tx)
                .await?;
        if !exists {
            return Err(StoreError::NotFound);
        }
        let rows = sqlx::query(concat!(
            select_keys!(),
            " where e.name = $1 order by k.created_at, k.name"
        ))
        .bind(environment.as_str())
        .fetch_all(&mut *tx)
        .await?;
        let keys = keys_with_owners(&mut tx, &rows).await?;
        tx.commit().await?;
        Ok(keys.into_iter().map(|(key, _)| key).collect())
    }

    /// The user's keys in every environment, oldest first.
    pub async fn list_user_keys(&self, owner: &Uuid) -> Result<Vec<EnvKey>> {
        let mut tx = self.pool.begin().await?;
        let rows = sqlx::query(concat!(
            select_keys!(),
            " where k.owner_id = $1 order by k.created_at, k.name"
        ))
        .bind(owner)
        .fetch_all(&mut *tx)
        .await?;
        let keys = keys_with_owners(&mut tx, &rows).await?;
        tx.commit().await?;
        Ok(keys.into_iter().map(|(key, _)| key).collect())
    }

    /// Every key, environment, user and recently ended session in one
    /// consistent read, for the auth cache.
    pub async fn auth_snapshot(&self, now: OffsetDateTime) -> Result<AuthSnapshot> {
        self.auth_snapshot_within(now, patience::MOST).await
    }

    /// [`Store::auth_snapshot`], which PostgreSQL gives up soon after `limit`.
    pub async fn auth_snapshot_within(
        &self,
        now: OffsetDateTime,
        limit: Duration,
    ) -> Result<AuthSnapshot> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("set transaction isolation level repeatable read, read only")
            .execute(&mut *tx)
            .await?;
        patience::limit_transaction(&mut tx, limit).await?;
        let mut key_rows = sqlx::query(concat!(select_keys!(), " order by k.id"))
            .fetch_all(&mut *tx)
            .await?
            .iter()
            .map(from_row)
            .collect::<Result<Vec<_>>>()?;
        key_limits::fill_tools(&mut tx, key_rows.iter_mut().map(|r| &mut r.key)).await?;
        let environments: Vec<EnvironmentRow> = sqlx::query_as(
            "select id, name, access_groups, owner_id, labels from environments order by name",
        )
        .fetch_all(&mut *tx)
        .await?;
        let ids: Vec<Uuid> = environments.iter().map(|(id, ..)| *id).collect();
        let mut servers = env_servers_in(&mut tx, &ids).await?;
        let mut agents = agents_in(&mut tx, &ids, &self.own, false).await?;
        let mut held = quarantined_in(&mut tx, &ids, &servers, &agents).await?;
        let connected = connected_keys_in(&mut tx).await?;
        let env_models: Vec<(String, String, Uuid, String)> = sqlx::query_as(
            "select e.name, m.name, p.id, p.kind from environment_models em \
             join environments e on e.id = em.environment_id \
             join models m on m.id = em.model_id \
             join providers p on p.id = m.provider_id \
             order by e.name, em.position",
        )
        .fetch_all(&mut *tx)
        .await?;
        let users = user_accesses(&mut tx, None).await?;
        let agent_grants = grants_by_agent(&mut tx)
            .await?
            .into_iter()
            .map(|(id, _, grants)| (id, grants))
            .collect();
        let tool_access = tool_access_in(&mut tx).await?;
        let ended_sessions: Vec<Uuid> =
            sqlx::query_scalar("select id from sessions where ended_at >= $1 order by id")
                .bind(now - ENDED_SESSIONS_KEPT)
                .fetch_all(&mut *tx)
                .await?;
        let public_keys = signing_keys::published(&mut tx, now).await?;
        tx.commit().await?;
        let access: HashMap<Uuid, Access> =
            users.iter().map(|u| (u.id, u.access.clone())).collect();
        let mut models: HashMap<String, Vec<EnvModel>> = HashMap::new();
        for (env, name, provider, kind) in env_models {
            let model = EnvModel {
                name: ModelName::parse(&name).map_err(|_| bad_column("model name", &name))?,
                provider,
                kind: ProviderKind::parse(&kind)
                    .ok_or_else(|| bad_column("provider kind", &kind))?,
            };
            models.entry(env).or_default().push(model);
        }
        let mut mcp_servers = HashMap::new();
        let mut a2a_agents = HashMap::new();
        let mut quarantined = HashMap::new();
        let environments = environments
            .into_iter()
            .map(|(id, name, access_groups, owner, labels)| {
                if let Some(Ok(list)) = servers.remove(&id) {
                    let name =
                        EnvName::parse(&name).map_err(|_| bad_column("environment name", &name))?;
                    mcp_servers.insert(name, list);
                }
                if let Some(Ok(list)) = agents.remove(&id) {
                    let name =
                        EnvName::parse(&name).map_err(|_| bad_column("environment name", &name))?;
                    a2a_agents.insert(name, list);
                }
                if let Some(targets) = held.remove(&id) {
                    let name =
                        EnvName::parse(&name).map_err(|_| bad_column("environment name", &name))?;
                    quarantined.insert(name, targets);
                }
                Ok(EnvAccess {
                    id,
                    models: models.remove(&name).unwrap_or_default(),
                    name: EnvName::parse(&name)
                        .map_err(|_| bad_column("environment name", &name))?,
                    access_groups,
                    owner,
                    labels,
                })
            })
            .collect::<Result<_>>()?;
        Ok(AuthSnapshot {
            keys: with_owners(key_rows, &access),
            environments,
            users,
            ended_sessions,
            public_keys,
            mcp_servers,
            a2a_agents,
            quarantined,
            connected,
            agent_grants,
            tool_access,
        })
    }

    /// The key and the SHA-256 of its secret, for checking a presented token.
    pub async fn find_key(&self, id: &EnvKeyId) -> Result<Option<(EnvKey, [u8; 32])>> {
        let mut tx = self.pool.begin().await?;
        let rows = sqlx::query(concat!(select_keys!(), " where k.id = $1"))
            .bind(id.as_str())
            .fetch_all(&mut *tx)
            .await?;
        let mut keys = keys_with_owners(&mut tx, &rows).await?;
        tx.commit().await?;
        Ok(keys.pop())
    }

    /// An admin suspends or resumes a key. An admin's suspension holds
    /// against the key's owner ([`Store::set_suspended_by_owner`]). A revoked
    /// key stays revoked: `Conflict("revoked")`.
    pub async fn set_suspended(
        &self,
        id: &EnvKeyId,
        suspended: bool,
        ctx: &AuditContext,
    ) -> Result<()> {
        self.suspend(id, suspended, true, ctx).await
    }

    /// The key's owner suspends or resumes it. A key an admin suspended stays
    /// suspended: `Conflict`.
    pub async fn set_suspended_by_owner(
        &self,
        id: &EnvKeyId,
        suspended: bool,
        ctx: &AuditContext,
    ) -> Result<()> {
        self.suspend(id, suspended, false, ctx).await
    }

    async fn suspend(
        &self,
        id: &EnvKeyId,
        suspended: bool,
        by_admin: bool,
        ctx: &AuditContext,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let (revoked_at, was_suspended, admin_suspended): (Option<OffsetDateTime>, bool, bool) =
            sqlx::query_as(
                "select revoked_at, suspended, suspended_by_admin from env_keys \
                 where id = $1 for update",
            )
            .bind(id.as_str())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(StoreError::NotFound)?;
        if revoked_at.is_some() {
            return Err(StoreError::Conflict("revoked".into()));
        }
        if !by_admin && !suspended && admin_suspended {
            return Err(StoreError::Conflict(
                "an admin suspended this key; an admin can resume it".into(),
            ));
        }
        // An admin's suspension is kept when the owner suspends the key too.
        let by_admin_now = if by_admin { suspended } else { admin_suspended };
        if (suspended, by_admin_now) == (was_suspended, admin_suspended) {
            return Ok(());
        }
        sqlx::query("update env_keys set suspended = $2, suspended_by_admin = $3 where id = $1")
            .bind(id.as_str())
            .bind(suspended)
            .bind(by_admin_now)
            .execute(&mut *tx)
            .await?;
        let key = about_key(&mut tx, id).await?;
        let before = KeyRecord {
            suspended: was_suspended,
            suspended_by_admin: admin_suspended,
            ..key.state.clone()
        };
        let change = if suspended {
            KeyChange::Suspended
        } else {
            KeyChange::Resumed
        };
        let extra = json!({ "by_admin": by_admin });
        let now = OffsetDateTime::now_utc();
        record(&mut tx, &key.event(ctx, change, Some(&before), extra, now)).await?;
        notify(&mut tx, ChangeKind::Keys).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Revokes a key for good. Revoking again changes nothing.
    pub async fn revoke_key(&self, id: &EnvKeyId, ctx: &AuditContext) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let revoked_at: Option<OffsetDateTime> =
            sqlx::query_scalar("select revoked_at from env_keys where id = $1 for update")
                .bind(id.as_str())
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(StoreError::NotFound)?;
        if revoked_at.is_some() {
            return Ok(());
        }
        sqlx::query("update env_keys set revoked_at = now() where id = $1")
            .bind(id.as_str())
            .execute(&mut *tx)
            .await?;
        let key = about_key(&mut tx, id).await?;
        let now = OffsetDateTime::now_utc();
        record(&mut tx, &key.revoked(ctx, "revoked", now)).await?;
        notify(&mut tx, ChangeKind::Keys).await?;
        tx.commit().await?;
        Ok(())
    }
}
