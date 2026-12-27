//! Reading the audit records back (D360, D361): a browse, a pull, an export
//! and one request's records.
//!
//! **Pages, never a cursor of the database's.** Each read is one page by
//! `(time, id)`, so no connection or transaction waits for a client. Each
//! takes a permit of [`Store`]'s `audit_reads` while its queries run, also
//! when the caller has gone: a quarter of the pool, so readers leave the rest
//! to the hooks.
//!
//! **A browse goes by when a thing happened, a pull by when its row was
//! written.** A row can be written a day after it happened, so a reader that
//! wants each row once pulls by `recorded_at`.
//!
//! **The watermark.** `recorded_at` is the time of the INSERT, and a row is
//! seen only at the commit: a model call's waits in between for its budgets.
//! So a pull serves nothing at or past the start of the oldest transaction
//! that is writing to these tables ([`Store::audit_watermark`]). A writer
//! holds the table's lock until its rows are seen, began before anything it
//! recorded, and one that comes later records later. Where a writer's start
//! can't be read, nothing is served.
//!
//! **Who reads.** [`AuditReader`] is on every query, and a record that only
//! targets a person loses here, not in the caller, what it says of whoever
//! acted ([`HIDDEN_FROM_TARGET`], D376).

use std::cmp::Reverse;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sekisho_core::audit::Outcome;
use sekisho_core::coding_tool::ToolName;
use serde_json::Value;
use sqlx::pool::PoolConnection;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Postgres, QueryBuilder, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{Result, Store};

/// How far behind the database's clock a pull stays, beside the writers it
/// waits for: a margin for a clock that is set back.
pub const AUDIT_DELAY: Duration = Duration::from_secs(5);

/// The most records of each kind [`Store::audit_of_request`] gives.
pub const REQUEST_RECORDS_MAX: usize = 1000;

/// How often the warning that a pull is held back is written.
const HELD_BACK_WARNING_EVERY: Duration = Duration::from_secs(60);

/// How far the audit can be read without missing a row. `$1` is the delay.
///
/// `clock` is read first, then the locks: a writer that comes after it
/// records later than `settled`. `xact_start` is null for another role's
/// session, where the reader may not see it, and a prepared transaction has no
/// session at all: both count as a writer that began before everything.
const WATERMARK: &str = "\
    with clock as materialized (select clock_timestamp() as now), \
    writers as ( \
        select coalesce(a.xact_start, '-infinity') as since \
        from pg_locks l left join pg_stat_activity a on a.pid = l.pid \
        where l.locktype = 'relation' and l.granted and l.mode = 'RowExclusiveLock' \
          and l.database = (select oid from pg_database where datname = current_database()) \
          and l.relation in ('audit_events'::regclass, 'tool_calls'::regclass, \
              'model_calls'::regclass)), \
    mark as ( \
        select clock.now - $1 as settled, \
            least(clock.now - $1, (select min(since) from writers)) as served \
        from clock) \
    select settled, case when isfinite(served) then served end as served from mark";

/// What kind of call a record is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecordKind {
    Model,
    Mcp,
    Agent,
}

impl RecordKind {
    pub const ALL: [Self; 3] = [Self::Model, Self::Mcp, Self::Agent];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::Mcp => "mcp",
            Self::Agent => "agent",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == text)
    }
}

/// Which records are read: the events, or the calls, of one kind or of all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditSource {
    Events,
    Calls(Option<RecordKind>),
}

impl AuditSource {
    fn tables(self) -> &'static [Table] {
        match self {
            Self::Events => &[Table::Events],
            Self::Calls(None) => &[Table::ToolCalls, Table::ModelCalls],
            Self::Calls(Some(RecordKind::Model)) => &[Table::ModelCalls],
            Self::Calls(Some(RecordKind::Mcp | RecordKind::Agent)) => &[Table::ToolCalls],
        }
    }

    /// The columns a record of the source can have, in one order: of the
    /// calls those of every kind, whichever is read.
    pub fn columns(self) -> Vec<&'static str> {
        let tables: &[Table] = match self {
            Self::Events => &[Table::Events],
            Self::Calls(_) => &[Table::ToolCalls, Table::ModelCalls],
        };
        let mut names = Vec::new();
        for column in tables.iter().flat_map(|table| table.columns()) {
            if !names.contains(&column.name) {
                names.push(column.name);
            }
        }
        names
    }
}

