//! Sessions: made at sign-in, kept alive by rotating refresh tokens, ended
//! by revocation, disabling, offboarding, reuse, a refusal at the identity
//! provider or their absolute limit.
//!
//! A session has one end, set at sign-in and never moved, however much it is
//! used (D353, D366). It is in whole seconds, so that an access token's `exp`
//! can be exactly it.
//!
//! A session's opening and its end are each recorded in the same transaction
//! (D358, D376): one `session.ended` beside every write of `end_reason`.
//!
//! Refresh tokens are 32 random bytes, stored only as SHA-256. Each refresh
//! rotates the token and keeps the previous hash, so a token presented again
//! is recognised: within [`REUSE_GRACE`] (two processes refreshing at once)
//! it is only refused; later it ends the session.

use std::fmt;

use sekisho_core::audit::{
    Actor, AuditContext, Credential, CredentialKind, Outcome, Target, URL_MAX, cut,
};
use sekisho_core::keys::{hash_secret, random_secret};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Postgres, Row, Transaction};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::install::session_lifetime_hours_in;
use crate::notify::{ChangeKind, notify};
use crate::oauth_state::EXPIRED_DEVICES_KEPT;
use crate::{Result, Store, audit};

/// How long the note of a sign-in waiting for Dex stays when its replica
/// stopped. It is ignored long before
/// ([`DEX_EXCHANGE_LIMIT`](crate::DEX_EXCHANGE_LIMIT)).
const LEFT_EXCHANGES_KEPT: Duration = Duration::hours(1);

/// How long an ended session stays in the auth cache: the 1-hour access
/// token's life plus a margin, so a token of an ended session is refused
/// until it expires anyway.
pub const ENDED_SESSIONS_KEPT: Duration = Duration::minutes(65);
/// How long sessions that ended, and setup links used or expired, are kept
/// before [`Store::purge_sign_in_records`] removes them.
pub const SIGN_IN_RECORDS_KEPT: Duration = Duration::days(7);
/// A rotated-away refresh token presented within this is refused, not
/// treated as theft.
pub const REUSE_GRACE: Duration = Duration::seconds(10);
/// How long a client that registered itself is kept without a session. One
/// that had one goes [`CLIENTS_KEPT`] after its last use.
const UNUSED_CLIENTS_KEPT: Duration = Duration::hours(24);
const CLIENTS_KEPT: Duration = Duration::days(30);
/// How many sessions past their end one transaction ends.
const EXPIRED_BATCH: i64 = 500;

/// An open or ended session, without its refresh token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub id: Uuid,
    pub user_id: Uuid,
    pub client_id: String,
    /// The MCP endpoint its tokens are bound to; `None` for the CLI.
    pub resource: Option<String>,
    pub created_at: OffsetDateTime,
    /// When it ends, in whole seconds. Never moved.
    pub absolute_expires_at: OffsetDateTime,
    pub last_refreshed_at: Option<OffsetDateTime>,
}

/// The columns [`from_row`] reads, with `ended_at` and `rotated_at`.
macro_rules! session_columns {
    () => {
        "id, user_id, client_id, resource, created_at, absolute_expires_at, last_refreshed_at, \
         ended_at, rotated_at"
    };
}

fn from_row(row: &PgRow) -> Result<Session> {
    Ok(Session {
        id: row.try_get("id")?,
        user_id: row.try_get("user_id")?,
        client_id: row.try_get("client_id")?,
        resource: row.try_get("resource")?,
        created_at: row.try_get("created_at")?,
        absolute_expires_at: row.try_get("absolute_expires_at")?,
        last_refreshed_at: row.try_get("last_refreshed_at")?,
    })
}

/// What a presented refresh token is.
#[derive(Debug)]
pub enum RefreshCheck {
    /// The session's current token: its row is locked until the lock is
    /// committed or dropped.
    Live(RefreshLock),
    Unknown,
    /// Issued to another client.
    OtherClient,
    /// Its session has ended.
    Ended,
    /// Its session's time was up, and it has now ended.
    Expired,
    /// The previous token, presented again within the grace: refused.
    ReusedInGrace,
    /// The previous token, presented again after the grace: the session has
    /// ended.
    Reused,
}

/// A live session's row, locked (`FOR UPDATE`) in a transaction of its own.
/// Dropping it without [`RefreshLock::commit`] changes nothing.
pub struct RefreshLock {
    tx: Transaction<'static, Postgres>,
    session: Session,
}

