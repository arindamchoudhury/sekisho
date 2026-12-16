//! Environment keys, for admins: listing each environment's, and
//! suspending, resuming or revoking anyone's. Keys are created by their
//! owners (`/api/v1/me/keys`).

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use sekisho_core::keys::{EnvKeyId, KeyState};
use sekisho_core::names::EnvName;
use sekisho_store::EnvKey;
use serde::Serialize;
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

fn state_name(state: KeyState) -> &'static str {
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
        }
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
    let mut body = Vec::new();
    for k in keys {
        let email = emails.get(&k.owner).cloned();
        let agent = agents.get(&k.owner).cloned();
        let creator_email = k.creator.and_then(|c| emails.get(&c).cloned());
        let stands = creator_standing(&state, &k).await?;
        body.push(KeyBody::new(k, email).labelled(agent, creator_email, stands));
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
    Path((id, action)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let id = EnvKeyId::parse(&id).ok_or(ApiError::NotFound)?;
    let store = state.store();
    match action.as_str() {
        "suspend" => store.set_suspended(&id, true).await?,
        "resume" => store.set_suspended(&id, false).await?,
        "revoke" => store.revoke_key(&id).await?,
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
