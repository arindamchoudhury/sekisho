//! Each user's one Dex refresh token, sealed, and the daily check that
//! replays it for people with active environment keys: their own, or an agent's
//! that they made.
//!
//! Lock order everywhere: a session row before the user's Dex token row.

use std::fmt;
use std::time::Duration as StdDuration;

use sekisho_core::audit::{AuditContext, Outcome, URL_MAX, cut};
use sekisho_core::secret_box::SecretBox;
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::error::bad_column;
use crate::notify::{ChangeKind, notify};
use crate::sessions::end_user_sessions;
use crate::{Result, Store, StoreError, audit};

/// How long a sign-in waiting for Dex counts as pending: Dex's 10 seconds to
/// answer, and 5 to store what it said. Past it, the replica has most likely
/// stopped.
pub const DEX_EXCHANGE_LIMIT: StdDuration = StdDuration::from_secs(15);

/// How often each person with an active environment key, their own or an
/// agent's they made, is checked at Dex.
pub const IDP_CHECK_EVERY: Duration = Duration::hours(24);

fn open(secret_box: &SecretBox, sealed: &[u8]) -> Result<String> {
    let plain = secret_box.open(sealed)?;
    String::from_utf8(plain).map_err(|_| bad_column("Dex refresh token", "not UTF-8"))
}

async fn put(
    conn: &mut PgConnection,
    secret_box: &SecretBox,
    user: &Uuid,
    token: &str,
) -> Result<()> {
    sqlx::query(
        "insert into dex_tokens (user_id, refresh_ciphertext) values ($1, $2) \
         on conflict (user_id) do update \
         set refresh_ciphertext = excluded.refresh_ciphertext, updated_at = now()",
    )
    .bind(user)
    .bind(secret_box.seal(token.as_bytes()))
    .execute(conn)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(d) if d.is_foreign_key_violation() => StoreError::NotFound,
        e => e.into(),
    })?;
    Ok(())
}

pub(crate) async fn delete_in(conn: &mut PgConnection, user: &Uuid) -> Result<()> {
    sqlx::query("delete from dex_tokens where user_id = $1")
        .bind(user)
        .execute(conn)
        .await?;
    Ok(())
}

/// How a person signed in, for the record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignedInVia<'a> {
    /// `code`, `device` or `connect`.
    pub flow: &'static str,
    pub client_id: &'a str,
}

/// Records that `user` signed in, in the transaction of the sign-in's last
/// write. `ctx` names them. NotFound for a user who isn't there.
pub(crate) async fn signed_in(
    conn: &mut PgConnection,
    user: &Uuid,
    via: SignedInVia<'_>,
    now: OffsetDateTime,
    ctx: &AuditContext,
) -> Result<()> {
    let (connector,): (Option<String>,) =
        sqlx::query_as("select dex_connector from users where id = $1")
            .bind(user)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or(StoreError::NotFound)?;
    let event = ctx
        .event("auth.succeeded", Outcome::Success, now)
        .with_details(json!({
            "connector": connector,
            "flow": via.flow,
            "client_id": cut(via.client_id, URL_MAX),
        }));
    audit::record(conn, &event).await?;
    Ok(())
}

/// What Sekisho held about a person when it showed Dex their token. A refusal
/// of that token counts only while this still holds, or the token is gone.
#[derive(Clone, PartialEq, Eq)]
pub struct DexTokenSeen {
    /// Sealed, which differs each time a token is stored.
    sealed: Option<Vec<u8>>,
    last_sign_in_at: Option<OffsetDateTime>,
}

impl DexTokenSeen {
    /// Whether both saw the token stored at the same time, or none.
    pub fn same_token(&self, other: &Self) -> bool {
        self.sealed == other.sealed
    }
}

/// Shows whether there is a token, not the token.
impl fmt::Debug for DexTokenSeen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DexTokenSeen")
            .field("has_token", &self.sealed.is_some())
            .field("last_sign_in_at", &self.last_sign_in_at)
            .finish()
    }
}