/// Shows the session only.
impl fmt::Debug for RefreshLock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshLock")
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

impl RefreshLock {
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Gives the session a new refresh token, keeping the old one's hash as
    /// the previous. The session's end stays.
    pub async fn rotate(&mut self, now: OffsetDateTime) -> Result<String> {
        let token = random_secret();
        sqlx::query(
            "update sessions set previous_refresh_sha256 = refresh_sha256, \
             refresh_sha256 = $2, rotated_at = $3, last_refreshed_at = $3 where id = $1",
        )
        .bind(self.session.id)
        .bind(&hash_secret(&token)[..])
        .bind(now)
        .execute(&mut *self.tx)
        .await?;
        client_used(&mut self.tx, &self.session.client_id, now).await?;
        self.session.last_refreshed_at = Some(now);
        Ok(token)
    }

    /// Ends the session.
    pub async fn end(
        &mut self,
        reason: &'static str,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<()> {
        end_session_in(&mut self.tx, &self.session.id, reason, now, ctx).await?;
        Ok(())
    }

    pub async fn commit(self) -> Result<()> {
        self.tx.commit().await?;
        Ok(())
    }
}

/// Keeps a registered client from being purged; other clients have no row.
async fn client_used(conn: &mut PgConnection, client_id: &str, now: OffsetDateTime) -> Result<()> {
    sqlx::query("update oauth_clients set last_used_at = $2 where id = $1")
        .bind(client_id)
        .bind(now)
        .execute(conn)
        .await?;
    Ok(())
}

/// Why a session whose time was up ended.
const ABSOLUTE_LIMIT: &str = "absolute_limit";

/// Ends the open sessions `$which` picks (by `$3`), and answers what their
/// records need.
macro_rules! end_sessions {
    ($which:literal) => {
        concat!(
            "with ended as (update sessions set ended_at = $1, end_reason = $2 where ",
            $which,
            " and ended_at is null returning id, user_id, client_id, absolute_expires_at) \
             select e.id, e.user_id, e.client_id, e.absolute_expires_at, u.email \
             from ended e join users u on u.id = e.user_id order by e.user_id, e.id"
        )
    };
}

fn session_credential(id: Uuid) -> Credential {
    Credential {
        kind: CredentialKind::Session,
        id: id.to_string(),
    }
}

/// A record's target: whose session or account it is about.
pub(crate) fn person(id: Uuid, email: String) -> Target {
    Target {
        kind: "person",
        id: Some(id.to_string()),
        name: Some(email),
    }
}

/// Records the sessions an [`end_sessions`] just ended, one row each, and
/// announces `Sessions` if there are any. Returns how many ended.
async fn ended(
    conn: &mut PgConnection,
    rows: &[PgRow],
    reason: &'static str,
    now: OffsetDateTime,
    ctx: &AuditContext,
) -> Result<u64> {
    if rows.is_empty() {
        return Ok(0);
    }
    let mut events = Vec::with_capacity(rows.len());
    for row in rows {
        let mut details = json!({
            "session": row.try_get::<Uuid, _>("id")?,
            "client_id": cut(row.try_get("client_id")?, URL_MAX),
        });
        if reason == ABSOLUTE_LIMIT {
            let end: OffsetDateTime = row.try_get("absolute_expires_at")?;
            details["expired_at"] = end.format(&Rfc3339).expect("times format").into();
        }
        events.push(
            ctx.event("session.ended", Outcome::Success, now)
                .with_reason(reason)
                .with_target(person(row.try_get("user_id")?, row.try_get("email")?))
                .with_details(details),
        );
    }
    audit::record_many(conn, &events).await?;
    notify(conn, ChangeKind::Sessions).await?;
    Ok(rows.len() as u64)
}

pub(crate) async fn end_session_in(
    conn: &mut PgConnection,
    session: &Uuid,
    reason: &'static str,
    now: OffsetDateTime,
    ctx: &AuditContext,
) -> Result<bool> {
    let rows = sqlx::query(end_sessions!("id = $3"))
        .bind(now)
        .bind(reason)
        .bind(session)
        .fetch_all(&mut *conn)
        .await?;
    Ok(ended(conn, &rows, reason, now, ctx).await? > 0)
}