/// An environment, by its ID or by its name as the record has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnvironmentFilter {
    Id(Uuid),
    Name(String),
}

/// One event, or all whose name starts with a prefix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventFilter {
    Name(String),
    Prefix(String),
}

/// What a record must match, all of it. A filter for something a table
/// doesn't record matches none of its rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditFilter {
    pub actor: Option<Uuid>,
    pub on_behalf_of: Option<Uuid>,
    pub environment: Option<EnvironmentFilter>,
    /// The ID of the credential used: a key's, an audit key's, a session's or a
    /// token's.
    pub credential: Option<String>,
    pub request_id: Option<String>,
    pub coding_tool: Option<ToolName>,
    pub event: Option<EventFilter>,
    pub reason: Option<String>,
    /// The environment key or audit key a change is about, not the one a call
    /// used.
    pub key: Option<String>,
    pub outcome: Option<Outcome>,
    /// The target's kind and ID.
    pub target: Option<(String, String)>,
    /// The MCP tool called.
    pub tool: Option<String>,
    pub model: Option<String>,
}

/// Whose records are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditReader {
    /// An admin's, an auditor's or an audit key's.
    Everything,
    /// Those a person made, those made for them, and the events about them.
    Person(Uuid),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditQuery {
    pub source: AuditSource,
    pub filter: AuditFilter,
    pub reader: AuditReader,
}

/// Where a page ended: the last record's time, by the order read, and ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuditPosition {
    pub at: OffsetDateTime,
    pub id: Uuid,
}

/// How far the audit can be read ([`Store::audit_watermark`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Watermark {
    /// The database's time less the delay.
    pub settled: OffsetDateTime,
    /// Every row recorded before this is there to read. `None` when that
    /// can't be told, so nothing may be served.
    pub served: Option<OffsetDateTime>,
}

/// One column's value.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Null,
    Text(String),
    Int(i64),
    Bool(bool),
    Time(OffsetDateTime),
    Bytes(Vec<u8>),
    Json(Value),
}

/// One row, as it is recorded, but for what its reader may not see.
#[derive(Clone, Debug, PartialEq)]
pub struct AuditRecord {
    pub id: Uuid,
    pub occurred_at: OffsetDateTime,
    pub recorded_at: OffsetDateTime,
    /// `None` for an event.
    pub kind: Option<RecordKind>,
    columns: &'static [Column],
    cells: Vec<Cell>,
}

impl AuditRecord {
    /// The value of `column`; null for one this kind of record hasn't got.
    pub fn cell(&self, column: &str) -> &Cell {
        self.columns
            .iter()
            .position(|c| c.name == column)
            .and_then(|at| self.cells.get(at))
            .unwrap_or(&Cell::Null)
    }
}

/// The records of one request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RequestRecords {
    pub calls: Vec<AuditRecord>,
    pub events: Vec<AuditRecord>,
}

/// What of a record about a person is about whoever acted (D376): left out
/// for the person who is only its target.
pub const HIDDEN_FROM_TARGET: [&str; 9] = [
    "client_address",
    "user_agent",
    "credential_kind",
    "credential_id",
    "tool_name",
    "tool_version",
    "tool_session",
    "request_id",
    "trace_id",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Read {
    Text,
    Uuid,
    Int2,
    Int4,
    Int8,
    Bool,
    Time,
    Bytes,
    Json,
    /// An address, without its mask.
    Address,
}

/// A column and how it is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Column {
    name: &'static str,
    read: Read,
}

const fn column(name: &'static str, read: Read) -> Column {
    Column { name, read }
}

