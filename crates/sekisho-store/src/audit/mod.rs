//! The audit store (plan 6; D357, D358, D359): append-only tables, monthly
//! partitions and a writer for the gateway path's records.
//!
//! Two ways a record gets in, and the difference matters:
//!
//! - [`record`] writes inside the caller's transaction: an admin change or an
//!   account event commits, or is rolled back, with the change itself
//!   (D358). It never goes through the queue.
//! - [`AuditWriter`] takes the records of the hooks, which have no
//!   transaction to share and must not wait for the database: a bounded
//!   queue, batches, retries for 30 s, and a count of what was lost, itself
//!   recorded once the database is back. MCP tool calls and agent calls
//!   ([`ToolCall`]) go through it too.
//!
//! [`query`] reads them back, a page at a time.
//!
//! Nothing here updates or deletes a row of these tables. They refuse it
//! (migration 0026), and [`Store::apply_retention`](crate::Store::apply_retention)
//! drops whole monthly partitions once their class's days are over.

mod backfill;
mod calls;
pub mod change;
mod partitions;
pub mod query;
mod retention;
mod writer;

use sekisho_core::audit::{AuditEvent, USER_AGENT_MAX, cut};
use sekisho_core::semconv::SCHEMA_VERSION;
use serde_json::Value;
use sqlx::{PgConnection, Postgres, QueryBuilder};
use time::OffsetDateTime;
use uuid::Uuid;

pub use calls::{CallKind, ToolCall, mcp_outcome};
pub use retention::RetentionReport;
pub use writer::{AuditWriter, QUEUE_CAPACITY, WriterOptions};

use crate::Result;

/// The largest `details`, as JSON text. The column holds 8 KiB, which JSON
/// text of about half the size stays under.
const DETAILS_MAX_BYTES: usize = 4096;

/// The largest `before` or `after`, as JSON text. The records of [`change`]
/// cut their lists and stay below it.
const STATE_MAX_BYTES: usize = 16_384;

/// How many rows [`record_many`] puts in one statement.
const RECORDS_AT_ONCE: usize = 500;

/// What goes into one row of `audit_events`: an event, and how many identical
/// ones it stands for (D359).
pub(crate) struct Row<'a> {
    /// Made here, not by the database, so that a batch written twice (a try
    /// that timed out after the server had committed it) leaves one row.
    pub id: Uuid,
    pub event: &'a AuditEvent,
    pub count: i32,
    pub first_seen: OffsetDateTime,
    pub last_seen: OffsetDateTime,
}

impl<'a> Row<'a> {
    pub fn single_with_id(id: Uuid, event: &'a AuditEvent) -> Self {
        Self {
            id,
            event,
            count: 1,
            first_seen: event.occurred_at,
            last_seen: event.occurred_at,
        }
    }
}

/// Writes `event` on `conn`, inside whatever transaction it is in, and
/// returns its ID. A rolled-back transaction leaves no record.
pub async fn record(conn: &mut PgConnection, event: &AuditEvent) -> Result<Uuid> {
    let id = Uuid::now_v7();
    record_with_id(conn, id, event).await?;
    Ok(id)
}

/// [`record`]s many events, for a change that ends many sessions or
/// connections, [`RECORDS_AT_ONCE`] to a statement.
pub async fn record_many(conn: &mut PgConnection, events: &[AuditEvent]) -> Result<()> {
    for events in events.chunks(RECORDS_AT_ONCE) {
        let rows: Vec<Row<'_>> = events
            .iter()
            .map(|event| Row::single_with_id(Uuid::now_v7(), event))
            .collect();
        insert_rows(conn, &rows).await?;
    }
    Ok(())
}

/// [`record`] under an ID the caller chose. A record already there under the
/// same ID (and time) is left as it is, so a write that is tried again
/// leaves one row.
pub async fn record_with_id(conn: &mut PgConnection, id: Uuid, event: &AuditEvent) -> Result<()> {
    insert_rows(conn, &[Row::single_with_id(id, event)]).await
}