/// Ends every open session of these people, whose rows the caller has
/// locked, inside its transaction.
async fn end_sessions_of(
    conn: &mut PgConnection,
    users: &[Uuid],
    reason: &'static str,
    now: OffsetDateTime,
    ctx: &AuditContext,
) -> Result<u64> {
    let rows = sqlx::query(end_sessions!("user_id = any($3)"))
        .bind(now)
        .bind(reason)
        .bind(users)
        .fetch_all(&mut *conn)
        .await?;
    ended(conn, &rows, reason, now, ctx).await
}

/// Ends every open session of the user, inside the caller's transaction.
/// Announces `Sessions` if any ended.
pub(crate) async fn end_user_sessions(
    conn: &mut PgConnection,
    user: &Uuid,
    reason: &'static str,
    now: OffsetDateTime,
    ctx: &AuditContext,
) -> Result<u64> {
    end_sessions_of(conn, &[*user], reason, now, ctx).await
}

impl Store {
    /// Deletes what signing in no longer needs: sessions that ended more than
    /// [`SIGN_IN_RECORDS_KEPT`] ago; setup links used or expired as long ago;
    /// expired authorisation requests and codes and consents; device codes an
    /// hour past expiry; registered clients no one uses; sign-ins a stopped
    /// replica left waiting for Dex. Returns how many rows went.
    pub async fn purge_sign_in_records(&self, now: OffsetDateTime) -> Result<u64> {
        let kept_since = now - SIGN_IN_RECORDS_KEPT;
        let mut purged = 0;
        for (statement, before) in [
            ("delete from sessions where ended_at < $1", kept_since),
            (
                "delete from setup_links where used_at < $1 or expires_at < $1",
                kept_since,
            ),
            ("delete from auth_requests where expires_at <= $1", now),
            ("delete from auth_codes where expires_at <= $1", now),
            ("delete from consents where expires_at <= $1", now),
            (
                "delete from oauth_clients where last_used_at is null and created_at <= $1",
                now - UNUSED_CLIENTS_KEPT,
            ),
            (
                "delete from oauth_clients where last_used_at <= $1",
                now - CLIENTS_KEPT,
            ),
            (
                "delete from device_codes where expires_at <= $1",
                now - EXPIRED_DEVICES_KEPT,
            ),
            (
                "delete from dex_exchanges where started_at <= $1",
                now - LEFT_EXCHANGES_KEPT,
            ),
        ] {
            purged += sqlx::query(statement)
                .bind(before)
                .execute(&self.pool)
                .await?
                .rows_affected();
        }
        Ok(purged)
    }

