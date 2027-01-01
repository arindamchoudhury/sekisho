//! The tools an agent may call beyond the read-only default (D339, D340,
//! D346).
//!
//! An agent starts with the read-only tools of the servers its environments
//! list, as the probes saw them. Anything more is a grant: a Manager of the
//! agent asks for a tool, and the owner of the server's entry (or an admin)
//! approves it, for the definition the probe saw then. A person who asked for
//! a tool can't approve it unless they are an admin. Everything here answers
//! a caller with no standing as if the thing weren't there: the agent, the
//! entry and the grant are indistinguishable from ones that don't exist.
//!
//! The store records each request, approval, refusal and revocation with the
//! change itself (D345, D377); no record carries a secret.

use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use sekisho_catalog::names::{EntryKind, EntryName, SourceName};
use sekisho_core::agents::AgentLevel;
use sekisho_core::audit::AuditContext;
use sekisho_core::names::AgentName;
use sekisho_store::{Decided, EntryKey, FieldError, Grant, StoreError};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use super::agents::levels;
use super::keys::emails;
use super::{ApiError, ApiJson};
use crate::app::AppState;
use crate::auth::Caller;

/// `mcp-servers/<source>/<name>` or `a2a-agents/<source>/<name>`.
fn entry_text(entry: &EntryKey) -> String {
    format!(
        "{}/{}/{}",
        entry.kind.path_segment(),
        entry.source,
        entry.name
    )
}

/// The entry in a path: three segments. Anything that isn't a server or an
/// A2A agent is a name that isn't there.
fn entry_in_path(kind: &str, source: &str, name: &str) -> Result<EntryKey, ApiError> {
    let kind = EntryKind::from_path_segment(kind)
        .filter(|k| matches!(k, EntryKind::McpServer | EntryKind::A2aAgent))
        .ok_or(ApiError::NotFound)?;
    Ok(EntryKey {
        kind,
        source: SourceName::parse(source).map_err(|_| ApiError::NotFound)?,
        name: EntryName::parse(name).map_err(|_| ApiError::NotFound)?,
    })
}

fn agent_in_path(name: &str) -> Result<AgentName, ApiError> {
    AgentName::parse(name).map_err(|_| ApiError::NotFound)
}

/// A grant as the API shows it. The description is what the tool said about
/// itself, with control characters removed: untrusted text for the person who
/// decides.
#[derive(Serialize)]
pub struct GrantBody {
    agent: String,
    entry: String,
    /// The server's own name for the tool, or `*` for an A2A agent.
    tool: String,
    /// `requested`, `approved` or `refused`.
    state: &'static str,
    requested_by: Uuid,
    requested_by_email: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    requested_at: OffsetDateTime,
    approved_by: Option<Uuid>,
    approved_by_email: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    approved_at: Option<OffsetDateTime>,
    /// Approved, but the tool's definition changed (or it is gone) since: it
    /// reaches nothing until approved again.
    stale: bool,
    description: String,
    /// The SHA-256, in hex, of the definition that an approval now would be for:
    /// name it as `digest` when approving, to approve what you read.
    digest: String,
}

fn body(grant: &Grant, emails: &HashMap<Uuid, String>) -> GrantBody {
    GrantBody {
        agent: grant.agent.to_string(),
        entry: entry_text(&grant.entry),
        tool: grant.tool.clone(),
        state: grant.state.as_str(),
        requested_by: grant.requested_by,
        requested_by_email: emails.get(&grant.requested_by).cloned(),
        requested_at: grant.requested_at,
        approved_by: grant.approved_by,
        approved_by_email: grant.approved_by.and_then(|id| emails.get(&id).cloned()),
        approved_at: grant.approved_at,
        stale: grant.stale,
        description: sekisho_core::hidden_chars::plain(&grant.description),
        digest: grant.digest.clone(),
    }
}

