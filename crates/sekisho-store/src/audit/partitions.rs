//! Monthly partitions of the audit tables.
//!
//! A table is partitioned by range on `occurred_at`, one partition a month in
//! UTC, and has no default partition: a record whose month has none fails to
//! insert instead of landing in a catch-all that retention could never drop.
//! So the server makes the current month's partition and two ahead before it
//! listens and then every day, and `migrate` does the same.
//!
//! A partition is made as a table of its own (`CREATE TABLE ... (LIKE parent
//! INCLUDING ALL)`) and then attached. `CREATE TABLE ... PARTITION OF` takes
//! ACCESS EXCLUSIVE on the parent and holds every insert behind it for as
//! long as it waits for a lock; `ATTACH PARTITION` takes only SHARE UPDATE
//! EXCLUSIVE on the parent, which inserts don't conflict with.

use time::{Date, Month, OffsetDateTime, UtcOffset};

use crate::{Result, Store};

/// The tables partitioned by month, as `ensure_partitions` knows them. Task 6
/// adds `model_calls`.
pub(crate) const PARTITIONED: &[&str] = &["audit_events", "tool_calls"];

/// How many months are made ahead of the current one.
const MONTHS_AHEAD: u8 = 2;

/// `pg_advisory_xact_lock` key that serialises partition creation across
/// replicas: `CREATE TABLE IF NOT EXISTS` alone can still fail with a
/// duplicate key in the catalog when two sessions create the same table at
/// once.
const PARTITION_LOCK: i64 = 0x5e4b_a0d1;

impl Store {
    /// Makes the partitions of the month of `now` and the two after it, for
    /// every partitioned audit table, where they don't exist yet. Safe to
    /// call at once on several replicas, and often: a partition that exists is
    /// found without a lock.
    pub async fn ensure_partitions(&self, now: OffsetDateTime) -> Result<()> {
        let mut month = month_start(now);
        for _ in 0..=MONTHS_AHEAD {
            self.ensure_month(month).await?;
            month = next_month(month);
        }
        Ok(())
    }

    /// Makes the partitions of the one UTC month `at` falls in, for every
    /// partitioned audit table, where they don't exist yet: for a record that
    /// is written at a time in the past, such as a backfill. The same lock and
    /// code as [`ensure_partitions`](Self::ensure_partitions).
    pub async fn ensure_partition_for(&self, at: OffsetDateTime) -> Result<()> {
        self.ensure_month(month_start(at)).await
    }

    async fn ensure_month(&self, month: Date) -> Result<()> {
        let next = next_month(month);
        for table in PARTITIONED {
            self.ensure_partition(table, month, next).await?;
        }
        Ok(())
    }

    async fn ensure_partition(&self, table: &str, from: Date, to: Date) -> Result<()> {
        let name = partition_name(table, from);
        if self.partition_exists(&name).await? {
            return Ok(());
        }
        // The names and dates are made here, never read from a request.
        let statements = [
            format!("create table {name} (like {table} including all)"),
            // A TRUNCATE straight on a partition fires no trigger of the
            // parent's, and a statement trigger isn't cloned from it.
            format!(
                "create trigger {name}_no_truncate before truncate on {name} \
                 for each statement execute function sekisho_audit_append_only()"
            ),
            // Attaching clones the parent's row triggers, the append-only one.
            format!(
                "alter table {table} attach partition {name} \
                 for values from ('{from} 00:00:00+00') to ('{to} 00:00:00+00')"
            ),
        ];
        let mut tx = self.pool.begin().await?;
        sqlx::query("select pg_advisory_xact_lock($1)")
            .bind(PARTITION_LOCK)
            .execute(&mut *tx)
            .await?;
        // Another replica may have made it while this one waited. The catalog
        // is read, not `to_regclass`, which can answer from a name cache that
        // predates the wait.
        let made: bool = sqlx::query_scalar(
            "select exists (select 1 from pg_class where relname = $1 \
             and relnamespace = current_schema()::regnamespace)",
        )
        .bind(&name)
        .fetch_one(&mut *tx)
        .await?;
        if made {
            return Ok(());
        }
        for statement in statements {
            sqlx::query(sqlx::AssertSqlSafe(statement))
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn partition_exists(&self, name: &str) -> Result<bool> {
        Ok(sqlx::query_scalar("select to_regclass($1) is not null")
            .bind(name)
            .fetch_one(&self.pool)
            .await?)
    }
}

/// `audit_events_y2026m12`.
pub(crate) fn partition_name(table: &str, month: Date) -> String {
    format!("{table}_y{}m{:02}", month.year(), u8::from(month.month()))
}

/// The first day of the UTC month `at` falls in.
fn month_start(at: OffsetDateTime) -> Date {
    let at = at.to_offset(UtcOffset::UTC);
    Date::from_calendar_date(at.year(), at.month(), 1).expect("the first of a month exists")
}

fn next_month(month: Date) -> Date {
    let (year, next) = match month.month() {
        Month::December => (month.year() + 1, Month::January),
        other => (month.year(), other.next()),
    };
    Date::from_calendar_date(year, next, 1).expect("the first of a month exists")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months_roll_over_the_year() {
        let at = time::OffsetDateTime::from_unix_timestamp(1_798_761_599).unwrap(); // 2026-12-31 23:59:59 UTC
        let december = month_start(at);
        assert_eq!(
            partition_name("audit_events", december),
            "audit_events_y2026m12"
        );
        assert_eq!(
            partition_name("audit_events", next_month(december)),
            "audit_events_y2027m01"
        );
    }

    #[test]
    fn a_month_starts_in_utc_whatever_the_offset() {
        // 2027-01-01 01:00 in +02:00 is still December 31 in UTC.
        let at = OffsetDateTime::from_unix_timestamp(1_798_761_600 - 3600)
            .unwrap()
            .to_offset(UtcOffset::from_hms(2, 0, 0).unwrap());
        assert_eq!(month_start(at).month(), Month::December);
    }
}
