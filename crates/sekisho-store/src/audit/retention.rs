//! Deletes the records whose time is over, by class (D351): `audit_events`
//! after the security days, `tool_calls` and `model_calls` after the usage
//! days, `spend_daily` after the spend days. The webhooks' messages, with
//! their deliveries and attempts, go after the usage days too.
//!
//! The monthly tables lose whole partitions, each in one short transaction:
//! `DROP TABLE` together with the record that it went. The drop takes ACCESS
//! EXCLUSIVE on the parent too, so inserts wait behind it; it gives up after
//! [`LOCK_WAIT`] and leaves the table for the next run. (`DETACH ...
//! CONCURRENTLY` wouldn't hold them up, but can't run in a transaction, so not
//! with its record.)
//!
//! **A legal hold stops everything here.** Each deletion of a record first
//! takes the lock that turning a hold on takes, and only then reads the hold
//! and the days: once the hold is saved, no record goes. A setting that can't
//! be read is an error, and deletes nothing.

use sekisho_core::audit::{Actor, AuditEvent, Outcome, Target};
use serde_json::{Value, json};
use sqlx::{PgConnection, Postgres, Transaction};
use time::{Date, Duration, OffsetDateTime, UtcOffset};
use uuid::Uuid;

use crate::audit::partitions::{next_month, partition_month};
use crate::audit::record;
use crate::error::bad_column;
use crate::install::{Retention, audit_retention_in, legal_hold_in, lock_settings};
use crate::{Result, Store, StoreError};

/// How long a deletion waits for each lock, and so holds inserts up.
const LOCK_WAIT: &str = "set local lock_timeout = '1s'";

const SPEND_DAILY: &str = "spend_daily";
const WEBHOOK_OUTBOX: &str = "webhook_outbox";

/// Which of the settings says how long a table keeps its records.
type DaysOf = fn(&Retention) -> i64;

/// The tables with a partition a month, in the order they are looked at.
const MONTHLY: [(&str, DaysOf); 3] = [
    ("audit_events", |days| days.security_days),
    ("tool_calls", |days| days.usage_days),
    ("model_calls", |days| days.usage_days),
];

/// What one run of [`Store::apply_retention`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RetentionReport {
    /// A legal hold is on: the run stopped where it saw it.
    pub held: bool,
    /// The partitions dropped, by name.
    pub dropped: Vec<String>,
    /// How many of the daily totals' rows were deleted.
    pub spend_rows: u64,
    /// How many messages to webhooks were deleted, with their deliveries.
    pub webhook_messages: u64,
    /// How many request IDs of model calls were deleted.
    pub ids: u64,
    /// The tables that were in use, and so are left for the next run.
    pub busy: Vec<&'static str>,
}

/// What came of one deletion.
enum Deletion {
    /// This many rows or partitions went.
    Done(u64),
    Held,
}

impl Store {
    /// The database's own time. What is old enough to go is decided by it,
    /// since a host whose clock is years ahead would delete everything.
    pub async fn database_time(&self) -> Result<OffsetDateTime> {
        Ok(sqlx::query_scalar("select clock_timestamp()")
            .fetch_one(&self.pool)
            .await?)
    }