/// A user's Dex token row, locked (`FOR UPDATE`) in a transaction of its
/// own, so only one refresh replays it at a time. Dropping it without
/// [`DexTokenLock::commit`] changes nothing.
pub struct DexTokenLock {
    tx: Transaction<'static, Postgres>,
    secret_box: SecretBox,
    user: Uuid,
    token: Option<String>,
    seen: DexTokenSeen,
}

/// Shows whether there is a token, not the token.
impl fmt::Debug for DexTokenLock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DexTokenLock")
            .field("user", &self.user)
            .field("has_token", &self.token.is_some())
            .finish_non_exhaustive()
    }
}

impl DexTokenLock {
    /// The stored token, or `None` when the user has none.
    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    /// What was stored when the lock was taken.
    pub fn seen(&self) -> &DexTokenSeen {
        &self.seen
    }

    /// Stores the token Dex rotated to.
    pub async fn replace(&mut self, token: &str) -> Result<()> {
        put(&mut self.tx, &self.secret_box, &self.user, token).await?;
        self.token = Some(token.to_owned());
        Ok(())
    }

    pub async fn delete(&mut self) -> Result<()> {
        delete_in(&mut self.tx, &self.user).await?;
        self.token = None;
        Ok(())
    }

    pub async fn commit(self) -> Result<()> {
        self.tx.commit().await?;
        Ok(())
    }
}