    /// Ends every open session whose time is up (`absolute_limit`),
    /// [`EXPIRED_BATCH`] at a time, and returns how many ended. One that
    /// another replica or a refresh holds is left to it.
    pub async fn end_expired_sessions(
        &self,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<u64> {
        let mut all = 0;
        loop {
            let mut tx = self.pool.begin().await?;
            let rows = sqlx::query(end_sessions!(
                "id in (select id from sessions \
                 where ended_at is null and absolute_expires_at <= $1 \
                 order by absolute_expires_at, id limit $3 for update skip locked)"
            ))
            .bind(now)
            .bind(ABSOLUTE_LIMIT)
            .bind(EXPIRED_BATCH)
            .fetch_all(&mut *tx)
            .await?;
            let some = ended(&mut tx, &rows, ABSOLUTE_LIMIT, now, ctx).await?;
            tx.commit().await?;
            if some == 0 {
                return Ok(all);
            }
            all += some;
        }
    }

    /// Opens a session for `user` through `client_id`, and returns it with
    /// its first refresh token, which is shown once. It ends as long after
    /// `now` as [`Store::session_lifetime_hours`] says at this moment.
    pub async fn create_session(
        &self,
        user: Uuid,
        client_id: &str,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<(Session, String)> {
        self.create_session_for(user, client_id, None, now, ctx)
            .await
    }

    /// [`Store::create_session`] with tokens bound to `resource`.
    pub async fn create_session_for(
        &self,
        user: Uuid,
        client_id: &str,
        resource: Option<&str>,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<(Session, String)> {
        let token = random_secret();
        let mut tx = self.pool.begin().await?;
        let lifetime = Duration::hours(session_lifetime_hours_in(&mut tx).await?);
        let end = (now + lifetime)
            .replace_nanosecond(0)
            .expect("0 nanoseconds is in range");
        let row = sqlx::query(concat!(
            "insert into sessions (user_id, client_id, refresh_sha256, absolute_expires_at, \
             created_at, resource) values ($1, $2, $3, $4, $5, $6) returning ",
            session_columns!()
        ))
        .bind(user)
        .bind(client_id)
        .bind(&hash_secret(&token)[..])
        .bind(end)
        .bind(now)
        .bind(resource)
        .fetch_one(&mut *tx)
        .await?;
        client_used(&mut tx, client_id, now).await?;
        let session = from_row(&row)?;
        let mut details = json!({"client_id": cut(client_id, URL_MAX)});
        if let Some(resource) = resource {
            details["resource"] = cut(resource, URL_MAX).into();
        }
        let opened = ctx
            .event("session.opened", Outcome::Success, now)
            .with_credential(session_credential(session.id))
            .with_details(details);
        audit::record(&mut tx, &opened).await?;
        tx.commit().await?;
        Ok((session, token))
    }

    /// Looks up a presented refresh token. A live session comes back locked,
    /// for the caller to re-check the person and rotate the token. `ctx` is
    /// Sekisho's own (`system`), which ends a session whose time is up or
    /// whose token was used twice: whoever holds a stolen token is unknown.
    pub async fn begin_refresh(
        &self,
        presented: &str,
        client_id: &str,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<RefreshCheck> {
        let sha = hash_secret(presented);
        let mut tx = self.pool.begin().await?;
        let current = sqlx::query(concat!(
            "select ",
            session_columns!(),
            " from sessions where refresh_sha256 = $1 for update"
        ))
        .bind(&sha[..])
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(row) = current {
            let session = from_row(&row)?;
            let ended_at: Option<OffsetDateTime> = row.try_get("ended_at")?;
            if session.client_id != client_id {
                return Ok(RefreshCheck::OtherClient);
            }
            if ended_at.is_some() {
                return Ok(RefreshCheck::Ended);
            }
            if session.absolute_expires_at <= now {
                end_session_in(&mut tx, &session.id, ABSOLUTE_LIMIT, now, ctx).await?;
                tx.commit().await?;
                return Ok(RefreshCheck::Expired);
            }
            return Ok(RefreshCheck::Live(RefreshLock { tx, session }));
        }

        let previous = sqlx::query(concat!(
            "select ",
            session_columns!(),
            " from sessions where previous_refresh_sha256 = $1 limit 1 for update"
        ))
        .bind(&sha[..])
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = previous else {
            return Ok(RefreshCheck::Unknown);
        };
        let session = from_row(&row)?;
        let ended_at: Option<OffsetDateTime> = row.try_get("ended_at")?;
        let rotated_at: Option<OffsetDateTime> = row.try_get("rotated_at")?;
        if session.client_id != client_id {
            return Ok(RefreshCheck::OtherClient);
        }
        if ended_at.is_some() {
            return Ok(RefreshCheck::Ended);
        }
        if rotated_at.is_some_and(|at| now < at + REUSE_GRACE) {
            return Ok(RefreshCheck::ReusedInGrace);
        }
        end_session_in(&mut tx, &session.id, "reused", now, ctx).await?;
        tx.commit().await?;
        Ok(RefreshCheck::Reused)
    }

    /// The session a refresh token belongs to, whether it is the current one
    /// or the one before: for the record of its refusal. Changes nothing.
    pub async fn refresh_session(&self, presented: &str) -> Result<Option<Session>> {
        let sha = hash_secret(presented);
        let row = sqlx::query(concat!(
            "select ",
            session_columns!(),
            " from sessions where refresh_sha256 = $1 or previous_refresh_sha256 = $1 limit 1"
        ))
        .bind(&sha[..])
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| from_row(&row)).transpose()
    }

    /// RFC 7009: ends the session whose current refresh token this is, if it
    /// was issued to `client_id`. `false` for anything else. The record names
    /// the session's person, who is known only here: `ctx` gives the rest.
    pub async fn end_session_by_refresh(
        &self,
        presented: &str,
        client_id: &str,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let session: Option<(Uuid, Uuid, String)> = sqlx::query_as(
            "select s.id, u.id, u.email from sessions s join users u on u.id = s.user_id \
             where s.refresh_sha256 = $1 and s.client_id = $2 for update of s",
        )
        .bind(&hash_secret(presented)[..])
        .bind(client_id)
        .fetch_optional(&mut *tx)
        .await?;
        let ended = match session {
            Some((id, user, email)) => {
                let ctx = ctx.acting(Actor::person(user, email), Some(session_credential(id)));
                end_session_in(&mut tx, &id, "revoked", now, &ctx).await?
            }
            None => false,
        };
        tx.commit().await?;
        Ok(ended)
    }

    /// Whether `user`'s session is open and its time isn't up, read now rather
    /// than from a cache.
    pub async fn session_live(
        &self,
        session: &Uuid,
        user: &Uuid,
        now: OffsetDateTime,
    ) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "select exists (select 1 from sessions where id = $1 and user_id = $2 \
             and ended_at is null and absolute_expires_at > $3)",
        )
        .bind(session)
        .bind(user)
        .bind(now)
        .fetch_one(&self.pool)
        .await?)
    }

