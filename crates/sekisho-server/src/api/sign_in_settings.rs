//! How long sessions last (D353, D366), for admins.

use axum::Json;
use axum::extract::State;
use sekisho_core::audit::AuditContext;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use super::{ApiError, ApiJson};
use crate::app::AppState;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignInSettings {
    /// From sign-in, however much the session is used.
    session_lifetime_hours: i64,
}

pub async fn get(State(state): State<AppState>) -> Result<Json<SignInSettings>, ApiError> {
    Ok(Json(SignInSettings {
        session_lifetime_hours: state.store().session_lifetime_hours().await?,
    }))
}

/// For the sessions opened from now on. The store checks the bounds.
pub async fn put(
    State(state): State<AppState>,
    ctx: AuditContext,
    ApiJson(settings): ApiJson<SignInSettings>,
) -> Result<Json<SignInSettings>, ApiError> {
    let hours = settings.session_lifetime_hours;
    state
        .store()
        .set_session_lifetime_hours(hours, OffsetDateTime::now_utc(), &ctx)
        .await?;
    tracing::info!(hours, "set how long sessions last");
    Ok(Json(settings))
}
