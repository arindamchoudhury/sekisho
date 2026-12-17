//! `sekisho agents grants` and `sekisho grants` (D339, D340, D346): the tools
//! an agent may call beyond the read-only default.
//!
//! An agent starts with the read-only tools of the servers its environments
//! list. A Manager of the agent asks for more with `agents grants request`;
//! the owner of the server's entry (or an admin) decides with `grants
//! approve` or `grants refuse`, and sees the waiting requests with `grants
//! pending`. Everything acts as the signed-in person over the API, which says
//! what they may do: what they have no standing on is not there for them.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Context;
use crate::output::{CliError, json as json_text, table};

/// A grant as `--json` prints it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantRow {
    pub agent: String,
    /// `mcp-servers/<source>/<name>` or `a2a-agents/<source>/<name>`.
    pub entry: String,
    /// The server's name for the tool, or `*` for an A2A agent.
    pub tool: String,
    /// `requested`, `approved` or `refused`.
    pub state: String,
    #[serde(default)]
    pub requested_by_email: Option<String>,
    #[serde(default)]
    pub approved_by_email: Option<String>,
    /// Approved, but the tool changed since: it reaches nothing until
    /// approved again.
    #[serde(default)]
    pub stale: bool,
    #[serde(default)]
    pub description: String,
    /// The definition an approval now would be for (hex SHA-256).
    #[serde(default)]
    pub digest: String,
}

/// The three parts of an entry as the API takes them in a path.
fn entry_path(entry: &str) -> Result<String, CliError> {
    let wrong = || {
        CliError::usage(format!(
            "{entry:?} isn't of the form mcp-servers/<source>/<name> or a2a-agents/<source>/<name>"
        ))
    };
    let parts: Vec<&str> = entry.split('/').collect();
    let [kind, source, name] = parts.as_slice() else {
        return Err(wrong());
    };
    if !matches!(*kind, "mcp-servers" | "a2a-agents")
        || sekisho_catalog::names::SourceName::parse(source).is_err()
        || sekisho_catalog::names::EntryName::parse(name).is_err()
    {
        return Err(wrong());
    }
    Ok(entry.to_owned())
}

fn agent_path(agent: &str) -> Result<&str, CliError> {
    if sekisho_core::names::AgentName::parse(agent).is_err() {
        return Err(CliError::usage(format!("{agent:?} isn't an agent's name")));
    }
    Ok(agent)
}

fn tool_path(tool: &str) -> Result<&str, CliError> {
    if tool != "*" && !sekisho_core::key_limits::safe_tool_name(tool) {
        return Err(CliError::usage(format!(
            "{tool:?} isn't a tool name: letters, digits, `_`, `-` and `.`, or `*` for an A2A agent"
        )));
    }
    Ok(tool)
}

/// A tool's own words about itself, which anyone could have written: no
/// control character or hidden one (a bidirectional override, a tag
/// character, a zero-width space) reaches the terminal.
fn plain(text: &str) -> String {
    sekisho_core::hidden_chars::plain(text)
}

fn rows(grants: &[GrantRow], with_agent: bool) -> String {
    let mut header = vec!["ENTRY", "TOOL", "STATE", "ASKED BY", "DECIDED BY", "ABOUT"];
    if with_agent {
        header.insert(0, "AGENT");
        // What `grants approve --digest` takes: the definition to read.
        header.push("DIGEST");
    }
    let body: Vec<Vec<String>> = grants
        .iter()
        .map(|g| {
            let state = if g.stale {
                format!("{} (changed since)", g.state)
            } else {
                g.state.clone()
            };
            let mut row = vec![
                plain(&g.entry),
                plain(&g.tool),
                plain(&state),
                g.requested_by_email
                    .as_deref()
                    .map_or_else(|| "-".to_owned(), plain),
                g.approved_by_email
                    .as_deref()
                    .map_or_else(|| "-".to_owned(), plain),
                plain(&g.description),
            ];
            if with_agent {
                row.insert(0, plain(&g.agent));
                row.push(plain(&g.digest));
            }
            row
        })
        .collect();
    table(&header, &body)
}