const EVENT_COLUMNS: &[Column] = &[
    column("id", Read::Uuid),
    column("occurred_at", Read::Time),
    column("recorded_at", Read::Time),
    column("event", Read::Text),
    column("outcome", Read::Text),
    column("reason", Read::Text),
    column("actor_kind", Read::Text),
    column("actor_id", Read::Uuid),
    column("actor_name", Read::Text),
    column("on_behalf_of_id", Read::Uuid),
    column("on_behalf_of_name", Read::Text),
    column("credential_kind", Read::Text),
    column("credential_id", Read::Text),
    column("environment_id", Read::Uuid),
    column("environment_name", Read::Text),
    column("client_address", Read::Address),
    column("user_agent", Read::Text),
    column("tool_name", Read::Text),
    column("tool_version", Read::Text),
    column("tool_session", Read::Text),
    column("request_id", Read::Text),
    column("trace_id", Read::Text),
    column("route", Read::Text),
    column("target_kind", Read::Text),
    column("target_id", Read::Text),
    column("target_name", Read::Text),
    column("before", Read::Json),
    column("after", Read::Json),
    column("details", Read::Json),
    column("count", Read::Int4),
    column("first_seen", Read::Time),
    column("last_seen", Read::Time),
];

const TOOL_CALL_COLUMNS: &[Column] = &[
    column("id", Read::Uuid),
    column("occurred_at", Read::Time),
    column("recorded_at", Read::Time),
    column("kind", Read::Text),
    column("request_id", Read::Text),
    column("parent_request_id", Read::Text),
    column("actor_kind", Read::Text),
    column("actor_id", Read::Uuid),
    column("actor_name", Read::Text),
    column("on_behalf_of_id", Read::Uuid),
    column("on_behalf_of_name", Read::Text),
    column("credential_kind", Read::Text),
    column("credential_id", Read::Text),
    column("environment_id", Read::Uuid),
    column("environment_name", Read::Text),
    column("target_kind", Read::Text),
    column("target_id", Read::Text),
    column("target_name", Read::Text),
    column("mcp_method", Read::Text),
    column("a2a_method", Read::Text),
    column("mcp_tool", Read::Text),
    column("client_status", Read::Int2),
    column("upstream_status", Read::Int2),
    column("jsonrpc_code", Read::Int8),
    column("tool_error", Read::Bool),
    column("outcome", Read::Text),
    column("error_type", Read::Text),
    column("duration_ms", Read::Int4),
    column("a2a_task_id", Read::Text),
    column("grant_id", Read::Uuid),
    column("definition_sha256", Read::Bytes),
    column("tool_name", Read::Text),
    column("tool_version", Read::Text),
    column("tool_session", Read::Text),
    column("user_agent", Read::Text),
    column("trace_id", Read::Text),
];

const MODEL_CALL_COLUMNS: &[Column] = &[
    column("id", Read::Uuid),
    column("occurred_at", Read::Time),
    column("recorded_at", Read::Time),
    column("request_id", Read::Text),
    column("actor_kind", Read::Text),
    column("actor_id", Read::Uuid),
    column("actor_name", Read::Text),
    column("on_behalf_of_id", Read::Uuid),
    column("on_behalf_of_name", Read::Text),
    column("key_id", Read::Text),
    column("environment_id", Read::Uuid),
    column("environment_name", Read::Text),
    column("labels", Read::Json),
    column("provider", Read::Text),
    column("model", Read::Text),
    column("input_tokens", Read::Int8),
    column("output_tokens", Read::Int8),
    column("cache_read_tokens", Read::Int8),
    column("cache_write_tokens", Read::Int8),
    column("cost_input", Read::Int8),
    column("cost_output", Read::Int8),
    column("cost_cache_read", Read::Int8),
    column("cost_cache_write", Read::Int8),
    column("cost_total", Read::Int8),
    column("priced_by", Read::Text),
    column("estimated", Read::Bool),
    column("status", Read::Int2),
    column("tool_name", Read::Text),
    column("tool_version", Read::Text),
    column("tool_session", Read::Text),
    column("user_agent", Read::Text),
    column("trace_id", Read::Text),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Table {
    Events,
    ToolCalls,
    ModelCalls,
}

impl Table {
    fn name(self) -> &'static str {
        match self {
            Self::Events => "audit_events",
            Self::ToolCalls => "tool_calls",
            Self::ModelCalls => "model_calls",
        }
    }

    fn columns(self) -> &'static [Column] {
        match self {
            Self::Events => EVENT_COLUMNS,
            Self::ToolCalls => TOOL_CALL_COLUMNS,
            Self::ModelCalls => MODEL_CALL_COLUMNS,
        }
    }

    /// Where the ID of the credential used is.
    fn credential(self) -> &'static str {
        match self {
            Self::Events | Self::ToolCalls => "credential_id",
            Self::ModelCalls => "key_id",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    /// When it happened, newest first.
    Occurred,
    /// When it was recorded, oldest first.
    Recorded,
}

