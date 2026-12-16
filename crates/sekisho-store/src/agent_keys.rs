//! Agent keys (D336): environment keys an agent owns, each recording the
//! person who made it.
//!
//! A key is made by a person who may use its environment, for an agent that
//! may too and isn't disabled. It expires within 90 days of the day it is
//! made, never uses personal connections and is replaced by rotating:
//! another key with the same agent and environment, whose maker is whoever
//! rotated it, while the old one keeps working for at most 24 hours more.
//!
//! Whether the maker still holds Run on the agent depends on
//! `SEKISHO_ADMIN_GROUPS`, which the store doesn't know: the hooks refuse the
//! key while they don't (`AuthCache::key_refusal`), and offboarding revokes
//! the keys a person made ([`Store::offboard`]).
//!
//! Each creation, rotation and revocation is a `tracing` event of target
//! `audit` (D345), naming the agent, the key and its maker; plan 6 turns
//! them into records. They never carry a secret.

use sekisho_core::access::{Access, can_use};
use sekisho_core::agents::{AGENT_KEY_MAX_LIFE, ROTATION_OVERLAP};
use sekisho_core::keys::{EnvKeyId, generate_key};
use sekisho_core::names::{AgentName, EnvName};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::agents::lock_users;
use crate::error::{FieldError, bad_column, check, check_label, violates};
use crate::key_limits::{self, LimitsSpec};
use crate::keys::{EnvKey, read_key};
use crate::notify::{ChangeKind, notify};
use crate::users::accesses;
use crate::{Result, Store, StoreError};

/// The agent and environment a new key is for, once checked and locked.
struct Target {
    agent: Uuid,
    environment: Uuid,
}

/// Why a name and an expiry can't be a new agent key's.
fn validate(name: &str, expires_at: OffsetDateTime, now: OffsetDateTime) -> Vec<FieldError> {
    let mut errors = Vec::new();
    check_label(&mut errors, "name", name);
    if expires_at <= now {
        errors.push(FieldError::new("expires_at", "must be in the future"));
    } else if expires_at > now + AGENT_KEY_MAX_LIFE {
        errors.push(FieldError::new(
            "expires_at",
            "an agent's key lasts at most 90 days",
        ));
    }
    errors
}

fn why_cannot_use(access: &Access) -> &'static str {
    if access.disabled {
        "is disabled"
    } else if access.idp_refused {
        "was refused at their identity provider"
    } else {
        "is in none of the environment's access groups"
    }
}

/// Finds the agent and the environment, locks the agent's and the maker's
/// user rows (users first, in ID order, as everywhere) and the environment,
/// and checks what a new key needs: the maker is a person who may use the
/// environment, and the agent isn't disabled and may use it too.
async fn lock_target(
    conn: &mut PgConnection,
    agent: &AgentName,
    environment: &EnvName,
    creator: Uuid,
) -> Result<Target> {
    let agent_id: Uuid = sqlx::query_scalar("select id from agents where name = $1")
        .bind(agent.as_str())
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(StoreError::NotFound)?;
    let mut ids = vec![agent_id, creator];
    ids.sort();
    ids.dedup();
    let kinds = lock_users(conn, &ids).await?;
    let env: Option<(Uuid, Vec<String>)> =
        sqlx::query_as("select id, access_groups from environments where name = $1 for key share")
            .bind(environment.as_str())
            .fetch_optional(&mut *conn)
            .await?;
    let (environment_id, access_groups) = env.ok_or(StoreError::NotFound)?;
    let access = accesses(conn, &[agent_id, creator]).await?;
    let mut errors = Vec::new();
    match access.get(&agent_id) {
        Some(a) if !can_use(a, &access_groups) => errors.push(FieldError::new(
            "agent",
            format!("{agent} {}", why_cannot_use(a)),
        )),
        Some(_) => {}
        // Locked a moment ago, so only a missing row gets here.
        None => return Err(StoreError::NotFound),
    }
    match (kinds.get(&creator), access.get(&creator)) {
        (None, _) | (_, None) => {
            errors.push(FieldError::new("creator", format!("no user {creator}")))
        }
        (Some(true), _) => errors.push(FieldError::new(
            "creator",
            "an agent can't make an agent's keys; a person does",
        )),
        (Some(false), Some(a)) if !can_use(a, &access_groups) => errors.push(FieldError::new(
            "creator",
            format!("the person {}", why_cannot_use(a)),
        )),
        (Some(false), Some(_)) => {}
    }
    check(errors)?;
    Ok(Target {
        agent: agent_id,
        environment: environment_id,
    })
}

