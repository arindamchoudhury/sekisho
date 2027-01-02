//! One-time links for setting a local account's password. Only the SHA-256
//! of a link's token is stored.

use std::fmt;

use sekisho_core::audit::{AuditContext, AuditEvent, Outcome};
use sekisho_core::keys::{hash_secret, random_secret};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::audit::change::{Who, at};
use crate::audit::{record, record_with_id};
use crate::users::{User, read_user};
use crate::{Result, Store, StoreError};

/// A setup link held for its use: another claim of the same link waits
/// until this one is used up, then finds it used, or until this one is
/// dropped, which leaves the link as it was.
pub struct SetupClaim {
    tx: Transaction<'static, Postgres>,
    token_sha256: [u8; 32],
    pub user: User,
    pub make_admin: bool,
}

/// Shows the user and the admin mark only.
impl fmt::Debug for SetupClaim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetupClaim")
            .field("user", &self.user.id)
            .field("make_admin", &self.make_admin)
            .finish_non_exhaustive()
    }
}

impl SetupClaim {
    /// The record of the person's password being set: by whoever held the
    /// link, which names nobody.
    pub fn password_set(
        &self,
        outcome: Outcome,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> AuditEvent {
        ctx.event("local_account.password_set", outcome, now)
            .with_target(Who::from(&self.user).target())
    }

    /// Saves `event` before the password goes to Dex, so that a database that
    /// fails afterwards has it already. This lets go of the link: claim it
    /// again before asking Dex. Keeping it and saving on a second connection
    /// could leave every claim waiting for one.
    pub async fn announce(mut self, event: &AuditEvent) -> Result<()> {
        record(&mut self.tx, event).await?;
        self.tx.commit().await?;
        Ok(())
    }

    /// Uses the link up, and saves `event` under `id` with that. After an
    /// error it isn't known to be saved: the caller has both, to try again.
    pub async fn use_up(mut self, id: Uuid, event: &AuditEvent) -> Result<()> {
        sqlx::query("update setup_links set used_at = $2 where token_sha256 = $1")
            .bind(&self.token_sha256[..])
            .bind(event.occurred_at)
            .execute(&mut *self.tx)
            .await?;
        record_with_id(&mut self.tx, id, event).await?;
        self.tx.commit().await?;
        Ok(())
    }
}

/// Deletes the user's unused links, inside the caller's transaction: when
/// they are disabled, after their sessions, or get a new one.
pub(crate) async fn delete_unused_in(conn: &mut PgConnection, user: &Uuid) -> Result<()> {
    sqlx::query("delete from setup_links where user_id = $1 and used_at is null")
        .bind(user)
        .execute(conn)
        .await?;
    Ok(())
}

/// Makes a setup link on `conn`: see [`Store::create_setup_link`].
pub(crate) async fn make(
    conn: &mut PgConnection,
    user: Uuid,
    make_admin: bool,
    now: OffsetDateTime,
) -> Result<(String, OffsetDateTime)> {
    let token = random_secret();
    let expires_at = now + SETUP_LINK_LIFETIME;
    let kind: Option<String> = sqlx::query_scalar("select kind from users where id = $1 for share")
        .bind(user)
        .fetch_optional(&mut *conn)
        .await?;
    match kind.as_deref() {
        None => return Err(StoreError::NotFound),
        // A link makes a local account, and an agent has no sign-in.
        Some("agent") => {
            return Err(StoreError::Validation(vec![crate::users::agent_cannot(
                "user", "sign in",
            )]));
        }
        Some(_) => {}
    }
    delete_unused_in(conn, &user).await?;
    sqlx::query(
        "insert into setup_links (token_sha256, user_id, make_admin, expires_at, created_at) \
         values ($1, $2, $3, $4, $5)",
    )
    .bind(&hash_secret(&token)[..])
    .bind(user)
    .bind(make_admin)
    .bind(expires_at)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok((token, expires_at))
}

/// How long a setup link works, once.
pub const SETUP_LINK_LIFETIME: Duration = Duration::days(7);

impl Store {
    /// Makes a setup link for `user`, replacing their unused ones. Returns the
    /// token, shown once, and when the link expires. One that makes its user
    /// an admin is recorded; an invitation's or a reset's is part of that
    /// change's record.
    pub async fn create_setup_link(
        &self,
        user: Uuid,
        make_admin: bool,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<(String, OffsetDateTime)> {
        let mut tx = self.pool.begin().await?;
        let (token, expires_at) = make(&mut tx, user, make_admin, now).await?;
        if make_admin {
            let who = Who::from(&read_user(&mut tx, &user).await?);
            let event = ctx
                .event("local_account.admin_link_created", Outcome::Success, now)
                .with_target(who.target())
                .with_details(json!({ "link_expires_at": at(expires_at) }));
            record(&mut tx, &event).await?;
        }
        tx.commit().await?;
        Ok((token, expires_at))
    }

    /// The enabled user an unused, unexpired link is for, and whether it
    /// makes them an admin.
    pub async fn setup_link(
        &self,
        token: &str,
        now: OffsetDateTime,
    ) -> Result<Option<(User, bool)>> {
        let mut conn = self.pool.acquire().await?;
        let link: Option<(Uuid, bool)> = sqlx::query_as(
            "select l.user_id, l.make_admin from setup_links l join users u on u.id = l.user_id \
             where l.token_sha256 = $1 and l.used_at is null and l.expires_at > $2 \
             and u.disabled_at is null",
        )
        .bind(&hash_secret(token)[..])
        .bind(now)
        .fetch_optional(&mut *conn)
        .await?;
        match link {
            Some((user, make_admin)) => Ok(Some((read_user(&mut conn, &user).await?, make_admin))),
            None => Ok(None),
        }
    }

    /// Holds an unused, unexpired link of an enabled user for its use
    /// ([`SetupClaim`]); `None` if there is none.
    pub async fn claim_setup_link(
        &self,
        token: &str,
        now: OffsetDateTime,
    ) -> Result<Option<SetupClaim>> {
        let token_sha256 = hash_secret(token);
        let mut tx = self.pool.begin().await?;
        let link: Option<(Uuid, bool)> = sqlx::query_as(
            "select l.user_id, l.make_admin from setup_links l join users u on u.id = l.user_id \
             where l.token_sha256 = $1 and l.used_at is null and l.expires_at > $2 \
             and u.disabled_at is null for update of l",
        )
        .bind(&token_sha256[..])
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((user, make_admin)) = link else {
            return Ok(None);
        };
        let user = read_user(&mut tx, &user).await?;
        Ok(Some(SetupClaim {
            tx,
            token_sha256,
            user,
            make_admin,
        }))
    }
}
