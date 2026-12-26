//! How MCP clients may register (D253), for admins.

use axum::Json;
use axum::extract::State;
use sekisho_core::audit::AuditContext;
use sekisho_store::McpSettings;
use time::OffsetDateTime;
use url::Url;

use super::{ApiError, ApiJson, Fields};
use crate::app::AppState;

/// A host name or IP address alone, as a URL writes it: no scheme, port or
/// path.
fn host(value: &str) -> Result<String, &'static str> {
    let host = value.trim().to_ascii_lowercase();
    let written = Url::parse(&format!("https://{host}/"))
        .ok()
        .filter(|u| u.port().is_none() && u.host_str() == Some(host.as_str()));
    match written {
        Some(_) => Ok(host),
        None => Err("each is a host name alone, such as ide.example.com"),
    }
}

pub async fn get(State(state): State<AppState>) -> Result<Json<McpSettings>, ApiError> {
    Ok(Json(state.store().mcp_settings().await?))
}

/// Replaces all three.
pub async fn put(
    State(state): State<AppState>,
    ctx: AuditContext,
    ApiJson(body): ApiJson<McpSettings>,
) -> Result<Json<McpSettings>, ApiError> {
    let mut fields = Fields::default();
    let mut check = |field: &str, hosts: Vec<String>| -> Vec<String> {
        hosts
            .iter()
            .filter_map(|h| fields.check(field, host(h)))
            .collect()
    };
    let settings = McpSettings {
        allowed_redirect_hosts: check("allowed_redirect_hosts", body.allowed_redirect_hosts),
        metadata_document_hosts: body
            .metadata_document_hosts
            .map(|h| check("metadata_document_hosts", h)),
        dynamic_registration: body.dynamic_registration,
    };
    fields.finish()?;
    state
        .store()
        .set_mcp_settings(&settings, OffsetDateTime::now_utc(), &ctx)
        .await?;
    tracing::info!(?settings, "set the MCP settings");
    Ok(Json(settings))
}
