//! The records of MCP tool calls and agent calls (D106, D262, D365, D372,
//! D373): one row of `tool_calls` for each.
//!
//! None holds an argument, a result, a message or a header: a call's method,
//! its tool's name, its statuses and its IDs only.

use sekisho_core::audit::{
    Actor, Credential, EnvRef, ID_MAX, NAME_MAX, Outcome, Target, USER_AGENT_MAX,
};
use sekisho_core::coding_tool::ToolInfo;
use sekisho_core::semconv::SCHEMA_VERSION;
use sqlx::{PgConnection, Postgres, QueryBuilder};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallKind {
    /// A `tools/call` to an MCP server.
    Mcp,
    /// A call to an A2A agent, by its route or by an agent tool.
    Agent,
}

impl CallKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mcp => "mcp",
            Self::Agent => "agent",
        }
    }
}

/// One MCP tool call or agent call.
///
/// An MCP call is written when it ends, so its row has everything. An agent
/// call is written as it is let through (D106), with no status and the
/// outcome `unknown`: how it ended is the event `agent.call_ended` under the
/// same request ID.
#[derive(Clone, Debug)]
pub struct ToolCall {
    pub kind: CallKind,
    /// Sekisho's own, never the client's.
    pub request_id: Option<String>,
    /// For an agent call made for an MCP tool call: that call's request ID.
    pub parent_request_id: Option<String>,
    pub trace_id: Option<String>,
    pub occurred_at: OffsetDateTime,
    pub actor: Actor,
    pub credential: Option<Credential>,
    pub environment: EnvRef,
    /// The catalog entry called: the server or the agent.
    pub entry: Target,
    /// The MCP or A2A method.
    pub method: String,
    /// The MCP tool called, by its server's own name for it.
    pub tool_name: Option<String>,
    /// What the client was told.
    pub client_status: Option<u16>,
    /// What the server said, which the client may never see (D262).
    pub upstream_status: Option<u16>,
    /// The server's own JSON-RPC error.
    pub jsonrpc_code: Option<i64>,
    /// The server's result said `isError`.
    pub tool_error: bool,
    pub outcome: Outcome,
    pub error_type: Option<String>,
    pub duration_ms: Option<u32>,
    pub a2a_task_id: Option<String>,
    /// The grant an agent called with, and the definition it was approved
    /// for; for a tool in the read-only default, its definition alone.
    pub grant_id: Option<Uuid>,
    pub definition_sha256: Option<[u8; 32]>,
    /// The coding tool that called.
    pub tool: ToolInfo,
    pub user_agent: Option<String>,
}

/// A tool call's outcome and `error.type`, by OpenTelemetry's MCP rule
/// (D365): the JSON-RPC error's code, else the server's HTTP status when it is
/// 400 or more, else `tool_error` when the result said `isError`.
///
/// Only for a call that got a complete answer: one that didn't is
/// [`Outcome::Unknown`] whatever its status says (D373).
pub fn mcp_outcome(
    upstream_status: Option<u16>,
    jsonrpc_code: Option<i64>,
    tool_error: bool,
) -> (Outcome, Option<String>) {
    let error_type = match (jsonrpc_code, upstream_status) {
        (Some(code), _) => Some(code.to_string()),
        (None, Some(status)) if status >= 400 => Some(status.to_string()),
        _ if tool_error => Some("tool_error".to_owned()),
        _ => None,
    };
    let outcome = if error_type.is_some() {
        Outcome::Failure
    } else {
        Outcome::Success
    };
    (outcome, error_type)
}

fn status(value: Option<u16>) -> Option<i16> {
    value.and_then(|status| i16::try_from(status).ok())
}

/// What a client chose, as a column takes it: at most `max` characters, and
/// no control characters, since PostgreSQL refuses a NUL in a text. A record
/// is never refused, and then lost, for one odd name.
fn kept(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect()
}

/// One multi-row insert into `tool_calls`, 36 parameters a row. A row whose
/// ID and time are already there is skipped.
pub(super) async fn insert_calls(
    conn: &mut PgConnection,
    calls: &[(Uuid, &ToolCall)],
) -> Result<()> {
    if calls.is_empty() {
        return Ok(());
    }
    let mut query = QueryBuilder::<Postgres>::new(
        "insert into tool_calls (id, occurred_at, schema_version, kind, request_id, \
         parent_request_id, actor_kind, actor_id, actor_name, on_behalf_of_id, \
         on_behalf_of_name, credential_kind, credential_id, environment_id, environment_name, \
         target_kind, target_id, target_name, mcp_method, a2a_method, mcp_tool, client_status, \
         upstream_status, jsonrpc_code, tool_error, outcome, error_type, duration_ms, \
         a2a_task_id, grant_id, definition_sha256, tool_name, tool_version, tool_session, \
         user_agent, trace_id) ",
    );
    query.push_values(calls, |mut b, (id, call)| {
        let actor = &call.actor;
        let method = kept(&call.method, NAME_MAX);
        let (mcp_method, a2a_method) = match call.kind {
            CallKind::Mcp => (Some(method), None),
            CallKind::Agent => (None, Some(method)),
        };
        b.push_bind(*id)
            .push_bind(call.occurred_at)
            .push_bind(i16::try_from(SCHEMA_VERSION).unwrap_or(i16::MAX))
            .push_bind(call.kind.as_str())
            .push_bind(call.request_id.as_deref())
            .push_bind(call.parent_request_id.as_deref())
            .push_bind(actor.kind.as_str())
            .push_bind(actor.id)
            .push_bind(actor.name.as_deref())
            .push_bind(actor.on_behalf_of.as_ref().map(|(id, _)| *id))
            .push_bind(actor.on_behalf_of.as_ref().map(|(_, name)| name.as_str()))
            .push_bind(call.credential.as_ref().map(|c| c.kind.as_str()))
            .push_bind(call.credential.as_ref().map(|c| c.id.as_str()))
            .push_bind(call.environment.id)
            .push_bind(call.environment.name.as_str())
            .push_bind(call.entry.kind)
            .push_bind(call.entry.id.as_deref())
            .push_bind(call.entry.name.as_deref())
            .push_bind(mcp_method)
            .push_bind(a2a_method)
            .push_bind(call.tool_name.as_deref().map(|name| kept(name, NAME_MAX)))
            .push_bind(status(call.client_status))
            .push_bind(status(call.upstream_status))
            .push_bind(call.jsonrpc_code)
            .push_bind(call.tool_error)
            .push_bind(call.outcome.as_str())
            .push_bind(call.error_type.as_deref())
            .push_bind(
                call.duration_ms
                    .map(|ms| i32::try_from(ms).unwrap_or(i32::MAX)),
            )
            .push_bind(call.a2a_task_id.as_deref().map(|id| kept(id, ID_MAX)))
            .push_bind(call.grant_id)
            .push_bind(call.definition_sha256.as_ref().map(<[u8; 32]>::as_slice))
            .push_bind(call.tool.name.as_str())
            .push_bind(call.tool.version.as_deref())
            .push_bind(call.tool.session.as_deref())
            .push_bind(
                call.user_agent
                    .as_deref()
                    .map(|ua| kept(ua, USER_AGENT_MAX)),
            )
            .push_bind(call.trace_id.as_deref());
    });
    query.push(" on conflict (occurred_at, id) do nothing");
    query.build().execute(&mut *conn).await?;
    Ok(())
}
