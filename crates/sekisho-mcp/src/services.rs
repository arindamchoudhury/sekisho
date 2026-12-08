//! The private listener the gateway alone reaches (D270): the token
//! exchange and Sekisho's own MCP server.

use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{any, post};
use rmcp::ServerHandler;
use rmcp::model::{ServerCapabilities, ServerConfig};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use sekisho_core::subject_token;
use sekisho_store::GatewaySecrets;
use time::OffsetDateTime;

use crate::{McpState, exchange};

/// Names the caller on a request to Sekisho's own MCP server.
const SUBJECT: &str = "x-sekisho-subject";

#[derive(Clone)]
pub(crate) struct Services {
    pub mcp: McpState,
    pub secrets: Arc<GatewaySecrets>,
    tools: StreamableHttpService<Builtin, LocalSessionManager>,
}

/// Sekisho's own MCP server. It has no tools yet.
#[derive(Clone)]
struct Builtin;

impl ServerHandler for Builtin {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::default();
        // The gateway passes list changes on only when a server offers them.
        info.capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_tool_list_changed()
            .build();
        info
    }
}

pub fn router(mcp: McpState, secrets: Arc<GatewaySecrets>) -> Router {
    // No sessions, so GET and DELETE answer 405. The gateway reaches this
    // by whatever name the operator gave, so there is no Host allow-list.
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .disable_allowed_hosts();
    let services = Services {
        mcp,
        secrets,
        tools: StreamableHttpService::new(
            || Ok(Builtin),
            Arc::new(LocalSessionManager::default()),
            config,
        ),
    };
    Router::new()
        .route("/oauth/exchange", post(exchange::exchange))
        .route("/mcp/{env}", any(builtin))
        .with_state(services)
}

/// Only for a subject token of the environment in the path.
async fn builtin(
    State(services): State<Services>,
    Path(env): Path<String>,
    request: Request,
) -> Response {
    let mut values = request.headers().get_all(SUBJECT).iter();
    let subject = match (values.next(), values.next()) {
        (Some(value), None) => value.to_str().ok().and_then(|token| {
            subject_token::verify(
                &services.secrets.subject_key,
                token,
                OffsetDateTime::now_utc(),
            )
        }),
        _ => None,
    };
    let Some(subject) = subject else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if subject.env.as_str() != env {
        return StatusCode::FORBIDDEN.into_response();
    }
    services.tools.handle(request).await.into_response()
}