impl Store {
    /// Stores the user's Dex refresh token, replacing any earlier one. With
    /// `via` this is the sign-in's last write, and `auth.succeeded` is recorded
    /// with it; a device's sign-in passes none, since it succeeds only when the
    /// device is approved ([`Store::approve_device`]).
    pub async fn save_dex_token(
        &self,
        secret_box: &SecretBox,
        user: Uuid,
        token: &str,
        via: Option<SignedInVia<'_>>,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        put(&mut tx, secret_box, &user, token).await?;
        if let Some(via) = via {
            signed_in(&mut tx, &user, via, now, ctx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn delete_dex_token(&self, user: &Uuid) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        delete_in(&mut conn, user).await
    }

    /// Locks the user's Dex token for a refresh. A second lock waits until
    /// the first is committed or dropped, then sees what it left.
    pub async fn lock_dex_token(&self, secret_box: &SecretBox, user: Uuid) -> Result<DexTokenLock> {
        let mut tx = self.pool.begin().await?;
        let sealed: Option<Vec<u8>> = sqlx::query_scalar(
            "select refresh_ciphertext from dex_tokens where user_id = $1 for update",
        )
        .bind(user)
        .fetch_optional(&mut *tx)
        .await?;
        let token = sealed.as_deref().map(|s| open(secret_box, s)).transpose()?;
        let last_sign_in_at: Option<OffsetDateTime> =
            sqlx::query_scalar("select last_sign_in_at from users where id = $1")
                .bind(user)
                .fetch_optional(&mut *tx)
                .await?
                .flatten();
        Ok(DexTokenLock {
            tx,
            secret_box: secret_box.clone(),
            user,
            token,
            seen: DexTokenSeen {
                sealed,
                last_sign_in_at,
            },
        })
    }

    /// Notes that a sign-in is about to be exchanged at Dex, which may replace
    /// a person's refresh token before it answers. Call
    /// [`Store::end_dex_exchange`] once the new token is stored, or there is
    /// none to store.
    pub async fn begin_dex_exchange(&self) -> Result<Uuid> {
        Ok(
            sqlx::query_scalar("insert into dex_exchanges default values returning id")
                .fetch_one(&self.pool)
                .await?,
        )
    }

    pub async fn end_dex_exchange(&self, id: &Uuid) -> Result<()> {
        sqlx::query("delete from dex_exchanges where id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The sign-ins waiting for Dex now, on any replica.
    pub async fn pending_dex_exchanges(&self) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(
            "select id from dex_exchanges \
             where started_at > now() - make_interval(secs => $1)",
        )
        .bind(DEX_EXCHANGE_LIMIT.as_secs_f64())
        .fetch_all(&self.pool)
        .await?)
    }

    /// Whether any of these sign-ins is still waiting for Dex.
    pub async fn any_dex_exchange_pending(&self, ids: &[Uuid]) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "select exists (select 1 from dex_exchanges \
             where id = any($1) and started_at > now() - make_interval(secs => $2))",
        )
        .bind(ids)
        .bind(DEX_EXCHANGE_LIMIT.as_secs_f64())
        .fetch_one(&self.pool)
        .await?)
    }

    /// Claims up to `limit` users due for the daily check at Dex: enabled,
    /// with a Dex token and an active, unexpired environment key that they own
    /// or made for an agent (it stops when its maker loses access), and not
    /// checked within [`IDP_CHECK_EVERY`]. Claimed users are marked checked
    /// at `now`; concurrent sweeps claim different users.
    pub async fn claim_idp_checks(&self, now: OffsetDateTime, limit: i64) -> Result<Vec<Uuid>> {
        let mut claimed: Vec<Uuid> = sqlx::query_scalar(
            "update users set idp_checked_at = $1 where id in ( \
               select u.id from users u \
               where u.disabled_at is null \
                 and (u.idp_checked_at is null or u.idp_checked_at <= $2) \
                 and exists (select 1 from dex_tokens t where t.user_id = u.id) \
                 and exists (select 1 from env_keys k \
                             where (k.owner_id = u.id or k.created_by = u.id) \
                             and k.revoked_at is null and not k.suspended \
                             and (k.expires_at is null or k.expires_at > $1)) \
               order by u.idp_checked_at nulls first, u.id \
               limit $3 \
               for update of u skip locked) \
             returning id",
        )
        .bind(now)
        .bind(now - IDP_CHECK_EVERY)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        claimed.sort();
        Ok(claimed)
    }

    /// Gives a claim back, so the next sweep checks the user again.
    pub async fn release_idp_check(&self, user: &Uuid) -> Result<()> {
        sqlx::query("update users set idp_checked_at = null where id = $1")
            .bind(user)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The identity provider refused the user: ends their sessions
    /// (`idp_refused`), deletes their Dex token, and makes their keys invalid
    /// until they sign in again.
    ///
    /// `seen` is what was stored when the refused token was shown to Dex. If
    /// the token was replaced, or the person signed in or was confirmed since,
    /// the refusal is out of date: nothing changes and the answer is false. A
    /// token that is gone was refused or withdrawn already, so that one stands.
    pub async fn mark_idp_refused(
        &self,
        user: Uuid,
        seen: &DexTokenSeen,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let (last_sign_in_at,): (Option<OffsetDateTime>,) = sqlx::query_as(
            "update users set idp_refused_at = coalesce(idp_refused_at, $2) where id = $1 \
             returning last_sign_in_at",
        )
        .bind(user)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;
        if last_sign_in_at != seen.last_sign_in_at {
            return Ok(false);
        }
        // Sessions before the Dex token, as everywhere.
        end_user_sessions(&mut tx, &user, "idp_refused", now, ctx).await?;
        let sealed: Option<Vec<u8>> = sqlx::query_scalar(
            "delete from dex_tokens where user_id = $1 returning refresh_ciphertext",
        )
        .bind(user)
        .fetch_optional(&mut *tx)
        .await?;
        if sealed.is_some() && sealed != seen.sealed {
            return Ok(false);
        }
        crate::mcp::forget_users(&mut tx, &[user], "idp_refused", ctx, now).await?;
        notify(&mut tx, ChangeKind::Users).await?;
        tx.commit().await?;
        Ok(true)
    }
}