    /// Ends one session; `false` if it had already ended or doesn't exist.
    pub async fn end_session(
        &self,
        session: &Uuid,
        reason: &'static str,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let ended = end_session_in(&mut tx, session, reason, now, ctx).await?;
        tx.commit().await?;
        Ok(ended)
    }

    /// Ends every open session of `user`, and returns how many ended.
    pub async fn end_user_sessions(
        &self,
        user: &Uuid,
        reason: &'static str,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<u64> {
        let mut tx = self.pool.begin().await?;
        // The person before their sessions, as everywhere.
        sqlx::query("select 1 from users where id = $1 for update")
            .bind(user)
            .execute(&mut *tx)
            .await?;
        let ended = end_user_sessions(&mut tx, user, reason, now, ctx).await?;
        tx.commit().await?;
        Ok(ended)
    }

    /// The connector is gone, so the people whose latest sign-in came
    /// through it can't be checked at their identity provider again. As for
    /// a refusal there, their sessions end (`connector_deleted`), their Dex
    /// tokens go and their keys are invalid until they sign in another way.
    /// Returns how many sessions ended.
    pub async fn connector_deleted(
        &self,
        connector_id: &str,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<u64> {
        let mut tx = self.pool.begin().await?;
        let (_, ended) = end_connector_access(&mut tx, connector_id, now, ctx).await?;
        tx.commit().await?;
        Ok(ended)
    }

    /// [`Store::connector_deleted`] for a connector Dex no longer has, whose
    /// deletion was never finished here. It is recorded as
    /// `connector.deleted`. Returns whether anybody was left to refuse;
    /// otherwise nothing changes.
    pub async fn connector_already_gone(
        &self,
        connector_id: &str,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let (people, sessions) = end_connector_access(&mut tx, connector_id, now, ctx).await?;
        if people == 0 && sessions == 0 {
            return Ok(false);
        }
        // Dex no longer knows its type and name.
        let event = ctx
            .event("connector.deleted", Outcome::Success, now)
            .with_target(Target {
                kind: "connector",
                id: Some(connector_id.to_owned()),
                name: None,
            })
            .with_details(json!({
                "already_gone": true,
                "people": people,
                "sessions": sessions,
            }));
        audit::record(&mut tx, &event).await?;
        tx.commit().await?;
        Ok(true)
    }
}

/// Refuses the people whose latest sign-in came through `connector_id`.
/// Returns how many weren't refused before, and how many sessions ended.
async fn end_connector_access(
    conn: &mut PgConnection,
    connector_id: &str,
    now: OffsetDateTime,
    ctx: &AuditContext,
) -> Result<(u64, u64)> {
    // The people first, in ID order, then their sessions and Dex tokens, as
    // everywhere.
    let found: Vec<(Uuid, bool)> = sqlx::query_as(
        "select id, idp_refused_at is null from users where dex_connector = $1 \
         order by id for update",
    )
    .bind(connector_id)
    .fetch_all(&mut *conn)
    .await?;
    if found.is_empty() {
        return Ok((0, 0));
    }
    let refused = found.iter().filter(|(_, newly)| *newly).count() as u64;
    let people: Vec<Uuid> = found.into_iter().map(|(id, _)| id).collect();
    sqlx::query(
        "update users set idp_refused_at = coalesce(idp_refused_at, $2) where id = any($1)",
    )
    .bind(&people)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    let ended = end_sessions_of(&mut *conn, &people, "connector_deleted", now, ctx).await?;
    sqlx::query("delete from dex_tokens where user_id = any($1)")
        .bind(&people)
        .execute(&mut *conn)
        .await?;
    crate::mcp::forget_users(&mut *conn, &people, "connector_deleted", ctx, now).await?;
    notify(&mut *conn, ChangeKind::Users).await?;
    Ok((refused, ended))
}