/// Inserts the key: `created_at` is `now`, the day its 90 days run from.
async fn insert(
    conn: &mut PgConnection,
    target: &Target,
    creator: Uuid,
    name: &str,
    expires_at: OffsetDateTime,
    now: OffsetDateTime,
    environment: &EnvName,
) -> Result<(EnvKey, String)> {
    let generated = generate_key();
    sqlx::query(
        "insert into env_keys (id, environment_id, owner_id, name, secret_sha256, expires_at, \
         personal_connections, created_by, created_at) values ($1, $2, $3, $4, $5, $6, false, \
         $7, $8)",
    )
    .bind(generated.id.as_str())
    .bind(target.environment)
    .bind(target.agent)
    .bind(name)
    .bind(&generated.secret_sha256[..])
    .bind(expires_at)
    .bind(creator)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(|e| {
        if violates(&e, "env_keys_environment_id_name_key") {
            StoreError::Conflict(format!("{environment} already has a key named {name}"))
        } else {
            e.into()
        }
    })?;
    notify(&mut *conn, ChangeKind::Keys).await?;
    // Read back so timestamps carry the database's precision.
    let key = read_key(conn, &generated.id).await?;
    Ok((key, generated.token))
}

impl Store {
    /// Makes a key for `agent` in `environment`, which `creator` made and
    /// answers for. The token is returned once, here.
    ///
    /// Validation on `agent` when it is disabled or can't use the
    /// environment, on `creator` when they don't exist, are an agent or can't
    /// use the environment, and on `expires_at` when it isn't in the future
    /// or is past 90 days from now. NotFound for an agent or an environment
    /// that isn't there; Conflict when the environment has a key of that name.
    ///
    /// That the creator holds Run on the agent is the caller's to check
    /// (admin groups aren't the store's); the hooks check it on every use.
    pub async fn create_agent_key(
        &self,
        agent: &AgentName,
        environment: &EnvName,
        creator: Uuid,
        name: &str,
        expires_at: OffsetDateTime,
    ) -> Result<(EnvKey, String)> {
        self.create_agent_key_inner(
            agent,
            environment,
            creator,
            name,
            expires_at,
            &LimitsSpec::default(),
        )
        .await
    }

    pub(crate) async fn create_agent_key_inner(
        &self,
        agent: &AgentName,
        environment: &EnvName,
        creator: Uuid,
        name: &str,
        expires_at: OffsetDateTime,
        limits: &LimitsSpec,
    ) -> Result<(EnvKey, String)> {
        let now = OffsetDateTime::now_utc();
        check(validate(name, expires_at, now))?;
        let mut tx = self.pool.begin().await?;
        let target = lock_target(&mut tx, agent, environment, creator).await?;
        let resolved =
            key_limits::resolve(&mut tx, target.environment, environment, limits).await?;
        let (key, token) = insert(
            &mut tx,
            &target,
            creator,
            name,
            expires_at,
            now,
            environment,
        )
        .await?;
        let key = if resolved.is_unlimited() {
            key
        } else {
            key_limits::write(&mut tx, &key.id, &resolved).await?;
            read_key(&mut tx, &key.id).await?
        };
        tx.commit().await?;
        tracing::info!(
            target: "audit",
            action = "agent_key.created",
            agent = %agent,
            key = %key.id,
            creator = %creator,
            environment = %environment,
            "an agent key was made"
        );
        Ok((key, token))
    }

