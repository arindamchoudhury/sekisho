//! Reading the audit records a test made, straight from the database.

use serde_json::Value;
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};
use uuid::Uuid;

/// One row of `audit_events`, as much of it as tests look at.
#[derive(Debug, Clone)]
pub struct AuditRow {
    pub event: String,
    pub reason: Option<String>,
    pub outcome: String,
    pub actor_kind: String,
    pub actor_id: Option<Uuid>,
    pub actor_name: Option<String>,
    pub on_behalf_of_id: Option<Uuid>,
    pub credential_kind: Option<String>,
    pub credential_id: Option<String>,
    pub environment_name: Option<String>,
    pub target_kind: Option<String>,
    pub target_id: Option<String>,
    pub target_name: Option<String>,
    pub client_address: Option<String>,
    pub request_id: Option<String>,
    pub route: Option<String>,
    /// The target's state before and after a change.
    pub before: Option<Value>,
    pub after: Option<Value>,
    /// The `details` object, as JSON text.
    pub details: String,
    pub count: i32,
    /// The whole row as JSON text, for asserting that a secret is nowhere in it.
    pub text: String,
}

impl AuditRow {
    /// The `details` object.
    pub fn detail(&self) -> Value {
        serde_json::from_str(&self.details).expect("details are JSON")
    }
}

/// Every audit record, oldest first. Flush the writer before asking.
pub async fn rows(pool: &PgPool) -> Vec<AuditRow> {
    let rows = sqlx::query(
        "select event, reason, outcome, actor_kind, actor_id, actor_name, on_behalf_of_id, \
         credential_kind, credential_id, environment_name, target_kind, target_id, target_name, \
         host(client_address) as client_address, \
         request_id, route, before::text as before, after::text as after, \
         details::text as details, count, row_to_json(a)::text as text \
         from audit_events a order by occurred_at, id",
    )
    .fetch_all(pool)
    .await
    .expect("read the audit records");
    rows.iter()
        .map(|row| AuditRow {
            event: row.get("event"),
            reason: row.get("reason"),
            outcome: row.get("outcome"),
            actor_kind: row.get("actor_kind"),
            actor_id: row.get("actor_id"),
            actor_name: row.get("actor_name"),
            on_behalf_of_id: row.get("on_behalf_of_id"),
            credential_kind: row.get("credential_kind"),
            credential_id: row.get("credential_id"),
            environment_name: row.get("environment_name"),
            target_kind: row.get("target_kind"),
            target_id: row.get("target_id"),
            target_name: row.get("target_name"),
            client_address: row.get("client_address"),
            request_id: row.get("request_id"),
            route: row.get("route"),
            before: state(row, "before"),
            after: state(row, "after"),
            details: row.get("details"),
            count: row.get("count"),
            text: row.get("text"),
        })
        .collect()
}

fn state(row: &PgRow, column: &str) -> Option<Value> {
    let text: Option<String> = row.get(column);
    text.map(|text| serde_json::from_str(&text).expect("a state is JSON"))
}

/// The records of one event, oldest first.
pub async fn of(pool: &PgPool, event: &str) -> Vec<AuditRow> {
    let mut rows = rows(pool).await;
    rows.retain(|row| row.event == event);
    rows
}

/// [`rows`], but for those of the sessions a test itself opens and ends.
pub async fn rows_but_sessions(pool: &PgPool) -> Vec<AuditRow> {
    let mut rows = rows(pool).await;
    rows.retain(|row| !row.event.starts_with("session."));
    rows
}

/// The starts of the names of the events that record a change: to a person, a
/// group, a key, an agent, a grant, a budget, how people sign in, a provider,
/// a model, an environment, a catalog, a webhook or a setting.
const CHANGES: &[&str] = &[
    "user.",
    "group.",
    "local_account.",
    "key.",
    "audit_key.",
    "agent.",
    "agent_access.",
    "agent_key.",
    "agent_budget.",
    "tool_grant.",
    "tool.",
    "budget.",
    "connector.",
    "signing_key.",
    "provider.",
    "model.",
    "environment.",
    "catalog_source.",
    "catalog.",
    "registry_credential.",
    "package_registry.",
    "setting.",
    "mcp_settings.",
    "mcp_client.",
    "agent_credential.",
    "git_mode.",
    "webhook.",
];

