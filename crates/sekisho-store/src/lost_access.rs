//! A key that has been without access for a week is revoked for good (D408,
//! D409), so that it doesn't work again when its maker or owner gets access
//! back much later.

use std::collections::HashMap;

use sekisho_core::access::can_use;
use sekisho_core::agents::{AccessGrant, creator_keeps_key};
use sekisho_core::audit::AuditContext;
use sqlx::{PgConnection, Row};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::agents::grants_by_agent;
use crate::audit::record_many;
use crate::keys::about_keys;
use crate::notify::{ChangeKind, notify};
use crate::users::{UserAccess, user_accesses};
use crate::{Result, Store};

/// How long a key may be without access before it is revoked.
const WITHOUT_ACCESS: Duration = Duration::days(7);

/// `pg_try_advisory_xact_lock` key that one replica's check holds.
const LOST_ACCESS_LOCK: i64 = 0x5e4b_a0d4;

/// Expands to setting `$column` to `$2` in the keys `$1` that are still not
/// revoked, and returning which. A key whose row is locked is left out, so
/// this never waits for another change, nor deadlocks with one.
macro_rules! set_keys {
    ($column:literal) => {
        concat!(
            "update env_keys k set ",
            $column,
            " = $2 from (select id from env_keys where id = any($1) and revoked_at is null \
             for no key update skip locked) free where k.id = free.id returning k.id"
        )
    };
}

/// What one check did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeysWithoutAccess {
    /// Keys found without access for the first time.
    pub noted: u64,
    /// Keys revoked, having been without access for a week.
    pub revoked: u64,
}

/// A key that isn't revoked or expired, as far as the check needs it.
struct Held {
    id: String,
    owner: Uuid,
    creator: Option<Uuid>,
    access_groups: Vec<String>,
    invalid_since: Option<OffsetDateTime>,
}

impl Held {
    /// Whether the key would work, were it not suspended: the judgment the
    /// hooks make on each request (`AuthCache::key_refusal`).
    fn has_access(
        &self,
        users: &HashMap<Uuid, UserAccess>,
        grants: &HashMap<Uuid, Vec<AccessGrant>>,
        admin_groups: &[String],
    ) -> bool {
        let Some(owner) = users.get(&self.owner) else {
            return false;
        };
        if !can_use(&owner.access, &self.access_groups) {
            return false;
        }
        match (&owner.agent, self.creator) {
            (None, None) => true,
            (Some(_), Some(creator)) => users.get(&creator).is_some_and(|creator| {
                creator_keeps_key(
                    grants.get(&self.owner).map_or(&[][..], Vec::as_slice),
                    creator.id,
                    creator.agent.is_some(),
                    &creator.access,
                    creator.admin_mark,
                    admin_groups,
                    &self.access_groups,
                )
            }),
            _ => false,
        }
    }
}

async fn held_keys(conn: &mut PgConnection, now: OffsetDateTime) -> Result<Vec<Held>> {
    let rows = sqlx::query(
        "select k.id, k.owner_id, k.created_by, k.invalid_since, e.access_groups \
         from env_keys k join environments e on e.id = k.environment_id \
         where k.revoked_at is null and (k.expires_at is null or k.expires_at > $1)",
    )
    .bind(now)
    .fetch_all(conn)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(Held {
                id: row.try_get("id")?,
                owner: row.try_get("owner_id")?,
                creator: row.try_get("created_by")?,
                access_groups: row.try_get("access_groups")?,
                invalid_since: row.try_get("invalid_since")?,
            })
        })
        .collect()
}

impl Store {
    /// Notes which keys have no access at `now`, forgets it for those that
    /// have it again, and revokes those without it for 7 days. Every reason
    /// for a key being `invalid` counts, and a suspended key's days count
    /// too. `admin_groups` are the install's (`SEKISHO_ADMIN_GROUPS`): their
    /// members hold Run on every agent.
    ///
    /// Run it every hour: the days count from the first check that found the
    /// key without access, and a loss of access between two checks isn't
    /// seen. While another replica checks, this does nothing. A key someone
    /// is changing is left for the next check.
    pub async fn revoke_keys_without_access(
        &self,
        now: OffsetDateTime,
        admin_groups: &[String],
        ctx: &AuditContext,
    ) -> Result<KeysWithoutAccess> {
        let mut tx = self.pool.begin().await?;
        let alone: bool = sqlx::query_scalar("select pg_try_advisory_xact_lock($1)")
            .bind(LOST_ACCESS_LOCK)
            .fetch_one(&mut *tx)
            .await?;
        if !alone {
            return Ok(KeysWithoutAccess::default());
        }
        let keys = held_keys(&mut tx, now).await?;
        let mut people: Vec<Uuid> = keys.iter().map(|k| k.owner).collect();
        people.extend(keys.iter().filter_map(|k| k.creator));
        people.sort();
        people.dedup();
        let users: HashMap<Uuid, UserAccess> = user_accesses(&mut tx, Some(&people))
            .await?
            .into_iter()
            .map(|user| (user.id, user))
            .collect();
        let grants: HashMap<Uuid, Vec<AccessGrant>> = grants_by_agent(&mut tx)
            .await?
            .into_iter()
            .map(|(agent, _, grants)| (agent, grants))
            .collect();

        let (mut lost, mut back, mut ended) = (Vec::new(), Vec::new(), Vec::new());
        for key in keys {
            match (
                key.has_access(&users, &grants, admin_groups),
                key.invalid_since,
            ) {
                (true, None) => {}
                (true, Some(_)) => back.push(key.id),
                (false, None) => lost.push(key.id),
                (false, Some(since)) if now - since >= WITHOUT_ACCESS => ended.push(key.id),
                (false, Some(_)) => {}
            }
        }
        let noted = set(&mut tx, set_keys!("invalid_since"), &lost, Some(now)).await?;
        set(&mut tx, set_keys!("invalid_since"), &back, None).await?;
        let revoked = set(&mut tx, set_keys!("revoked_at"), &ended, Some(now)).await?;
        if !revoked.is_empty() {
            let events: Vec<_> = about_keys(&mut tx, &revoked)
                .await?
                .iter()
                .map(|key| key.revoked(ctx, "no_access", now))
                .collect();
            record_many(&mut tx, &events).await?;
            notify(&mut tx, ChangeKind::Keys).await?;
        }
        tx.commit().await?;
        Ok(KeysWithoutAccess {
            noted: noted.len() as u64,
            revoked: revoked.len() as u64,
        })
    }
}

async fn set(
    conn: &mut PgConnection,
    sql: &'static str,
    ids: &[String],
    at: Option<OffsetDateTime>,
) -> Result<Vec<String>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_scalar(sql)
        .bind(ids)
        .bind(at)
        .fetch_all(conn)
        .await?)
}
