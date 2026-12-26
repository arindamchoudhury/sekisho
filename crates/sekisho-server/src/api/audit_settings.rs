//! How much is logged (D354), how long records are kept and the legal hold
//! (D351), for admins. Each is a resource of its own, so saving one never
//! undoes another.

use axum::Json;
use axum::extract::State;
use sekisho_core::audit::AuditContext;
use sekisho_store::{FieldError, LegalHold, LogLevel, Retention};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use super::{ApiError, ApiJson};
use crate::app::AppState;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogLevelSetting {
    /// Null for the one `SEKISHO_LOG` names. A missing field is refused, or
    /// `{}` would pass for null.
    #[serde(deserialize_with = "Option::deserialize")]
    log_level: Option<String>,
}

pub async fn get_log_level(
    State(state): State<AppState>,
) -> Result<Json<LogLevelSetting>, ApiError> {
    let level = state.store().log_level().await?;
    Ok(Json(LogLevelSetting {
        log_level: level.map(|level| level.as_str().to_owned()),
    }))
}

/// Every replica follows within seconds.
pub async fn put_log_level(
    State(state): State<AppState>,
    ctx: AuditContext,
    ApiJson(setting): ApiJson<LogLevelSetting>,
) -> Result<Json<LogLevelSetting>, ApiError> {
    let level = match &setting.log_level {
        Some(word) => Some(
            LogLevel::parse(word)
                .ok_or_else(|| refused("log_level", "use error, warn, info or debug, or null"))?,
        ),
        None => None,
    };
    state
        .store()
        .set_log_level(level, OffsetDateTime::now_utc(), &ctx)
        .await?;
    let level = level.map_or("SEKISHO_LOG's", LogLevel::as_str);
    tracing::info!(level, "set the log level");
    Ok(Json(setting))
}

pub async fn get_audit_retention(
    State(state): State<AppState>,
) -> Result<Json<Retention>, ApiError> {
    Ok(Json(state.store().audit_retention().await?))
}

/// The store checks the bounds.
pub async fn put_audit_retention(
    State(state): State<AppState>,
    ctx: AuditContext,
    ApiJson(days): ApiJson<Retention>,
) -> Result<Json<Retention>, ApiError> {
    state
        .store()
        .set_audit_retention(&days, OffsetDateTime::now_utc(), &ctx)
        .await?;
    tracing::info!(?days, "set how long records are kept");
    Ok(Json(days))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegalHoldBody {
    on: bool,
    reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct LegalHoldView {
    on: bool,
    reason: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    since: Option<OffsetDateTime>,
}

impl From<Option<LegalHold>> for LegalHoldView {
    fn from(hold: Option<LegalHold>) -> Self {
        Self {
            on: hold.is_some(),
            since: hold.as_ref().map(|hold| hold.since),
            reason: hold.map(|hold| hold.reason),
        }
    }
}

pub async fn get_legal_hold(
    State(state): State<AppState>,
) -> Result<Json<LegalHoldView>, ApiError> {
    Ok(Json(state.store().legal_hold().await?.into()))
}

/// The store checks the reason. It stays out of the log: the audit has it.
pub async fn put_legal_hold(
    State(state): State<AppState>,
    ctx: AuditContext,
    ApiJson(body): ApiJson<LegalHoldBody>,
) -> Result<Json<LegalHoldView>, ApiError> {
    let reason = match (body.on, body.reason) {
        // None is as good as blank, which the store refuses.
        (true, reason) => Some(reason.unwrap_or_default()),
        (false, None) => None,
        (false, Some(_)) => {
            return Err(refused("reason", "only with a hold that is on"));
        }
    };
    let hold = state
        .store()
        .set_legal_hold(reason.as_deref(), OffsetDateTime::now_utc(), &ctx)
        .await?;
    tracing::info!(on = body.on, "set the legal hold");
    Ok(Json(hold.into()))
}

fn refused(field: &str, why: &str) -> ApiError {
    ApiError::Validation(vec![FieldError::new(field, why)])
}
