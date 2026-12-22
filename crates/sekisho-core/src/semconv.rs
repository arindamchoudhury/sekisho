//! The one place a record's column becomes a field name in an export or an
//! answer (D357): OpenTelemetry's where it has one, Sekisho's own under
//! `sekisho.` where it hasn't. Exports carry [`SCHEMA_VERSION`], so a reader
//! knows which mapping it holds.
//!
//! OpenTelemetry names are the ones of semantic conventions
//! [`SEMCONV`] and of the GenAI conventions [`SEMCONV_GENAI`]. Several are in
//! Development there, which is why the version is written down with them.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// The version of this mapping and of the record's columns, written to each
/// row and each export. Raise it when a field's name or meaning changes.
pub const SCHEMA_VERSION: u16 = 1;

/// OpenTelemetry semantic conventions the names below come from.
pub const SEMCONV: &str = "1.46.0";

/// OpenTelemetry's `semantic-conventions-genai` release (Development).
pub const SEMCONV_GENAI: &str = "0.1.0";

/// The field name of a stored column.
///
/// - `client_address` is `client.address` and `user_agent` is
///   `user_agent.original`; the coding tool's `tool_name` and `tool_version`
///   are `user_agent.name` and `user_agent.version` (D229).
/// - The GenAI columns: `model`, `provider`, the four token counts,
///   `mcp_tool` (`gen_ai.tool.name`), `agent_id` and `tool_session`
///   (`gen_ai.conversation.id`).
/// - `mcp_method` is `mcp.method.name` and `error_type` is `error.type`.
/// - A cost column `cost_<part>` is `sekisho.cost.<part>_usd`: spend is kept
///   in micro-USD and exported in USD.
/// - Everything else is `sekisho.<column>`.
pub fn field_name(column: &str) -> &'static str {
    match column {
        "client_address" => "client.address",
        "user_agent" => "user_agent.original",
        "tool_name" => "user_agent.name",
        "tool_version" => "user_agent.version",
        "model" => "gen_ai.request.model",
        "provider" => "gen_ai.provider.name",
        "input_tokens" => "gen_ai.usage.input_tokens",
        "output_tokens" => "gen_ai.usage.output_tokens",
        "cache_read_tokens" => "gen_ai.usage.cache_read.input_tokens",
        "cache_write_tokens" => "gen_ai.usage.cache_write.input_tokens",
        "mcp_method" => "mcp.method.name",
        "mcp_tool" => "gen_ai.tool.name",
        "agent_id" => "gen_ai.agent.id",
        "error_type" => "error.type",
        "tool_session" => "gen_ai.conversation.id",
        "trace_id" => "trace_id",
        other => own(other),
    }
}

/// `sekisho.<column>` or `sekisho.cost.<part>_usd`, made once for each column
/// there is. The columns are a fixed set (the audit tables'), so what is kept
/// here never grows past it.
fn own(column: &str) -> &'static str {
    static NAMES: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let mut names = NAMES
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(name) = names.get(column) {
        return name;
    }
    let name = match column.strip_prefix("cost_") {
        Some(part) => format!("sekisho.cost.{part}_usd"),
        None => format!("sekisho.{column}"),
    };
    let name: &'static str = Box::leak(name.into_boxed_str());
    names.insert(column.to_owned(), name);
    name
}