/// `sekisho agents grants request <agent> <entry> <tool>...`: asks for tools
/// for an agent; the entry's owner decides.
pub async fn agent_grants_request(
    ctx: &Context<'_>,
    agent: &str,
    entry: &str,
    tools: &[String],
) -> Result<String, CliError> {
    let agent = agent_path(agent)?;
    let entry = entry_path(entry)?;
    for tool in tools {
        tool_path(tool)?;
    }
    let (server, credential) = ctx.person().await?;
    let granted: Vec<GrantRow> = server
        .post_json(
            &format!("/api/v1/agents/{agent}/grants"),
            &json!({ "entry": entry, "tools": tools }),
            Some(&credential),
        )
        .await?;
    super::note(&format!(
        "Asked for {} on {entry} for {agent}; its owner or an admin decides with `sekisho grants approve`.",
        granted
            .iter()
            .map(|g| g.tool.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    ));
    Ok(rows(&granted, false))
}

/// `sekisho agents grants list <agent> [--json]`.
pub async fn agent_grants_list(
    ctx: &Context<'_>,
    agent: &str,
    as_json: bool,
) -> Result<String, CliError> {
    let agent = agent_path(agent)?;
    let (server, credential) = ctx.person().await?;
    let grants: Vec<GrantRow> = server
        .get_json(&format!("/api/v1/agents/{agent}/grants"), Some(&credential))
        .await?;
    if as_json {
        return Ok(json_text(&grants));
    }
    if grants.is_empty() {
        return Ok(format!(
            "{agent} has no tools beyond the read-only ones. Ask for one with `sekisho agents grants request {agent} <entry> <tool>`.\n"
        ));
    }
    Ok(rows(&grants, false))
}

/// `sekisho agents grants revoke <agent> <entry> <tool>`: takes a grant away,
/// in any state.
pub async fn agent_grants_revoke(
    ctx: &Context<'_>,
    agent: &str,
    entry: &str,
    tool: &str,
) -> Result<String, CliError> {
    let agent = agent_path(agent)?;
    let entry = entry_path(entry)?;
    let tool = tool_path(tool)?;
    let (server, credential) = ctx.person().await?;
    let _: Value = server
        .delete_json(
            &format!("/api/v1/agents/{agent}/grants/{entry}/{tool}"),
            Some(&credential),
        )
        .await?;
    super::note(&format!("Took {tool} on {entry} from {agent}."));
    Ok(String::new())
}

/// `sekisho grants pending [--json]`: the requests waiting for the signed-in
/// person, who owns the entries or is an admin.
pub async fn grants_pending(ctx: &Context<'_>, as_json: bool) -> Result<String, CliError> {
    let (server, credential) = ctx.person().await?;
    let grants: Vec<GrantRow> = server
        .get_json("/api/v1/grants/pending", Some(&credential))
        .await?;
    if as_json {
        return Ok(json_text(&grants));
    }
    if grants.is_empty() {
        return Ok("No request is waiting for you.\n".to_owned());
    }
    Ok(rows(&grants, true))
}

/// `sekisho grants approve|refuse <agent> <entry> <tool> [--digest <hex>]`: the
/// entry's owner or an admin decides. An approval holds for the tool as it is
/// approved: if its definition changes, it reaches nothing until approved
/// again. With `digest` (from `grants pending`) it is refused, with nothing
/// approved, if the tool is no longer the one that was read.
pub async fn grants_decide(
    ctx: &Context<'_>,
    approve: bool,
    agent: &str,
    entry: &str,
    tool: &str,
    digest: Option<&str>,
) -> Result<String, CliError> {
    let agent = agent_path(agent)?;
    let entry = entry_path(entry)?;
    let tool = tool_path(tool)?;
    let action = if approve { "approve" } else { "refuse" };
    let (server, credential) = ctx.person().await?;
    let _: GrantRow = server
        .post_json(
            &format!("/api/v1/grants/{agent}/{entry}/{tool}/{action}"),
            &json!({ "digest": digest }),
            Some(&credential),
        )
        .await?;
    super::note(&format!(
        "{} {tool} on {entry} for {agent}.",
        if approve { "Approved" } else { "Refused" }
    ));
    Ok(String::new())
}