    /// Deletes what is older at `now` (the database's time) than its class's
    /// days, unless a legal hold is on. Safe to run at once on several
    /// replicas, and to break off: the next run does the rest.
    pub async fn apply_retention(&self, now: OffsetDateTime) -> Result<RetentionReport> {
        let mut report = RetentionReport::default();
        let mut conn = self.pool.acquire().await?;
        if legal_hold_in(&mut conn).await?.is_some() {
            report.held = true;
            return Ok(report);
        }
        let days = audit_retention_in(&mut conn).await?;
        drop(conn);

        for (table, days_of) in MONTHLY {
            for (name, month) in self.attached(table).await? {
                if !is_due(month, days_of(&days), now) {
                    break;
                }
                match self.drop_month(table, days_of, &name, month, now).await {
                    Ok(Deletion::Done(0)) => {}
                    Ok(Deletion::Done(_)) => report.dropped.push(name),
                    Ok(Deletion::Held) => {
                        report.held = true;
                        return Ok(report);
                    }
                    Err(error) if in_use(&error) => {
                        report.busy.push(table);
                        break;
                    }
                    Err(error) => return Err(error),
                }
            }
        }

        match self.delete_totals(now).await {
            Ok(Deletion::Done(rows)) => report.spend_rows = rows,
            Ok(Deletion::Held) => {
                report.held = true;
                return Ok(report);
            }
            Err(error) if in_use(&error) => report.busy.push(SPEND_DAILY),
            Err(error) => return Err(error),
        }

        match self.delete_webhook_messages(now).await {
            Ok(Deletion::Done(rows)) => report.webhook_messages = rows,
            Ok(Deletion::Held) => {
                report.held = true;
                return Ok(report);
            }
            Err(error) if in_use(&error) => report.busy.push(WEBHOOK_OUTBOX),
            Err(error) => return Err(error),
        }

        report.ids = self.delete_ids().await?;
        Ok(report)
    }

    /// The partitions attached to `table` and their months, oldest first. One
    /// whose name says no month is an error: Sekisho didn't make it.
    async fn attached(&self, table: &str) -> Result<Vec<(String, Date)>> {
        let names: Vec<String> = sqlx::query_scalar(
            "select c.relname::text from pg_inherits i \
             join pg_class c on c.oid = i.inhrelid \
             join pg_class p on p.oid = i.inhparent \
             where p.relname = $1 and p.relnamespace = current_schema()::regnamespace",
        )
        .bind(table)
        .fetch_all(&self.pool)
        .await?;
        let mut months = Vec::with_capacity(names.len());
        for name in names {
            let month = partition_month(table, &name)
                .ok_or_else(|| bad_column("name of a partition", &name))?;
            months.push((name, month));
        }
        months.sort_by_key(|(_, month)| *month);
        Ok(months)
    }

    /// A transaction to delete records in, with the days as they are now;
    /// `None` when a legal hold is on. No hold can be turned on until it ends.
    async fn deleting(&self) -> Result<Option<(Transaction<'static, Postgres>, Retention)>> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(LOCK_WAIT).execute(&mut *tx).await?;
        lock_settings(&mut tx).await?;
        if legal_hold_in(&mut tx).await?.is_some() {
            return Ok(None);
        }
        let days = audit_retention_in(&mut tx).await?;
        Ok(Some((tx, days)))
    }

    /// Drops the partition `name` of `table`, and records it. `Done(0)` when
    /// another replica already did, or the days were raised meanwhile.
    async fn drop_month(
        &self,
        table: &'static str,
        days_of: DaysOf,
        name: &str,
        month: Date,
        now: OffsetDateTime,
    ) -> Result<Deletion> {
        let Some((mut tx, days)) = self.deleting().await? else {
            return Ok(Deletion::Held);
        };
        let days = days_of(&days);
        if !is_due(month, days, now) || !is_attached(&mut tx, table, name).await? {
            return Ok(Deletion::Done(0));
        }
        // The name is one `partition_name` makes: `partition_month` checked.
        sqlx::query(sqlx::AssertSqlSafe(format!("drop table {name}")))
            .execute(&mut *tx)
            .await?;
        let month = format!("{}-{:02}", month.year(), u8::from(month.month()));
        let details = json!({ "month": month, "days": days });
        record_applied(&mut tx, table, details, now).await?;
        tx.commit().await?;
        tracing::info!(table, month, days, "deleted a month of old records");
        Ok(Deletion::Done(1))
    }

    /// Deletes the daily totals of the days before the one `now` is that many
    /// days after, and records it when one went.
    async fn delete_totals(&self, now: OffsetDateTime) -> Result<Deletion> {
        let Some((mut tx, days)) = self.deleting().await? else {
            return Ok(Deletion::Held);
        };
        let days = days.spend_days;
        let before = (now - Duration::days(days))
            .to_offset(UtcOffset::UTC)
            .date();
        let rows = sqlx::query("delete from spend_daily where day < $1")
            .bind(before)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if rows > 0 {
            let details = json!({ "before": before.to_string(), "days": days, "rows": rows });
            record_applied(&mut tx, SPEND_DAILY, details, now).await?;
            tx.commit().await?;
            tracing::info!(%before, days, rows, "deleted old daily totals");
        }
        Ok(Deletion::Done(rows))
    }

