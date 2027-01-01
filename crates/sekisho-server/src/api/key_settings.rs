//! How long people's keys may last (D405, D406), for admins.

use axum::Json;
use axum::extract::State;
use sekisho_core::audit::AuditContext;
use serde::{Deserialize, Deserializer, Serialize};
use time::OffsetDateTime;

use super::{ApiError, ApiJson};
use crate::app::AppState;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeySettings {
    /// Null for no limit. Leaving it out is refused, so that a forgotten
    /// field never lifts the limit.
    #[serde(deserialize_with = "must_be_there")]
    max_life_days: Option<i64>,
}

/// serde takes a missing `Option` as `None` unless the field has a
/// `deserialize_with`.
fn must_be_there<'de, D: Deserializer<'de>>(from: D) -> Result<Option<i64>, D::Error> {
    Option::deserialize(from)
}

#[derive(Debug, Serialize)]
pub struct Changed {
    #[serde(flatten)]
    settings: KeySettings,
    /// How many people's keys end sooner because of this change.
    keys_shortened: u64,
}

pub async fn get(State(state): State<AppState>) -> Result<Json<KeySettings>, ApiError> {
    Ok(Json(KeySettings {
        max_life_days: state.store().max_key_life_days().await?,
    }))
}

/// For the keys there are as for those made from now on. The store checks
/// the bounds.
pub async fn put(
    State(state): State<AppState>,
    ctx: AuditContext,
    ApiJson(settings): ApiJson<KeySettings>,
) -> Result<Json<Changed>, ApiError> {
    let days = settings.max_life_days;
    let keys_shortened = state
        .store()
        .set_max_key_life_days(days, OffsetDateTime::now_utc(), &ctx)
        .await?;
    tracing::info!(?days, keys_shortened, "set how long people's keys last");
    Ok(Json(Changed {
        settings,
        keys_shortened,
    }))
}
