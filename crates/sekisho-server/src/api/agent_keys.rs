//! An agent's environment keys (D336): made, rotated, suspended and revoked
//! by the people who hold Run on it. Each key remembers its creator, and
//! works only while the creator may still Run the agent and use the
//! environment: the key list shows one whose creator has lost that as
//! `invalid`, as the gateway refuses it.
//!
//! The caller must hold Run before the store is asked to make a key: the
//! store can't judge the admin groups, so the check is here, first.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use sekisho_core::agents::{AGENT_KEY_MAX_LIFE, AgentLevel};
use sekisho_core::keys::EnvKeyId;
use sekisho_core::names::EnvName;
use sekisho_store::StoreError;
use serde::Deserialize;
use time::OffsetDateTime;

use super::agents::{Standing, levels};
use super::keys::{CreatedKeyBody, KeyBody, LimitsInput, emails};
use super::me::not_usable;
use super::{ApiError, ApiJson};
use crate::app::AppState;
use crate::auth::{Caller, creator_standing};

/// Run, or Manage for those who only look: what listing needs.
fn require_look(standing: &Standing) -> Result<(), ApiError> {
    if standing.levels.contains(&AgentLevel::Run) || standing.levels.contains(&AgentLevel::Manage) {
        Ok(())
    } else {
        Err(ApiError::Denied(
            "you need run or manage on this agent to see its keys".to_owned(),
        ))
    }
}

/// `GET /agents/{name}/keys`: for Run and Manage holders and admins.
pub async fn list(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
) -> Result<Json<Vec<KeyBody>>, ApiError> {
    let standing = levels(&state, &caller, &name).await?;
    require_look(&standing)?;
    let keys = state.store().list_user_keys(&standing.agent.id).await?;
    let emails = emails(&state).await?;
    let views = state.store().limits_views(&keys).await?;
    let mut body = Vec::with_capacity(keys.len());
    for (k, view) in keys.into_iter().zip(views) {
        let creator_email = k.creator.and_then(|c| emails.get(&c).cloned());
        let stands = creator_standing(&state, &k).await?;
        body.push(KeyBody::new(k, None).with_limits(view).labelled(
            Some(standing.agent.name.to_string()),
            creator_email,
            stands,
        ));
    }
    Ok(Json(body))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewAgentKeyBody {
    environment: String,
    name: String,
    /// Within 90 days; 90 days from now when left out.
    #[serde(default, with = "time::serde::rfc3339::option")]
    expires_at: Option<OffsetDateTime>,
    /// What the key is limited to beyond its environment (D337).
    #[serde(default)]
    limits: Option<LimitsInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotateBody {
    name: String,
    #[serde(default, with = "time::serde::rfc3339::option")]
    expires_at: Option<OffsetDateTime>,
}

/// The expiry asked for, or 90 days from now by the server's own clock.
fn expiry(asked: Option<OffsetDateTime>) -> OffsetDateTime {
    asked.unwrap_or_else(|| OffsetDateTime::now_utc() + AGENT_KEY_MAX_LIFE)
}

/// The store refused: an environment the caller can't use gets the answer a
/// missing one does.
fn refused(e: StoreError, environment: &str) -> ApiError {
    match e {
        StoreError::NotFound => not_usable(environment),
        StoreError::Validation(fields) if fields.iter().any(|f| f.field == "creator") => {
            not_usable(environment)
        }
        e => e.into(),
    }
}

/// `POST /agents/{name}/keys`: the caller, holding Run, makes a key for the
/// agent in an environment; its token is shown this once.
pub async fn create(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
    ApiJson(body): ApiJson<NewAgentKeyBody>,
) -> Result<(StatusCode, Json<CreatedKeyBody>), ApiError> {
    let standing = levels(&state, &caller, &name).await?;
    standing.require(AgentLevel::Run, "make keys for it")?;
    let Ok(environment) = EnvName::parse(&body.environment) else {
        return Err(not_usable(&body.environment));
    };
    let limits = body.limits.unwrap_or_default().spec()?;
    let (key, token) = state
        .store()
        .create_agent_key_limited(
            &standing.agent.name,
            &environment,
            caller.user.id,
            &body.name,
            expiry(body.expires_at),
            &limits,
        )
        .await
        .map_err(|e| refused(e, &body.environment))?;
    let view = state
        .store()
        .limits_views(std::slice::from_ref(&key))
        .await?
        .remove(0);
    let creator_email = Some(caller.user.email.clone());
    Ok((
        StatusCode::CREATED,
        Json(CreatedKeyBody::new(
            KeyBody::new(key, None).with_limits(view).labelled(
                Some(standing.agent.name.to_string()),
                creator_email,
                true,
            ),
            token,
        )),
    ))
}

/// `POST /agents/{name}/keys/{id}/{suspend|resume|revoke|rotate}`: for
/// Run holders and admins, on this agent's own keys only.
pub async fn act(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path((name, id, action)): Path<(String, String, String)>,
    body: axum::body::Bytes,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;
    let standing = levels(&state, &caller, &name).await?;
    standing.require(AgentLevel::Run, "change its keys")?;
    let id = EnvKeyId::parse(&id).ok_or(ApiError::NotFound)?;
    let store = state.store();
    let key = match store.find_key(&id).await? {
        Some((key, _)) if key.owner == standing.agent.id => key,
        _ => return Err(ApiError::NotFound),
    };
    let audit = |action: &'static str| {
        tracing::info!(
            target: "audit",
            action,
            actor = %caller.user.id,
            agent = %standing.agent.name,
            key = %id,
            "an agent's key was changed"
        );
    };
    match action.as_str() {
        "suspend" | "resume" => {
            let suspended = action == "suspend";
            if caller.admin {
                store.set_suspended(&id, suspended).await?;
            } else {
                store.set_suspended_by_owner(&id, suspended).await?;
            }
            // Only a change is an event: the key as read above.
            if key.suspended != suspended {
                audit(if suspended {
                    "agent_key.suspended"
                } else {
                    "agent_key.resumed"
                });
            }
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        "revoke" => {
            store.revoke_key(&id).await?;
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        "rotate" => {
            let body: RotateBody = serde_json::from_slice(&body)
                .map_err(|e| ApiError::BadRequest(format!("rotating a key needs a name: {e}")))?;
            let environment = key.environment.to_string();
            let (new, token) = store
                .rotate_agent_key(
                    &id,
                    caller.user.id,
                    &body.name,
                    expiry(body.expires_at),
                    OffsetDateTime::now_utc(),
                )
                .await
                .map_err(|e| refused(e, &environment))?;
            let creator_email = Some(caller.user.email.clone());
            let view = store
                .limits_views(std::slice::from_ref(&new))
                .await?
                .remove(0);
            Ok((
                StatusCode::CREATED,
                Json(CreatedKeyBody::new(
                    KeyBody::new(new, None).with_limits(view).labelled(
                        Some(standing.agent.name.to_string()),
                        creator_email,
                        true,
                    ),
                    token,
                )),
            )
                .into_response())
        }
        _ => Err(ApiError::NotFound),
    }
}
