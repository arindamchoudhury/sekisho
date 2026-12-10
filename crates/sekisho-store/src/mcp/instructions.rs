//! Checking connections (D289) and keeping the `instructions` of servers
//! whose entries say `instructions: keep` (D296, D297).
//!
//! Sekisho asks a server itself, so it learns that a token stopped working
//! before the person's next call fails. Several replicas see the same
//! requests; each check is claimed by one of them, in the same statement
//! that records it.

use std::collections::HashMap;
use std::time::Duration;

use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use super::connections::{ConnectionKey, cap_sha256};
use crate::{Result, Store};

/// `now - every`, as a point in time.
fn cutoff(now: OffsetDateTime, every: Duration) -> OffsetDateTime {
    now - time::Duration::try_from(every).unwrap_or(time::Duration::MAX)
}

impl Store {
    /// Claims the right to check a connection: true for one caller per
    /// `every`, and only while the connection is connected. The claim is
    /// recorded in `checked_at` by the update that grants it.
    pub async fn claim_connection_check(
        &self,
        k: &ConnectionKey,
        now: OffsetDateTime,
        every: Duration,
    ) -> Result<bool> {
        let claimed = sqlx::query(
            "update mcp_connections set checked_at = $5 \
             where user_id = $1 and entry_id = $2 and url = $3 and cap_sha256 = $4 \
             and status = 'connected' and (checked_at is null or checked_at <= $6)",
        )
        .bind(k.user)
        .bind(k.entry)
        .bind(&k.url)
        .bind(cap_sha256(&k.cap))
        .bind(now)
        .bind(cutoff(now, every))
        .execute(&self.pool)
        .await?;
        Ok(claimed.rows_affected() > 0)
    }

    /// Claims the read of a kept server that needs no sign-in: true for one
    /// caller per `every`. The row (with no person) is made empty if it
    /// wasn't there.
    pub async fn claim_instructions_read(
        &self,
        entry: Uuid,
        url: &str,
        now: OffsetDateTime,
        every: Duration,
    ) -> Result<bool> {
        let claimed: Option<Uuid> = sqlx::query_scalar(
            "insert into mcp_instructions as i (user_id, entry_id, url, text, read_at) \
             values (null, $1, $2, '', $3) \
             on conflict (user_id, entry_id, url) do update set read_at = excluded.read_at \
             where i.read_at <= $4 returning id",
        )
        .bind(entry)
        .bind(url)
        .bind(now)
        .bind(cutoff(now, every))
        .fetch_optional(&self.pool)
        .await?;
        Ok(claimed.is_some())
    }

    /// Keeps what a server said for a person, or for everyone (`None`). An
    /// empty text keeps that there is nothing to pass on.
    pub async fn save_instructions(
        &self,
        user: Option<Uuid>,
        entry: Uuid,
        url: &str,
        text: &str,
        now: OffsetDateTime,
    ) -> Result<()> {
        sqlx::query(
            "insert into mcp_instructions (user_id, entry_id, url, text, read_at) \
             values ($1, $2, $3, $4, $5) \
             on conflict (user_id, entry_id, url) do update \
             set text = excluded.text, read_at = excluded.read_at",
        )
        .bind(user)
        .bind(entry)
        .bind(url)
        .bind(text)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// What the kept servers said, by entry: the person's own text, else the
    /// shared one. Only for the URL asked about, and only text there is.
    pub async fn kept_instructions(
        &self,
        user: Uuid,
        servers: &[(Uuid, String)],
    ) -> Result<HashMap<Uuid, String>> {
        if servers.is_empty() {
            return Ok(HashMap::new());
        }
        let entries: Vec<Uuid> = servers.iter().map(|(e, _)| *e).collect();
        let urls: Vec<String> = servers.iter().map(|(_, u)| u.clone()).collect();
        let rows: Vec<(Uuid, Option<Uuid>, String)> = sqlx::query_as(
            "select i.entry_id, i.user_id, i.text from mcp_instructions i \
             join unnest($2::uuid[], $3::text[]) as wanted(entry_id, url) \
             on wanted.entry_id = i.entry_id and wanted.url = i.url \
             where (i.user_id = $1 or i.user_id is null) and i.text <> ''",
        )
        .bind(user)
        .bind(&entries)
        .bind(&urls)
        .fetch_all(&self.pool)
        .await?;
        let mut out: HashMap<Uuid, (bool, String)> = HashMap::new();
        for (entry, owner, text) in rows {
            let own = owner.is_some();
            match out.get(&entry) {
                Some((true, _)) if !own => {}
                _ => {
                    out.insert(entry, (own, text));
                }
            }
        }
        Ok(out.into_iter().map(|(e, (_, t))| (e, t)).collect())
    }
}

/// Deletes a person's kept instructions of the servers of `entry`.
pub(super) async fn forget(conn: &mut PgConnection, user: Uuid, entry: Uuid) -> Result<()> {
    sqlx::query("delete from mcp_instructions where user_id = $1 and entry_id = $2")
        .bind(user)
        .bind(entry)
        .execute(conn)
        .await?;
    Ok(())
}

/// Deletes the rows no kept server of any environment has: the server is
/// gone, moved to another URL, or no longer keeps its instructions.
pub(super) async fn prune(conn: &mut PgConnection, kept: &[(Uuid, String)]) -> Result<()> {
    let entries: Vec<Uuid> = kept.iter().map(|(e, _)| *e).collect();
    let urls: Vec<String> = kept.iter().map(|(_, u)| u.clone()).collect();
    sqlx::query(
        "delete from mcp_instructions i where not exists ( \
         select 1 from unnest($1::uuid[], $2::text[]) as k(entry_id, url) \
         where k.entry_id = i.entry_id and k.url = i.url)",
    )
    .bind(&entries)
    .bind(&urls)
    .execute(conn)
    .await?;
    Ok(())
}