/// One row standing for `count` identical events, as the writer writes a
/// collapsed refusal. For tests of the writer's retries.
#[doc(hidden)]
pub async fn record_collapsed_with_id(
    conn: &mut PgConnection,
    id: Uuid,
    event: &AuditEvent,
    count: i32,
    first_seen: OffsetDateTime,
    last_seen: OffsetDateTime,
) -> Result<()> {
    let row = Row {
        id,
        event,
        count,
        first_seen,
        last_seen,
    };
    insert_rows(conn, &[row]).await
}

/// One multi-row insert into `audit_events`. At most a few thousand rows:
/// PostgreSQL takes 65,535 parameters in one statement and a row uses 32.
/// A row whose ID and time are already there is skipped.
pub(crate) async fn insert_rows(conn: &mut PgConnection, rows: &[Row<'_>]) -> Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let mut query = QueryBuilder::<Postgres>::new(
        "insert into audit_events (id, occurred_at, schema_version, event, outcome, reason, \
         actor_kind, actor_id, actor_name, on_behalf_of_id, on_behalf_of_name, \
         credential_kind, credential_id, environment_id, environment_name, client_address, \
         user_agent, tool_name, tool_version, tool_session, request_id, trace_id, route, \
         target_kind, target_id, target_name, before, after, details, count, first_seen, \
         last_seen) ",
    );
    query.push_values(rows, |mut b, row| {
        let e = row.event;
        let actor = &e.actor;
        b.push_bind(row.id)
            .push_bind(e.occurred_at)
            .push_bind(i16::try_from(SCHEMA_VERSION).unwrap_or(i16::MAX))
            .push_bind(e.name)
            .push_bind(e.outcome.as_str())
            .push_bind(e.reason)
            .push_bind(actor.kind.as_str())
            .push_bind(actor.id)
            .push_bind(actor.name.as_deref())
            .push_bind(actor.on_behalf_of.as_ref().map(|(id, _)| *id))
            .push_bind(actor.on_behalf_of.as_ref().map(|(_, name)| name.as_str()))
            .push_bind(e.credential.as_ref().map(|c| c.kind.as_str()))
            .push_bind(e.credential.as_ref().map(|c| c.id.as_str()))
            .push_bind(e.environment.as_ref().map(|env| env.id))
            .push_bind(e.environment.as_ref().map(|env| env.name.as_str()))
            .push_bind(e.client_address.map(|a| a.to_string()))
            .push_unseparated("::inet")
            // Cut again: the field is public, and a longer value would break the
            // table's check and, in a change's transaction, abort it.
            .push_bind(e.user_agent.as_deref().map(|ua| cut(ua, USER_AGENT_MAX)))
            .push_bind(e.tool.as_ref().map(|t| t.name.as_str()))
            .push_bind(e.tool.as_ref().and_then(|t| t.version.as_deref()))
            .push_bind(e.tool.as_ref().and_then(|t| t.session.as_deref()))
            .push_bind(e.request_id.as_deref())
            .push_bind(e.trace_id.as_deref())
            .push_bind(e.route)
            .push_bind(e.target.as_ref().map(|t| t.kind))
            .push_bind(e.target.as_ref().and_then(|t| t.id.as_deref()))
            .push_bind(e.target.as_ref().and_then(|t| t.name.as_deref()))
            .push_bind(e.before.as_ref().map(state))
            .push_unseparated("::jsonb")
            .push_bind(e.after.as_ref().map(state))
            .push_unseparated("::jsonb")
            .push_bind(details(e))
            .push_unseparated("::jsonb")
            .push_bind(row.count)
            .push_bind(row.first_seen)
            .push_bind(row.last_seen);
    });
    query.push(" on conflict (occurred_at, id) do nothing");
    query.build().execute(&mut *conn).await?;
    Ok(())
}

/// A `before` or `after` as JSON text, or a note that it was too big.
fn state(state: &Value) -> String {
    let text = state.to_string();
    if text.len() <= STATE_MAX_BYTES {
        return text;
    }
    serde_json::json!({ "dropped": true, "bytes": text.len() }).to_string()
}

/// `details` as JSON text, or a note that it was too big: a record is never
/// refused, and then lost, for one field.
fn details(event: &AuditEvent) -> String {
    let text = event.details.to_string();
    if text.len() <= DETAILS_MAX_BYTES {
        return text;
    }
    serde_json::json!({ "details_dropped": true, "bytes": text.len() }).to_string()
}