    /// Deletes the webhooks' messages older than the usage days, but for those
    /// with a delivery that still waits. Their deliveries and attempts, the
    /// delivery log, go with them. Not recorded: they are no audit records.
    async fn delete_webhook_messages(&self, now: OffsetDateTime) -> Result<Deletion> {
        let Some((mut tx, days)) = self.deleting().await? else {
            return Ok(Deletion::Held);
        };
        // The endpoints first, as everywhere: deleting one takes the same
        // deliveries in another order.
        sqlx::query("select 1 from webhook_endpoints order by id for share")
            .execute(&mut *tx)
            .await?;
        // Locked first and looked at again after: a redelivery asked for
        // meanwhile locks its message too, and then waits or is seen.
        let old: Vec<Uuid> = sqlx::query_scalar(
            "select id from webhook_outbox o where occurred_at < $1 \
             and not exists (select from webhook_deliveries d \
                 where d.outbox_id = o.id and d.state = 'pending') \
             order by id for update",
        )
        .bind(now - Duration::days(days.usage_days))
        .fetch_all(&mut *tx)
        .await?;
        if old.is_empty() {
            return Ok(Deletion::Done(0));
        }
        let rows = sqlx::query(
            "delete from webhook_outbox o where id = any($1) \
             and not exists (select from webhook_deliveries d \
                 where d.outbox_id = o.id and d.state = 'pending')",
        )
        .bind(&old)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(Deletion::Done(rows))
    }

    /// Deletes the request IDs of model calls older than every month of
    /// `model_calls` there is, so an ID never goes before its call. Until
    /// then it stops a repeat from being charged. Not recorded: an ID is no
    /// record, and its call's month was.
    async fn delete_ids(&self) -> Result<u64> {
        let months = self.attached("model_calls").await?;
        let Some((_, oldest)) = months.first() else {
            return Ok(0);
        };
        // The hold is only looked at, without its lock: an ID is no record.
        Ok(sqlx::query(
            "delete from model_call_ids where occurred_at < $1 \
             and not exists (select from install_settings where name = 'legal_hold')",
        )
        .bind(oldest.midnight().assume_utc())
        .execute(&self.pool)
        .await?
        .rows_affected())
    }
}

/// Whether every record of `month` is at least `days` old at `now`.
fn is_due(month: Date, days: i64, now: OffsetDateTime) -> bool {
    next_month(month).midnight().assume_utc() <= now - Duration::days(days)
}

/// Whether `name` is still a partition of `table`.
async fn is_attached(conn: &mut PgConnection, table: &str, name: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "select exists (select 1 from pg_inherits i \
         join pg_class c on c.oid = i.inhrelid \
         join pg_class p on p.oid = i.inhparent \
         where p.relname = $1 and p.relnamespace = current_schema()::regnamespace \
         and c.relname = $2 and c.relnamespace = p.relnamespace)",
    )
    .bind(table)
    .bind(name)
    .fetch_one(conn)
    .await?)
}

async fn record_applied(
    conn: &mut PgConnection,
    table: &str,
    details: Value,
    now: OffsetDateTime,
) -> Result<()> {
    let event = AuditEvent::new(
        "audit.retention_applied",
        Outcome::Success,
        Actor::system(),
        now,
    )
    .with_target(Target {
        kind: "table",
        id: None,
        name: Some(table.to_owned()),
    })
    .with_details(details);
    record(conn, &event).await?;
    Ok(())
}

/// Whether `error` says that a lock wasn't had in time.
fn in_use(error: &StoreError) -> bool {
    matches!(error, StoreError::Db(sqlx::Error::Database(d))
        if d.code().as_deref() == Some("55P03"))
}
