//! Environment keys, for admins: listing each environment's, and
//! suspending, resuming or revoking anyone's. Keys are created by their
//! owners (`/api/v1/me/keys`).

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use sekisho_catalog::names::{EntryKind, EntryName, SourceName};
use sekisho_core::audit::AuditContext;
use sekisho_core::keys::{EnvKeyId, KeyState};
use sekisho_core::names::{EnvName, ModelName};
use sekisho_store::{EntryKey, EnvKey, FieldError, LimitsSpec, LimitsView};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use super::ApiError;
use crate::app::AppState;
use crate::auth::creator_standing;

#[derive(Serialize)]
pub struct KeyBody {
    id: String,
    environment: String,
    /// The owner's user ID.
    owner: Uuid,
    /// A person's email; none for an agent (see `agent`).
    owner_email: Option<String>,
    /// The agent's name, when an agent owns the key (D336): its label in
    /// place of an email, which an agent doesn't have.
    agent: Option<String>,
    /// The person who made an agent's key, and their email.
    creator: Option<Uuid>,
    creator_email: Option<String>,
    name: String,
    /// It may use its owner's connected accounts.
    personal_connections: bool,
    /// active, invalid, suspended, expired or revoked, now.
    state: &'static str,
    suspended: bool,
    /// An admin suspended it: only an admin resumes it.
    suspended_by_admin: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    expires_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    revoked_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    /// The last UTC day the key was used, such as `2027-01-31` (D407);
    /// `null` when none was recorded.
    last_used_on: Option<String>,
    /// What the key may reach beyond its environment (D337); each part is
    /// `null` when the key has no limit of that kind.
    limits: LimitsBody,
}

/// What a key is asked to be limited to (D337), by name. Left out or `null`
/// is no limit; an empty list is nothing, never "all". Fixed when the key
/// is made: rotate to change.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LimitsInput {
    /// Models the environment lists.
    #[serde(default)]
    models: Option<Vec<String>>,
    /// `mcp-servers/<source>/<name>` or `a2a-agents/<source>/<name>`.
    #[serde(default)]
    entries: Option<Vec<String>>,
    /// By `mcp-servers/<source>/<name>`, the server's own tool names.
    #[serde(default)]
    tools: Option<std::collections::BTreeMap<String, Vec<String>>>,
}

fn entry_key(field: String, path: &str) -> Result<EntryKey, FieldError> {
    let bad = |why: &str| FieldError::new(field.clone(), format!("{path:?} {why}"));
    let mut parts = path.split('/');
    let (Some(kind), Some(source), Some(name), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(bad(
            "isn't of the form mcp-servers/<source>/<name> or a2a-agents/<source>/<name>",
        ));
    };
    let kind = EntryKind::from_path_segment(kind)
        .filter(|k| matches!(k, EntryKind::McpServer | EntryKind::A2aAgent))
        .ok_or_else(|| bad("must start with mcp-servers or a2a-agents"))?;
    Ok(EntryKey {
        kind,
        source: SourceName::parse(source).map_err(|_| bad("has no valid source name"))?,
        name: EntryName::parse(name).map_err(|_| bad("has no valid entry name"))?,
    })
}

impl LimitsInput {
    /// What the store checks, or every field that can't be read.
    pub(super) fn spec(self) -> Result<LimitsSpec, ApiError> {
        let mut errors = Vec::new();
        let models = self.models.map(|models| {
            models
                .iter()
                .enumerate()
                .filter_map(|(i, m)| match ModelName::parse(m) {
                    Ok(m) => Some(m),
                    Err(_) => {
                        errors.push(FieldError::new(
                            format!("limits.models[{i}]"),
                            format!("{m:?} isn't a model name"),
                        ));
                        None
                    }
                })
                .collect()
        });
        let entries = self.entries.map(|entries| {
            entries
                .iter()
                .enumerate()
                .filter_map(
                    |(i, e)| match entry_key(format!("limits.entries[{i}]"), e) {
                        Ok(k) => Some(k),
                        Err(e) => {
                            errors.push(e);
                            None
                        }
                    },
                )
                .collect()
        });
        let tools = self.tools.map(|tools| {
            tools
                .into_iter()
                .filter_map(|(path, names)| {
                    match entry_key(format!("limits.tools[{path}]"), &path) {
                        Ok(k) => Some((k, names)),
                        Err(e) => {
                            errors.push(e);
                            None
                        }
                    }
                })
                .collect()
        });
        if errors.is_empty() {
            Ok(LimitsSpec {
                models,
                entries,
                tools,
            })
        } else {
            Err(ApiError::Validation(errors))
        }
    }
}

/// A key's limits as shown.
#[derive(Serialize)]
pub struct LimitsBody {
    models: Option<Vec<String>>,
    entries: Option<Vec<EntryLimit>>,
    tools: Option<Vec<ToolLimit>>,
}

/// An entry in a key's list; `removed` when the environment or the catalog
/// no longer has it, so it matches nothing.
#[derive(Serialize)]
struct EntryLimit {
    entry: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    removed: bool,
}

#[derive(Serialize)]
struct ToolLimit {
    entry: String,
    tools: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    removed: bool,
}

