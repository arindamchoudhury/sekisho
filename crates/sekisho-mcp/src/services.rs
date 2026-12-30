//! The private listener the gateway alone reaches (D270): the token
//! exchange and Sekisho's own MCP server.

use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{any, post};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CancelTaskParams, DiscoverResult, GetTaskParams,
    GetTaskResult, InitializeRequestParams, InitializeResult, ListPromptsResult,
    ListResourceTemplatesResult, ListResourcesResult, ListToolsResult, PaginatedRequestParams,
    ProgressNotificationParam, ServerCapabilities, ServerConfig, UpdateTaskParams,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData as McpError, ServerHandler};
use sekisho_core::REQUEST_HEADER;
use sekisho_core::subject_token::{self, Subject, SubjectCredential};
use sekisho_hooks::calls::is_request_id;
use sekisho_hooks::context::{RequestContext as ClientContext, request_context};
use sekisho_hooks::mcp_guard::Caller;
use sekisho_store::GatewaySecrets;
use time::OffsetDateTime;
use tokio::sync::mpsc;

use crate::check::check_connections;
use crate::tools::{Call, Called, Tools, unknown_client};
use crate::{McpState, exchange};

/// Names the caller on a request to Sekisho's own MCP server.
const SUBJECT: &str = "x-sekisho-subject";

#[derive(Clone)]
pub(crate) struct Services {
    pub mcp: McpState,
    pub secrets: Arc<GatewaySecrets>,
    tools: StreamableHttpService<Builtin, LocalSessionManager>,
}

/// Sekisho's own MCP server: the tools of [`crate::tools`].
#[derive(Clone)]
struct Builtin {
    tools: Tools,
    mcp: McpState,
}

/// Who the gateway said is calling, as [`builtin`] verified.
fn subject_of(context: &RequestContext<RoleServer>) -> Result<Subject, McpError> {
    context
        .extensions
        .get::<http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<Subject>())
        .cloned()
        .ok_or_else(|| McpError::internal_error("the caller is not known", None))
}

/// What the request says about its client, for the records of the agent
/// requests it leads to.
fn client_of(context: &RequestContext<RoleServer>) -> ClientContext {
    context
        .extensions
        .get::<http::request::Parts>()
        .map_or_else(unknown_client, |parts| {
            request_context(&parts.headers, &[], "mcp")
        })
}

/// The request ID the public route gave this `tools/call` (D373): exactly one
/// header, with an ID of the form Sekisho makes. An older gateway config
/// sends none, and anything else is not an ID to record.
fn tool_call_id(context: &RequestContext<RoleServer>) -> Option<String> {
    let parts = context.extensions.get::<http::request::Parts>()?;
    let mut values = parts.headers.get_all(REQUEST_HEADER).iter();
    let (id, None) = (values.next()?.to_str().ok()?, values.next()) else {
        return None;
    };
    is_request_id(id).then(|| id.to_owned())
}

impl Builtin {
    /// Starts checking the caller's connections in the background (D289).
    fn check(&self, subject: &Subject) {
        let personal = matches!(
            subject.credential,
            SubjectCredential::Session(_)
                | SubjectCredential::Key {
                    personal_connections: true,
                    ..
                }
        );
        let key = match &subject.credential {
            SubjectCredential::Key { id, .. } => Some(id.clone()),
            SubjectCredential::Session(_) | SubjectCredential::Delegated { .. } => None,
        };
        let caller = Caller {
            user: subject.user,
            key,
        };
        check_connections(&self.mcp, &caller, &subject.env, personal);
    }
}

