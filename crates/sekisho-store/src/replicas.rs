//! The Sekishos running on this database (D364).
//!
//! The one that relayed an answer knows best what it cost, but agentgateway's
//! report of it may reach another. That one keeps a report that isn't complete
//! and asks here whether the first is still there to charge the request. Each
//! names itself by the 8 hex digits its request IDs begin with, and renews its
//! row every few seconds. Ages are measured by the database's clock, so the
//! hosts' own needn't agree.

use std::time::Duration;

use crate::{Result, Store};

/// A row this old is of no use to anyone: its replica stopped without taking
/// it away.
const FORGOTTEN: Duration = Duration::from_secs(24 * 60 * 60);

/// What has become of a request another replica may charge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallState {
    /// It is recorded, and charged if it was to be.
    Recorded,
    /// It isn't, but its replica is still there.
    Expected,
    /// It isn't, and its replica is gone.
    Lost,
}

impl Store {
    /// Says that `replica` is running.
    pub async fn renew_replica(&self, replica: &str) -> Result<()> {
        sqlx::query(
            "with forgotten as ( \
                 delete from replicas \
                 where id <> $1 and seen_at < clock_timestamp() - make_interval(secs => $2) \
             ) \
             insert into replicas (id, seen_at) values ($1, clock_timestamp()) \
             on conflict (id) do update set seen_at = excluded.seen_at",
        )
        .bind(replica)
        .bind(FORGOTTEN.as_secs_f64())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Says that `replica` has stopped: it charges nothing more.
    pub async fn remove_replica(&self, replica: &str) -> Result<()> {
        sqlx::query("delete from replicas where id = $1")
            .bind(replica)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Whether the request `request` is recorded.
    pub async fn is_recorded(&self, request: &str) -> Result<bool> {
        let _room = self.charges.acquire().await.ok();
        let recorded =
            sqlx::query_scalar("select exists (select from model_call_ids where request_id = $1)")
                .bind(request)
                .fetch_one(&self.pool)
                .await?;
        Ok(recorded)
    }

    /// What has become of `request`, which `replica` relayed. A replica that
    /// hasn't renewed its row for `gone_after` counts as gone.
    pub async fn call_state(
        &self,
        request: &str,
        replica: &str,
        gone_after: Duration,
    ) -> Result<CallState> {
        // Thousands may ask at once when a replica stops: they share the
        // room the charges have, and leave the rest to request checks.
        let _room = self.charges.acquire().await.ok();
        let (recorded, running): (bool, bool) = sqlx::query_as(
            "select exists (select from model_call_ids where request_id = $1), \
                 exists (select from replicas where id = $2 \
                     and seen_at > clock_timestamp() - make_interval(secs => $3))",
        )
        .bind(request)
        .bind(replica)
        .bind(gone_after.as_secs_f64())
        .fetch_one(&self.pool)
        .await?;
        Ok(match (recorded, running) {
            (true, _) => CallState::Recorded,
            (false, true) => CallState::Expected,
            (false, false) => CallState::Lost,
        })
    }
}