fn bodies(grants: &[Grant], emails: &HashMap<Uuid, String>) -> Vec<GrantBody> {
    grants.iter().map(|g| body(g, emails)).collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestBody {
    /// `mcp-servers/<source>/<name>` or `a2a-agents/<source>/<name>`.
    entry: String,
    /// Tool names; for an A2A agent, `["*"]`.
    tools: Vec<String>,
}

/// `POST /agents/{name}/grants`: a Manager asks for tools of one entry. Each
/// tool must have been seen by a probe and be there now.
pub async fn request(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    ctx: AuditContext,
    Path(name): Path<String>,
    ApiJson(body_in): ApiJson<RequestBody>,
) -> Result<(StatusCode, Json<Vec<GrantBody>>), ApiError> {
    let standing = levels(&state, &caller, &name).await?;
    standing.require(AgentLevel::Manage, "ask for tools for it")?;
    let entry = parse_entry(&body_in.entry)?;
    let granted = state
        .store()
        .request_grants(
            &standing.agent.name,
            &entry,
            &body_in.tools,
            caller.user.id,
            OffsetDateTime::now_utc(),
            &ctx,
        )
        .await
        .map_err(|e| match e {
            // An entry that isn't there is a field the caller got wrong.
            StoreError::NotFound => ApiError::Validation(vec![FieldError::new(
                "entry",
                format!("{:?} isn't a server or an A2A agent here", body_in.entry),
            )]),
            other => other.into(),
        })?;
    let emails = emails(&state).await?;
    Ok((StatusCode::OK, Json(bodies(&granted, &emails))))
}

fn parse_entry(text: &str) -> Result<EntryKey, ApiError> {
    let mut parts = text.split('/');
    let (Some(kind), Some(source), Some(name), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(bad_entry(text));
    };
    entry_in_path(kind, source, name).map_err(|_| bad_entry(text))
}

fn bad_entry(text: &str) -> ApiError {
    ApiError::Validation(vec![FieldError::new(
        "entry",
        format!(
            "{text:?} isn't of the form mcp-servers/<source>/<name> or a2a-agents/<source>/<name>"
        ),
    )])
}

/// `GET /agents/{name}/grants`: every grant of the agent, in every state, for
/// those who manage it.
pub async fn list(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
) -> Result<Json<Vec<GrantBody>>, ApiError> {
    let standing = levels(&state, &caller, &name).await?;
    standing.require(AgentLevel::Manage, "see its tool grants")?;
    let grants = state.store().grants(&standing.agent.name).await?;
    let emails = emails(&state).await?;
    Ok(Json(bodies(&grants, &emails)))
}

/// `GET /grants/pending`: the requests waiting for a decision, and the
/// approvals that went stale, on entries the caller owns; for an admin, all.
pub async fn pending(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<Vec<GrantBody>>, ApiError> {
    let owner = if caller.admin {
        None
    } else {
        Some(caller.user.id)
    };
    let grants = state.store().pending_grants(owner).await?;
    let emails = emails(&state).await?;
    Ok(Json(bodies(&grants, &emails)))
}

/// What an approval may say: the digest of the definition the approver read.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecideBody {
    /// From the listing. If the tool is another by now, the answer is 409 and
    /// nothing is approved. Left out, the definition now stored is approved.
    digest: Option<String>,
}

/// `POST /grants/{agent}/{kind}/{source}/{entry}/{tool}/{action}`: `approve`
/// or `refuse`. Only the entry's owner or an admin decides; anyone else gets
/// the answer for a grant that isn't there. Whoever asked for the grant is
/// refused, unless an admin.
pub async fn decide(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    ctx: AuditContext,
    Path((agent, kind, source, entry, tool, action)): Path<(
        String,
        String,
        String,
        String,
        String,
        String,
    )>,
    named: Option<Json<DecideBody>>,
) -> Result<Json<GrantBody>, ApiError> {
    let approve = match action.as_str() {
        "approve" => true,
        "refuse" => false,
        _ => return Err(ApiError::NotFound),
    };
    let agent = agent_in_path(&agent)?;
    let entry = entry_in_path(&kind, &source, &entry)?;
    let store = state.store();
    let decided = if approve {
        let seen = named.and_then(|Json(b)| b.digest);
        store
            .approve_grant_seen(
                &agent,
                &entry,
                &tool,
                caller.user.id,
                caller.admin,
                seen.as_deref(),
                OffsetDateTime::now_utc(),
                &ctx,
            )
            .await?
    } else {
        store
            .refuse_grant(&agent, &entry, &tool, caller.user.id, caller.admin, &ctx)
            .await?
    };
    match decided {
        Decided::Done(grant) => {
            let emails = emails(&state).await?;
            Ok(Json(body(&grant, &emails)))
        }
        Decided::NotOwner => Err(ApiError::NotFound),
        Decided::Changed => Err(ApiError::Conflict(
            "the tool is not the one you read: list the grants again".to_owned(),
        )),
        Decided::OwnRequest => Err(ApiError::Denied(
            "you asked for this tool: someone else who owns the entry, or an admin, decides"
                .to_owned(),
        )),
    }
}

/// `DELETE /agents/{name}/grants/{kind}/{source}/{entry}/{tool}`: takes the
/// grant away, in any state. Those who manage the agent may, and so may the
/// entry's owner and admins. Anyone else gets the answer for one that isn't
/// there.
pub async fn revoke(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    ctx: AuditContext,
    Path((agent, kind, source, entry, tool)): Path<(String, String, String, String, String)>,
) -> Result<StatusCode, ApiError> {
    let agent = agent_in_path(&agent)?;
    let entry = entry_in_path(&kind, &source, &entry)?;
    let store = state.store();
    let manages = match levels(&state, &caller, agent.as_str()).await {
        Ok(standing) => standing.levels.contains(&AgentLevel::Manage),
        Err(ApiError::NotFound) => false,
        Err(other) => return Err(other),
    };
    let owns = match store.entry_owner(&entry).await {
        Ok(owner) => owner == caller.user.id,
        Err(StoreError::NotFound) => false,
        Err(other) => return Err(other.into()),
    };
    if !(manages || owns || caller.admin) {
        return Err(ApiError::NotFound);
    }
    store.revoke_grant(&agent, &entry, &tool, &ctx).await?;
    Ok(StatusCode::NO_CONTENT)
}