impl ServerHandler for Builtin {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::default();
        // The gateway passes list changes on only when a server offers them.
        info.capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_tool_list_changed()
            .enable_tasks()
            .build();
        info
    }

    async fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, McpError> {
        context.peer.set_peer_info(request.clone());
        if let Ok(subject) = subject_of(&context) {
            self.check(&subject);
        }
        self.negotiate_initialize(&request)
    }

    async fn discover(
        &self,
        context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, McpError> {
        if let Ok(subject) = subject_of(&context) {
            self.check(&subject);
        }
        Ok(DiscoverResult::from_server_info(
            self.supported_protocol_versions().into_owned(),
            self.get_info(),
        ))
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let subject = subject_of(&context)?;
        self.check(&subject);
        let tools = self.tools.list(&subject).await.map_err(|error| {
            tracing::warn!(%error, "listing the tools failed");
            McpError::internal_error("the tools can't be listed just now", None)
        })?;
        Ok(ListToolsResult::with_all_items(tools))
    }

    // This server has no prompts or resources and doesn't advertise any. But
    // the gateway advertises them and asks every server. rmcp's default
    // answer is an error, and if every server answers with one, the client
    // gets it. So these three answer with empty lists.
    async fn list_prompts(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, McpError> {
        Ok(ListPromptsResult::default())
    }

    async fn list_resources(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        Ok(ListResourcesResult::default())
    }

    async fn list_resource_templates(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, McpError> {
        Ok(ListResourceTemplatesResult::default())
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let subject = subject_of(&context)?;
        // Progress only goes to a client that asked for it with a token.
        let (progress, forwarder) = match context.meta.get_progress_token() {
            Some(token) => {
                let (tx, mut rx) = mpsc::unbounded_channel::<String>();
                let peer = context.peer.clone();
                let forwarder = tokio::spawn(async move {
                    let mut step = 0.0;
                    while let Some(note) = rx.recv().await {
                        step += 1.0;
                        let note =
                            ProgressNotificationParam::new(token.clone(), step).with_message(note);
                        let _ = peer.notify_progress(note).await;
                    }
                });
                (Some(tx), Some(forwarder))
            }
            None => (None, None),
        };
        let call = Call {
            subject,
            progress,
            cancelled: Box::pin(context.ct.clone().cancelled_owned()),
            // Declared on this request, not remembered from an earlier one.
            tasks: context
                .client_capabilities()
                .is_some_and(|caps| caps.supports_tasks()),
            parent: tool_call_id(&context),
            client: client_of(&context),
        };
        let called = self
            .tools
            .call_or_task(call, &request.name, request.arguments.unwrap_or_default())
            .await;
        // The call is over, so the sender is gone: what it sent is still
        // delivered before the answer.
        if let Some(forwarder) = forwarder {
            let _ = forwarder.await;
        }
        Ok(match called {
            Called::Result(result) => CallToolResponse::Complete(result),
            Called::Task(task) => CallToolResponse::Task(task),
        })
    }

    async fn get_task(
        &self,
        request: GetTaskParams,
        context: RequestContext<RoleServer>,
    ) -> Result<GetTaskResult, McpError> {
        let subject = subject_of(&context)?;
        let client = client_of(&context);
        self.tools
            .task_get(&subject, &client, &request.task_id)
            .await
    }

    async fn cancel_task(
        &self,
        request: CancelTaskParams,
        context: RequestContext<RoleServer>,
    ) -> Result<(), McpError> {
        let subject = subject_of(&context)?;
        let client = client_of(&context);
        self.tools
            .task_cancel(&subject, &client, &request.task_id)
            .await
    }

    async fn update_task(
        &self,
        _: UpdateTaskParams,
        context: RequestContext<RoleServer>,
    ) -> Result<(), McpError> {
        subject_of(&context)?;
        Err(Tools::task_update_refused())
    }
}

pub fn router(mcp: McpState, secrets: Arc<GatewaySecrets>, tools: Tools) -> Router {
    // No sessions, so GET and DELETE answer 405. The gateway reaches this
    // by whatever name the operator gave, so there is no Host allow-list.
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .disable_allowed_hosts();
    let handler = Builtin {
        tools,
        mcp: mcp.clone(),
    };
    let services = Services {
        mcp,
        secrets,
        tools: StreamableHttpService::new(
            move || Ok(handler.clone()),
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
    let mut request = request;
    request.extensions_mut().insert(subject);
    services.tools.handle(request).await.into_response()
}
