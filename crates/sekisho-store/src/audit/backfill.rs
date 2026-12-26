//! Copies into the audit what Sekisho recorded elsewhere before it had one.

use std::collections::BTreeSet;

use sekisho_core::audit::{Actor, AuditContext, AuditEvent, Outcome};
use serde_json::json;
use sqlx::Row;
use time::{OffsetDateTime, UtcOffset};
use uuid::Uuid;

use super::change::{Who, entry_target, who};
use super::record_many;
use crate::catalog::{EntryKey, entry_kind, entry_name, source_name};
use crate::{Result, Store};

/// The install setting that says the quarantines were copied.
const QUARANTINES_COPIED: &str = "audit_quarantine_backfilled";

/// One period in quarantine, as the entry's history has it.
struct Period {
    entry: Uuid,
    key: EntryKey,
    reason: String,
    quarantined: (Uuid, OffsetDateTime),
    lifted: Option<(Uuid, OffsetDateTime)>,
}

impl Store {
    /// Copies the quarantines made before the audit recorded them (D177), at
    /// their own times, once: it does nothing when that was done, and two
    /// replicas starting at once copy them once. Run it before the server
    /// listens, since a later one would copy what has been recorded since.
    pub async fn backfill_quarantines(&self) -> Result<()> {
        let done: bool =
            sqlx::query_scalar("select exists (select 1 from install_settings where name = $1)")
                .bind(QUARANTINES_COPIED)
                .fetch_one(&self.pool)
                .await?;
        if done {
            return Ok(());
        }
        // Partitions are made in transactions of their own.
        let times: Vec<OffsetDateTime> = sqlx::query_scalar(
            "select quarantined_at from catalog_quarantines \
             union select lifted_at from catalog_quarantines where lifted_at is not null",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut months = BTreeSet::new();
        for at in times {
            let day = at.to_offset(UtcOffset::UTC);
            if months.insert((day.year(), u8::from(day.month()))) {
                self.ensure_partition_for(at).await?;
            }
        }

        let mut tx = self.pool.begin().await?;
        // First, so that a second replica waits here and then finds it.
        let mine = sqlx::query(
            "insert into install_settings (name, value) values ($1, '') \
             on conflict (name) do nothing",
        )
        .bind(QUARANTINES_COPIED)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if mine == 0 {
            return Ok(());
        }
        let rows = sqlx::query(
            "select q.entry_id, e.kind, e.name, s.name as source, q.reason, q.quarantined_by, \
             q.quarantined_at, q.lifted_by, q.lifted_at \
             from catalog_quarantines q join catalog_entries e on e.id = q.entry_id \
             join catalog_sources s on s.id = e.source_id order by q.quarantined_at, q.id",
        )
        .fetch_all(&mut *tx)
        .await?;
        let mut periods = Vec::with_capacity(rows.len());
        for row in &rows {
            let lifted: (Option<Uuid>, Option<OffsetDateTime>) =
                (row.try_get("lifted_by")?, row.try_get("lifted_at")?);
            periods.push(Period {
                entry: row.try_get("entry_id")?,
                key: EntryKey {
                    kind: entry_kind(&row.try_get::<String, _>("kind")?)?,
                    source: source_name(&row.try_get::<String, _>("source")?)?,
                    name: entry_name(&row.try_get::<String, _>("name")?)?,
                },
                reason: row.try_get("reason")?,
                quarantined: (
                    row.try_get("quarantined_by")?,
                    row.try_get("quarantined_at")?,
                ),
                lifted: lifted.0.zip(lifted.1),
            });
        }
        let ids: Vec<Uuid> = periods
            .iter()
            .flat_map(|p| [Some(p.quarantined.0), p.lifted.map(|l| l.0)])
            .flatten()
            .collect();
        let people = who(&mut tx, &ids).await?;
        let mut events = Vec::new();
        for period in &periods {
            events.push(period.event("catalog.entry_quarantined", period.quarantined, &people));
            if let Some(lifted) = period.lifted {
                events.push(period.event("catalog.entry_quarantine_lifted", lifted, &people));
            }
        }
        record_many(&mut tx, &events).await?;
        tx.commit().await?;
        Ok(())
    }
}

impl Period {
    /// By the email they have now; how they came is not known, and neither is
    /// the revision then in use.
    fn event(
        &self,
        name: &'static str,
        (by, at): (Uuid, OffsetDateTime),
        people: &std::collections::HashMap<Uuid, Who>,
    ) -> AuditEvent {
        let email = people.get(&by).map(|p| p.name.clone()).unwrap_or_default();
        AuditContext::system()
            .acting(Actor::person(by, email), None)
            .event(name, Outcome::Success, at)
            .with_target(entry_target(self.entry, &self.key))
            .with_details(json!({ "reason": self.reason, "backfilled": true }))
    }
}