impl From<LimitsView> for LimitsBody {
    fn from(view: LimitsView) -> Self {
        Self {
            models: view.models,
            entries: view.entries.map(|list| {
                list.into_iter()
                    .map(|e| EntryLimit {
                        entry: e.entry,
                        removed: e.removed,
                    })
                    .collect()
            }),
            tools: view.tools.map(|list| {
                list.into_iter()
                    .map(|t| ToolLimit {
                        entry: t.entry,
                        tools: t.tools,
                        removed: t.removed,
                    })
                    .collect()
            }),
        }
    }
}

/// A new key with its token, which is never shown again.
#[derive(Serialize)]
pub struct CreatedKeyBody {
    #[serde(flatten)]
    key: KeyBody,
    token: String,
}

impl CreatedKeyBody {
    pub fn new(key: KeyBody, token: String) -> Self {
        Self { key, token }
    }
}

pub(super) fn state_name(state: KeyState) -> &'static str {
    match state {
        KeyState::Active => "active",
        KeyState::Invalid => "invalid",
        KeyState::Suspended => "suspended",
        KeyState::Expired => "expired",
        KeyState::Revoked => "revoked",
    }
}

impl KeyBody {
    pub fn new(k: EnvKey, owner_email: Option<String>) -> Self {
        Self {
            state: state_name(k.state(OffsetDateTime::now_utc())),
            id: k.id.to_string(),
            environment: k.environment.to_string(),
            owner: k.owner,
            owner_email,
            agent: None,
            creator: k.creator,
            creator_email: None,
            name: k.name,
            personal_connections: k.personal_connections,
            suspended: k.suspended,
            suspended_by_admin: k.suspended_by_admin,
            expires_at: k.expires_at,
            revoked_at: k.revoked_at,
            created_at: k.created_at,
            last_used_on: k.last_used_on.map(|day| day.to_string()),
            limits: LimitsView::default().into(),
        }
    }

    /// With the key's limits as the store shows them.
    pub(super) fn with_limits(mut self, view: LimitsView) -> Self {
        self.limits = view.into();
        self
    }

    /// Names the agent that owns the key and its creator's email.
    ///
    /// `creator_stands` is whether the person who made an agent's key may
    /// still have it work ([`creator_standing`]): a key the store calls
    /// active is `invalid` when not, as the gateway refuses it.
    pub(super) fn labelled(
        mut self,
        agent: Option<String>,
        creator_email: Option<String>,
        creator_stands: bool,
    ) -> Self {
        self.agent = agent;
        self.creator_email = creator_email;
        if !creator_stands && self.state == state_name(KeyState::Active) {
            self.state = state_name(KeyState::Invalid);
        }
        self
    }
}

pub async fn list(
    State(state): State<AppState>,
    Path(environment): Path<String>,
) -> Result<Json<Vec<KeyBody>>, ApiError> {
    let environment = EnvName::parse(&environment).map_err(|_| ApiError::NotFound)?;
    let keys = state.store().list_keys(&environment).await?;
    let emails = emails(&state).await?;
    // An agent has no email: its keys show its name (D336).
    let agents: HashMap<Uuid, String> = state
        .store()
        .list_agents()
        .await?
        .into_iter()
        .map(|a| (a.id, a.name.to_string()))
        .collect();
    let views = state.store().limits_views(&keys).await?;
    let mut body = Vec::new();
    for (k, view) in keys.into_iter().zip(views) {
        let email = emails.get(&k.owner).cloned();
        let agent = agents.get(&k.owner).cloned();
        let creator_email = k.creator.and_then(|c| emails.get(&c).cloned());
        let stands = creator_standing(&state, &k).await?;
        body.push(
            KeyBody::new(k, email)
                .with_limits(view)
                .labelled(agent, creator_email, stands),
        );
    }
    Ok(Json(body))
}

/// Every person's email, by ID. Agents have none: [`list`] names them.
pub(crate) async fn emails(state: &AppState) -> Result<HashMap<Uuid, String>, ApiError> {
    Ok(state
        .store()
        .list_users()
        .await?
        .into_iter()
        .map(|u| (u.id, u.email))
        .collect())
}

/// `suspend`, `resume` or `revoke`.
pub async fn act(
    State(state): State<AppState>,
    ctx: AuditContext,
    Path((id, action)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let id = EnvKeyId::parse(&id).ok_or(ApiError::NotFound)?;
    let store = state.store();
    match action.as_str() {
        "suspend" => store.set_suspended(&id, true, &ctx).await?,
        "resume" => store.set_suspended(&id, false, &ctx).await?,
        "revoke" => store.revoke_key(&id, &ctx).await?,
        _ => return Err(ApiError::NotFound),
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_state_has_its_api_name() {
        assert_eq!(state_name(KeyState::Active), "active");
        assert_eq!(state_name(KeyState::Suspended), "suspended");
        assert_eq!(state_name(KeyState::Expired), "expired");
        assert_eq!(state_name(KeyState::Revoked), "revoked");
        assert_eq!(state_name(KeyState::Invalid), "invalid");
    }
}