/// [`rows_but_sessions`], but for those of what a test sets up: what the calls
/// it then makes recorded.
pub async fn rows_but_changes(pool: &PgPool) -> Vec<AuditRow> {
    let mut rows = rows_but_sessions(pool).await;
    rows.retain(|row| {
        // The one `agent.` event that records a call and not a change.
        row.event == "agent.call_ended" || !CHANGES.iter().any(|c| row.event.starts_with(c))
    });
    rows
}

/// One row of `tool_calls`: an MCP tool call or an agent call.
#[derive(Debug, Clone)]
pub struct CallRow {
    pub kind: String,
    pub request_id: Option<String>,
    pub parent_request_id: Option<String>,
    pub trace_id: Option<String>,
    pub actor_kind: String,
    pub actor_id: Option<Uuid>,
    pub on_behalf_of_id: Option<Uuid>,
    pub credential_kind: Option<String>,
    pub credential_id: Option<String>,
    pub environment_name: String,
    pub target_kind: Option<String>,
    pub target_id: Option<String>,
    pub target_name: Option<String>,
    pub mcp_method: Option<String>,
    pub a2a_method: Option<String>,
    pub mcp_tool: Option<String>,
    pub client_status: Option<i16>,
    pub upstream_status: Option<i16>,
    pub jsonrpc_code: Option<i64>,
    pub tool_error: bool,
    pub outcome: String,
    pub error_type: Option<String>,
    pub duration_ms: Option<i32>,
    pub a2a_task_id: Option<String>,
    pub grant_id: Option<Uuid>,
    pub definition_sha256: Option<Vec<u8>>,
    pub tool_name: Option<String>,
    pub user_agent: Option<String>,
    /// The whole row as JSON text, for asserting that an argument is nowhere
    /// in it.
    pub text: String,
}

/// Every record of a tool or agent call, oldest first. Flush the writer
/// before asking.
pub async fn calls(pool: &PgPool) -> Vec<CallRow> {
    let rows = sqlx::query(
        "select c.*, row_to_json(c)::text as text from tool_calls c order by occurred_at, id",
    )
    .fetch_all(pool)
    .await
    .expect("read the call records");
    rows.iter()
        .map(|row| CallRow {
            kind: row.get("kind"),
            request_id: row.get("request_id"),
            parent_request_id: row.get("parent_request_id"),
            trace_id: row.get("trace_id"),
            actor_kind: row.get("actor_kind"),
            actor_id: row.get("actor_id"),
            on_behalf_of_id: row.get("on_behalf_of_id"),
            credential_kind: row.get("credential_kind"),
            credential_id: row.get("credential_id"),
            environment_name: row.get("environment_name"),
            target_kind: row.get("target_kind"),
            target_id: row.get("target_id"),
            target_name: row.get("target_name"),
            mcp_method: row.get("mcp_method"),
            a2a_method: row.get("a2a_method"),
            mcp_tool: row.get("mcp_tool"),
            client_status: row.get("client_status"),
            upstream_status: row.get("upstream_status"),
            jsonrpc_code: row.get("jsonrpc_code"),
            tool_error: row.get("tool_error"),
            outcome: row.get("outcome"),
            error_type: row.get("error_type"),
            duration_ms: row.get("duration_ms"),
            a2a_task_id: row.get("a2a_task_id"),
            grant_id: row.get("grant_id"),
            definition_sha256: row.get("definition_sha256"),
            tool_name: row.get("tool_name"),
            user_agent: row.get("user_agent"),
            text: row.get("text"),
        })
        .collect()
}
