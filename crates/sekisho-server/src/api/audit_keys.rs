//! Audit keys (D383), for admins: making, listing and revoking them. What one
//! reads is in [`audit`](super::audit).

use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use sekisho_core::audit::AuditContext;
use sekisho_core::audit_keys::AuditKeyId;
use sekisho_store::AuditKey;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use super::keys::{emails, state_name};
use super::{ApiError, ApiJson};
use crate::app::AppState;
use crate::auth::Caller;

#[derive(Serialize)]
pub struct AuditKeyBody {
    id: String,
    name: String,
    /// active, expired or revoked, now.
    state: &'static str,
    /// The admin who made it. It goes on working when they leave.
    created_by: Uuid,
    created_by_email: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    expires_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    revoked_at: Option<OffsetDateTime>,
}

impl AuditKeyBody {
    fn new(key: AuditKey, emails: &HashMap<Uuid, String>) -> Self {
        Self {
            state: state_name(key.state(OffsetDateTime::now_utc())),
            id: key.id.to_string(),
            name: key.name,
            created_by: key.created_by,
            created_by_email: emails.get(&key.created_by).cloned(),
            created_at: key.created_at,
            expires_at: key.expires_at,
            revoked_at: key.revoked_at,
        }
    }
}

/// A new key with its token, which is never shown again.
#[derive(Serialize)]
pub struct CreatedAuditKeyBody {
    #[serde(flatten)]
    key: AuditKeyBody,
    token: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewAuditKeyBody {
    name: String,
    /// Within 365 days; 90 days from now when left out.
    #[serde(default, with = "time::serde::rfc3339::option")]
    expires_at: Option<OffsetDateTime>,
}

pub async fn create(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    ctx: AuditContext,
    ApiJson(body): ApiJson<NewAuditKeyBody>,
) -> Result<(StatusCode, Json<CreatedAuditKeyBody>), ApiError> {
    let me = caller.user.id;
    let (key, token) = state
        .store()
        .create_audit_key(&body.name, &me, body.expires_at, &ctx)
        .await?;
    tracing::info!(by = %me, key = %key.id, "made an audit key");
    let emails = HashMap::from([(me, caller.user.email)]);
    let key = AuditKeyBody::new(key, &emails);
    Ok((
        StatusCode::CREATED,
        Json(CreatedAuditKeyBody { key, token }),
    ))
}

/// Every key, the ended ones too, newest first.
pub async fn list(State(state): State<AppState>) -> Result<Json<Vec<AuditKeyBody>>, ApiError> {
    let keys = state.store().list_audit_keys().await?;
    let emails = emails(&state).await?;
    let body = keys.into_iter().map(|key| AuditKeyBody::new(key, &emails));
    Ok(Json(body.collect()))
}

/// Ends the key at once: its next request is refused, and an export it runs is
/// cut before the next page. Again, it changes nothing.
pub async fn revoke(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    ctx: AuditContext,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = AuditKeyId::parse(&id).ok_or(ApiError::NotFound)?;
    state.store().revoke_audit_key(&id, &ctx).await?;
    tracing::info!(by = %caller.user.id, key = %id, "revoked an audit key");
    Ok(StatusCode::NO_CONTENT)
}