/// The part of the order that is read. `from` and `to` are of the order's
/// time; `from` is included, `to` isn't.
struct Bounds {
    order: Order,
    from: Option<OffsetDateTime>,
    to: Option<OffsetDateTime>,
    after: Option<AuditPosition>,
    limit: usize,
}

/// When the last warning was written. The store's own, so that each process
/// writes one a minute.
#[derive(Debug, Default)]
pub(crate) struct HeldBack(Mutex<Option<Instant>>);

impl HeldBack {
    fn warn(&self) {
        let mut last = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|at| at.elapsed() < HELD_BACK_WARNING_EVERY) {
            return;
        }
        *last = Some(Instant::now());
        tracing::warn!(
            action = "audit.pull_held_back",
            "a transaction is writing to the audit tables and when it began can't be read: \
             pulls and exports of the audit wait for its end"
        );
    }
}

impl Store {
    /// Runs `read` with a place among the audit's reads and a connection, on a
    /// task the caller can't cancel. PostgreSQL goes on with a query whose
    /// caller has gone, and the connection stays taken until it ends: so the
    /// place must too, or callers that hang up could take the whole pool.
    async fn audit_read<T, F, Fut>(&self, read: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(PoolConnection<Postgres>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T>> + Send + 'static,
    {
        // Waited for here, so that a caller who leaves the queue is out of it.
        let room = Arc::clone(&self.audit_reads).acquire_owned().await.ok();
        let pool = self.pool.clone();
        let task = tokio::spawn(async move {
            let _room = room;
            read(pool.acquire().await?).await
        });
        match task.await {
            Ok(result) => result,
            Err(failed) => match failed.try_into_panic() {
                Ok(panic) => std::panic::resume_unwind(panic),
                // The runtime is shutting down.
                Err(_) => Err(sqlx::Error::WorkerCrashed.into()),
            },
        }
    }

    /// One page of a browse: what happened from `from` until before `to`,
    /// newest first, after the position `after`.
    pub async fn browse_audit(
        &self,
        query: &AuditQuery,
        from: OffsetDateTime,
        to: OffsetDateTime,
        after: Option<AuditPosition>,
        limit: usize,
    ) -> Result<Vec<AuditRecord>> {
        let bounds = Bounds {
            order: Order::Occurred,
            from: Some(from),
            to: Some(to),
            after,
            limit,
        };
        let query = query.clone();
        self.audit_read(async move |mut conn| read(&mut conn, &query, &bounds).await)
            .await
    }

    /// One page of a pull: what was recorded after the position `after`,
    /// oldest first. A page that isn't full says only that there is no more
    /// for now. To start at a time, its position has the nil ID.
    pub async fn pull_audit(
        &self,
        query: &AuditQuery,
        after: AuditPosition,
        limit: usize,
    ) -> Result<Vec<AuditRecord>> {
        let (query, delay) = (query.clone(), self.audit_delay);
        // One connection and no transaction: the page is read by a statement
        // that starts after the watermark's and so sees what was committed.
        let page = self
            .audit_read(async move |mut conn| {
                let Some(served) = watermark(&mut conn, delay).await?.served else {
                    return Ok(None);
                };
                let bounds = Bounds {
                    order: Order::Recorded,
                    from: None,
                    to: Some(served),
                    after: Some(after),
                    limit,
                };
                read(&mut conn, &query, &bounds).await.map(Some)
            })
            .await?;
        Ok(page.unwrap_or_else(|| {
            self.audit_held_back.warn();
            Vec::new()
        }))
    }

    /// One page of an export: a pull's, of what was recorded before `to`,
    /// once [`audit_watermark`](Self::audit_watermark) has passed `to`.
    pub async fn export_audit(
        &self,
        query: &AuditQuery,
        after: AuditPosition,
        to: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<AuditRecord>> {
        let bounds = Bounds {
            order: Order::Recorded,
            from: None,
            to: Some(to),
            after: Some(after),
            limit,
        };
        let query = query.clone();
        self.audit_read(async move |mut conn| read(&mut conn, &query, &bounds).await)
            .await
    }

    /// How far the audit can be read by `recorded_at` without missing a row
    /// that a running transaction hasn't committed yet.
    pub async fn audit_watermark(&self) -> Result<Watermark> {
        let delay = self.audit_delay;
        let mark = self
            .audit_read(async move |mut conn| watermark(&mut conn, delay).await)
            .await?;
        if mark.served.is_none() {
            self.audit_held_back.warn();
        }
        Ok(mark)
    }

    /// What one request left, oldest first: its calls, those made for it
    /// (D373), and its events.
    pub async fn audit_of_request(
        &self,
        request_id: &str,
        reader: AuditReader,
    ) -> Result<RequestRecords> {
        let id = request_id.to_owned();
        self.audit_read(async move |mut conn| {
            let events = of_request(&mut conn, Table::Events, &id, reader).await?;
            let mut calls = of_request(&mut conn, Table::ToolCalls, &id, reader).await?;
            calls.extend(of_request(&mut conn, Table::ModelCalls, &id, reader).await?);
            calls.sort_by_key(|record| (record.occurred_at, record.id));
            calls.truncate(REQUEST_RECORDS_MAX);
            Ok(RequestRecords { calls, events })
        })
        .await
    }
}

async fn watermark(conn: &mut PgConnection, delay: Duration) -> Result<Watermark> {
    let mark = watermark_once(conn, delay).await?;
    if mark.served.is_some() {
        return Ok(mark);
    }
    // `pg_locks` and `pg_stat_activity` aren't read at one instant: a session
    // that began to write in between has a lock and no start yet. One that
    // really can't be read is so twice.
    watermark_once(conn, delay).await
}

async fn watermark_once(conn: &mut PgConnection, delay: Duration) -> Result<Watermark> {
    let row = sqlx::query(WATERMARK)
        .bind(delay)
        .fetch_one(&mut *conn)
        .await?;
    Ok(Watermark {
        settled: row.try_get("settled")?,
        served: row.try_get("served")?,
    })
}

/// One page, from every table the query reads: each gives a whole page, and
/// the first of all of them are kept.
async fn read(
    conn: &mut PgConnection,
    query: &AuditQuery,
    bounds: &Bounds,
) -> Result<Vec<AuditRecord>> {
    let mut records = Vec::new();
    let tables = query.source.tables();
    for table in tables {
        records.extend(page(conn, *table, query, bounds).await?);
    }
    if tables.len() > 1 {
        // By time and then ID, as PostgreSQL orders them.
        match bounds.order {
            Order::Occurred => records.sort_by_key(|r| Reverse((r.occurred_at, r.id))),
            Order::Recorded => records.sort_by_key(|r| (r.recorded_at, r.id)),
        }
        records.truncate(bounds.limit);
    }
    Ok(records)
}

async fn page(
    conn: &mut PgConnection,
    table: Table,
    query: &AuditQuery,
    bounds: &Bounds,
) -> Result<Vec<AuditRecord>> {
    let mut sql = select(table);
    let (time, descending) = match bounds.order {
        Order::Occurred => ("occurred_at", true),
        Order::Recorded => ("recorded_at", false),
    };
    sql.push(" where true");
    if let Some(from) = bounds.from {
        sql.push(format_args!(" and {time} >= ")).push_bind(from);
    }
    if let Some(to) = bounds.to {
        sql.push(format_args!(" and {time} < ")).push_bind(to);
    }
    if let Some(after) = bounds.after {
        let past = if descending { '<' } else { '>' };
        sql.push(format_args!(" and ({time}, id) {past} ("))
            .push_bind(after.at)
            .push(", ")
            .push_bind(after.id)
            .push(")");
    }
    matching(&mut sql, table, &query.filter);
    if let AuditSource::Calls(Some(kind)) = query.source
        && table == Table::ToolCalls
    {
        sql.push(" and kind = ").push_bind(kind.as_str());
    }
    // What a target is not shown, a filter must not confirm.
    let AuditFilter {
        credential,
        request_id,
        coding_tool,
        ..
    } = &query.filter;
    let on_hidden = credential.is_some() || request_id.is_some() || coding_tool.is_some();
    readable(&mut sql, table, query.reader, on_hidden);
    let direction = if descending { "desc" } else { "asc" };
    sql.push(format_args!(
        " order by {time} {direction}, id {direction} limit "
    ))
    .push_bind(i64::try_from(bounds.limit).unwrap_or(i64::MAX));
    records(conn, sql, table, query.reader).await
}

async fn of_request(
    conn: &mut PgConnection,
    table: Table,
    request_id: &str,
    reader: AuditReader,
) -> Result<Vec<AuditRecord>> {
    let mut sql = select(table);
    sql.push(" where (request_id = ").push_bind(request_id);
    if table == Table::ToolCalls {
        sql.push(" or parent_request_id = ").push_bind(request_id);
    }
    sql.push(")");
    readable(&mut sql, table, reader, true);
    sql.push(" order by occurred_at, id limit ")
        .push_bind(i64::try_from(REQUEST_RECORDS_MAX).unwrap_or(i64::MAX));
    records(conn, sql, table, reader).await
}

fn select(table: Table) -> QueryBuilder<Postgres> {
    let mut sql = QueryBuilder::new("select ");
    for (n, column) in table.columns().iter().enumerate() {
        if n > 0 {
            sql.push(", ");
        }
        match column.read {
            Read::Address => sql.push(format_args!("host({0}) as {0}", column.name)),
            _ => sql.push(column.name),
        };
    }
    sql.push(" from ").push(table.name());
    sql
}

/// Adds the filter's conditions.
fn matching(sql: &mut QueryBuilder<Postgres>, table: Table, filter: &AuditFilter) {
    // Every field, so that one added later isn't passed over.
    let AuditFilter {
        actor,
        on_behalf_of,
        environment,
        credential,
        request_id,
        coding_tool,
        event,
        reason,
        key,
        outcome,
        target,
        tool,
        model,
    } = filter;
    if let Some(id) = actor {
        sql.push(" and actor_id = ").push_bind(*id);
    }
    if let Some(id) = on_behalf_of {
        sql.push(" and on_behalf_of_id = ").push_bind(*id);
    }
    match environment {
        Some(EnvironmentFilter::Id(id)) => {
            sql.push(" and environment_id = ").push_bind(*id);
        }
        Some(EnvironmentFilter::Name(name)) => {
            sql.push(" and environment_name = ").push_bind(name);
        }
        None => {}
    }
    if let Some(id) = credential {
        sql.push(format_args!(" and {} = ", table.credential()))
            .push_bind(id);
    }
    if let Some(id) = request_id {
        sql.push(" and request_id = ").push_bind(id);
    }
    if let Some(name) = coding_tool {
        sql.push(" and tool_name = ").push_bind(name.as_str());
    }
    let events = table == Table::Events;
    let calls = table == Table::ToolCalls;
    let absent = (!events && (event.is_some() || reason.is_some() || key.is_some()))
        || (table == Table::ModelCalls && (outcome.is_some() || target.is_some()))
        || (!calls && tool.is_some())
        || (table != Table::ModelCalls && model.is_some());
    if absent {
        sql.push(" and false");
        return;
    }
    match event {
        Some(EventFilter::Name(name)) => {
            sql.push(" and event = ").push_bind(name);
        }
        Some(EventFilter::Prefix(prefix)) => {
            sql.push(" and starts_with(event, ")
                .push_bind(prefix)
                .push(")");
        }
        None => {}
    }
    if let Some(reason) = reason {
        sql.push(" and reason = ").push_bind(reason);
    }
    if let Some(key) = key {
        // As the index has it.
        sql.push(" and details->>'key_id' = ").push_bind(key);
    }
    if let Some(outcome) = outcome {
        sql.push(" and outcome = ").push_bind(outcome.as_str());
    }
    if let Some((kind, id)) = target {
        sql.push(" and target_kind = ")
            .push_bind(kind)
            .push(" and target_id = ")
            .push_bind(id);
    }
    if let Some(tool) = tool {
        sql.push(" and mcp_tool = ").push_bind(tool);
    }
    if let Some(model) = model {
        sql.push(" and model = ").push_bind(model);
    }
}

/// Adds whose records are read. `own_only` leaves out those that are only
/// about the person.
fn readable(sql: &mut QueryBuilder<Postgres>, table: Table, reader: AuditReader, own_only: bool) {
    let AuditReader::Person(person) = reader else {
        return;
    };
    sql.push(" and (actor_id = ")
        .push_bind(person)
        .push(" or on_behalf_of_id = ")
        .push_bind(person);
    if table == Table::Events && !own_only {
        sql.push(" or (target_kind = 'person' and target_id = ")
            .push_bind(person.to_string())
            .push(")");
    }
    sql.push(")");
}

async fn records(
    conn: &mut PgConnection,
    mut sql: QueryBuilder<Postgres>,
    table: Table,
    reader: AuditReader,
) -> Result<Vec<AuditRecord>> {
    let rows = sql.build().fetch_all(conn).await?;
    rows.iter().map(|row| record(row, table, reader)).collect()
}

fn record(row: &PgRow, table: Table, reader: AuditReader) -> Result<AuditRecord> {
    let columns = table.columns();
    let mut cells = Vec::with_capacity(columns.len());
    for column in columns {
        cells.push(cell(row, column)?);
    }
    if let AuditReader::Person(person) = reader {
        let is = |column| -> Result<bool> {
            Ok(row.try_get::<Option<Uuid>, _>(column)? == Some(person))
        };
        if !is("actor_id")? && !is("on_behalf_of_id")? {
            for (column, cell) in columns.iter().zip(&mut cells) {
                if HIDDEN_FROM_TARGET.contains(&column.name) {
                    *cell = Cell::Null;
                }
            }
        }
    }
    let kind = match table {
        Table::Events => None,
        Table::ModelCalls => Some(RecordKind::Model),
        Table::ToolCalls => RecordKind::parse(row.try_get("kind")?),
    };
    Ok(AuditRecord {
        id: row.try_get("id")?,
        occurred_at: row.try_get("occurred_at")?,
        recorded_at: row.try_get("recorded_at")?,
        kind,
        columns,
        cells,
    })
}

fn cell(row: &PgRow, column: &Column) -> Result<Cell> {
    let name = column.name;
    let cell = match column.read {
        Read::Text | Read::Address => row.try_get::<Option<String>, _>(name)?.map(Cell::Text),
        Read::Uuid => row
            .try_get::<Option<Uuid>, _>(name)?
            .map(|id| Cell::Text(id.to_string())),
        Read::Int2 => row
            .try_get::<Option<i16>, _>(name)?
            .map(|n| Cell::Int(n.into())),
        Read::Int4 => row
            .try_get::<Option<i32>, _>(name)?
            .map(|n| Cell::Int(n.into())),
        Read::Int8 => row.try_get::<Option<i64>, _>(name)?.map(Cell::Int),
        Read::Bool => row.try_get::<Option<bool>, _>(name)?.map(Cell::Bool),
        Read::Time => row
            .try_get::<Option<OffsetDateTime>, _>(name)?
            .map(Cell::Time),
        Read::Bytes => row.try_get::<Option<Vec<u8>>, _>(name)?.map(Cell::Bytes),
        Read::Json => row.try_get::<Option<Value>, _>(name)?.map(Cell::Json),
    };
    Ok(cell.unwrap_or(Cell::Null))
}