    /// Replaces the agent key `id` with a new one for the same agent and
    /// environment, which `creator` made, and ends the old one within 24
    /// hours: its expiry becomes the earlier of its own and now plus 24
    /// hours. A rotation can't give the new key more than 90 days from now.
    /// "Now" is the store's own clock, as in [`Store::create_agent_key`]: the
    /// 90-day limit and the overlap must not move with a caller's clock, so
    /// the `now` parameter (kept so callers needn't change) is ignored.
    /// The new key will copy the old one's limits (D337, plan 5b task 7).
    ///
    /// Validation as for [`Store::create_agent_key`], and on `id` when the
    /// key is not an agent's; NotFound for a key that isn't there; Conflict
    /// when it was revoked (a revoked key stays so) or the name is taken.
    pub async fn rotate_agent_key(
        &self,
        id: &EnvKeyId,
        creator: Uuid,
        name: &str,
        expires_at: OffsetDateTime,
        _now: OffsetDateTime,
    ) -> Result<(EnvKey, String)> {
        let now = OffsetDateTime::now_utc();
        check(validate(name, expires_at, now))?;
        let mut tx = self.pool.begin().await?;
        // Who and where, read before anything is locked: users come first.
        let found: Option<(Option<Uuid>, Option<String>, String)> = sqlx::query_as(
            "select k.created_by, a.name, e.name from env_keys k \
             join environments e on e.id = k.environment_id \
             left join agents a on a.id = k.owner_id where k.id = $1",
        )
        .bind(id.as_str())
        .fetch_optional(&mut *tx)
        .await?;
        let (made_by, agent, environment) = found.ok_or(StoreError::NotFound)?;
        let (Some(old_creator), Some(agent)) = (made_by, agent) else {
            return Err(StoreError::Validation(vec![FieldError::new(
                "id",
                "that is not an agent's key",
            )]));
        };
        let agent = AgentName::parse(&agent).map_err(|_| bad_column("agent name", &agent))?;
        let environment = EnvName::parse(&environment)
            .map_err(|_| bad_column("environment name", &environment))?;
        let target = lock_target(&mut tx, &agent, &environment, creator).await?;
        // The key can have gone since it was read (its environment deleted).
        let revoked: Option<Option<OffsetDateTime>> =
            sqlx::query_scalar("select revoked_at from env_keys where id = $1 for update")
                .bind(id.as_str())
                .fetch_optional(&mut *tx)
                .await?;
        if revoked.ok_or(StoreError::NotFound)?.is_some() {
            return Err(StoreError::Conflict("revoked".into()));
        }
        let (key, token) = insert(
            &mut tx,
            &target,
            creator,
            name,
            expires_at,
            now,
            &environment,
        )
        .await?;
        key_limits::copy(&mut tx, id, &key.id).await?;
        let key = read_key(&mut tx, &key.id).await?;
        sqlx::query(
            "update env_keys set expires_at = least(coalesce(expires_at, $2), $2) where id = $1",
        )
        .bind(id.as_str())
        .bind(now + ROTATION_OVERLAP)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        tracing::info!(
            target: "audit",
            action = "agent_key.created",
            agent = %agent,
            key = %key.id,
            creator = %creator,
            environment = %environment,
            "an agent key was made"
        );
        tracing::info!(
            target: "audit",
            action = "agent_key.rotated",
            agent = %agent,
            key = %key.id,
            replaces = %id,
            creator = %creator,
            previous_creator = %old_creator,
            environment = %environment,
            "an agent key was rotated"
        );
        Ok((key, token))
    }
}

/// The audit event of an agent key's revocation.
pub(crate) fn audit_revoked(
    agent: &str,
    key: &EnvKeyId,
    creator: Uuid,
    environment: &str,
    reason: &str,
) {
    tracing::info!(
        target: "audit",
        action = "agent_key.revoked",
        agent = %agent,
        key = %key,
        creator = %creator,
        environment = %environment,
        reason = %reason,
        "an agent key was revoked"
    );
}
