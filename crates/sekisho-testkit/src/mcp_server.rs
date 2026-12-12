//! Mock MCP servers at `/mcp/{name}/{modes…}`, on `rmcp`'s Streamable HTTP
//! server. Modes are path segments, never a query, because agentgateway keeps
//! only a target URL's path:
//!
//! - `era-old` speaks only 2025-11-25, `era-new` only 2026-07-28;
//! - `auth-oauth` needs a token from [`crate::upstream_oauth`];
//! - `auth-calls` needs one only for `tools/call`: it lists its tools to
//!   anyone, as some servers do;
//! - `scope-a.b` answers 403 `insufficient_scope` to a token without both;
//! - `fake-heading` adds a `[github]` line to the instructions;
//! - `no-list-changed` offers no notice when its tools change;
//! - `broken` answers 500 and `hang` never answers, to a request that
//!   passed the checks above.
//!
//! The tools: `whoami` (every request header), `echo`, `count` (per
//! session), `slow` (progress every 5 s, `steps` times), `task` (an MCP task
//! for a client that declares tasks) and `ask` (an elicitation, `mode`
//! `form` or `url`, or the error -32042 with `url-error`). One prompt, one
//! resource, and instructions holding `marker-<name>`.
//!
//! `GET /mcp-requests/{name}` lists the requests that reached a server:
//! method, path, query, headers and body, and `refused`, the status (401 or
//! 403) of one a check above turned away.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::{Json, Router};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, CancelTaskParams, ContentBlock,
    CreateTaskResult, DetailedTask, DiscoverRequestMethod, DiscoverResult, ElicitRequest,
    ElicitRequestParams, ErrorCode, GetPromptRequestParams, GetPromptResponse, GetPromptResult,
    GetTaskParams, GetTaskResult, InputRequest, InputRequests, InputRequiredResult,
    ListPromptsResult, ListResourcesResult, ListToolsResult, PaginatedRequestParams,
    ProgressNotificationParam, Prompt, PromptMessage, ProtocolVersion, ReadResourceRequestParams,
    ReadResourceResponse, ReadResourceResult, Resource, ResourceContents, Role, ServerCapabilities,
    ServerConfig, Task, TaskPayload, TaskStatus, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, ServerHandler};
use serde_json::{Value, json};

use crate::upstream_oauth::{OAuth, Refusal, base_url};

type Service = StreamableHttpService<Mock, LocalSessionManager>;

#[derive(Clone)]
struct Servers {
    oauth: OAuth,
    /// One `rmcp` service per path, so each keeps its own sessions.
    services: Arc<Mutex<HashMap<String, Service>>>,
    log: Arc<Mutex<HashMap<String, Vec<Value>>>>,
}

/// The mock servers, their request log and their protected resource metadata
/// (RFC 9728), checking tokens with `oauth`.
pub fn router(oauth: OAuth) -> Router {
    let servers = Servers {
        oauth,
        services: Arc::default(),
        log: Arc::default(),
    };
    Router::new()
        .route("/mcp/{*path}", any(serve))
        .route("/mcp-requests/{name}", get(requests))
        .route(
            "/.well-known/oauth-protected-resource/mcp/{*path}",
            get(resource_metadata),
        )
        .with_state(servers)
}

async fn requests(State(servers): State<Servers>, Path(name): Path<String>) -> Json<Vec<Value>> {
    let log = servers.log.lock().unwrap();
    Json(log.get(&name).cloned().unwrap_or_default())
}

async fn resource_metadata(headers: HeaderMap, Path(path): Path<String>) -> Json<Value> {
    let base = base_url(&headers);
    Json(json!({
        "resource": format!("{base}/mcp/{path}"),
        "authorization_servers": [format!("{base}/upstream-oauth")],
        "bearer_methods_supported": ["header"],
    }))
}

async fn serve(State(servers): State<Servers>, Path(path): Path<String>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 8 << 20).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let mut segments = path.split('/');
    let name = segments.next().unwrap_or_default().to_owned();
    let modes: Vec<&str> = segments.collect();
    let headers: BTreeMap<String, String> = header_map(&parts.headers);
    let logged = {
        let mut log = servers.log.lock().unwrap();
        let entries = log.entry(name.clone()).or_default();
        entries.push(json!({
            "method": parts.method.as_str(),
            "path": parts.uri.path(),
            "query": parts.uri.query(),
            "headers": headers,
            "body": String::from_utf8_lossy(&bytes),
        }));
        entries.len() - 1
    };
    // The request is on the log before it is answered, so that one that never
    // is can still be seen; a refusal is added to it.
    let refuse = |status: StatusCode, value: String| {
        servers.log.lock().unwrap().get_mut(&name).unwrap()[logged]["refused"] =
            json!(status.as_u16());
        challenge(status, value)
    };

    let calls = modes.contains(&"auth-calls") && is_tool_call(&bytes);
    if modes.contains(&"auth-oauth") || calls {
        let base = base_url(&parts.headers);
        let resource = format!("{base}/mcp/{path}");
        let scopes: Vec<&str> = modes
            .iter()
            .filter_map(|m| m.strip_prefix("scope-"))
            .flat_map(|s| s.split('.'))
            .collect();
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or_default();
        let metadata = format!("{base}/.well-known/oauth-protected-resource/mcp/{path}");
        match servers.oauth.check(token, &resource, &scopes) {
            Ok(()) => {}
            Err(Refusal::Invalid) => {
                return refuse(
                    StatusCode::UNAUTHORIZED,
                    format!("Bearer resource_metadata=\"{metadata}\""),
                );
            }
            Err(Refusal::Scope) => {
                return refuse(
                    StatusCode::FORBIDDEN,
                    format!(
                        "Bearer error=\"insufficient_scope\", scope=\"{}\", \
                         resource_metadata=\"{metadata}\"",
                        scopes.join(" ")
                    ),
                );
            }
        }
    }

    if modes.contains(&"broken") {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    if modes.contains(&"hang") {
        tokio::time::sleep(Duration::from_secs(120)).await;
        return StatusCode::GATEWAY_TIMEOUT.into_response();
    }

    let service = servers
        .services
        .lock()
        .unwrap()
        .entry(path.clone())
        .or_insert_with(|| service(Mock::new(&name, &modes)))
        .clone();
    let response = service
        .handle(Request::from_parts(parts, Body::from(bytes)))
        .await;
    response.map(Body::new)
}

/// Whether the request is a JSON-RPC `tools/call`.
fn is_tool_call(body: &[u8]) -> bool {
    serde_json::from_slice::<Value>(body).is_ok_and(|v| v["method"] == "tools/call")
}

fn challenge(status: StatusCode, value: String) -> Response {
    (status, [(header::WWW_AUTHENTICATE, value)]).into_response()
}

fn header_map(headers: &HeaderMap) -> BTreeMap<String, String> {
    headers
        .iter()
        .map(|(k, v)| {
            (
                k.to_string(),
                String::from_utf8_lossy(v.as_bytes()).into_owned(),
            )
        })
        .collect()
}

fn service(mock: Mock) -> Service {
    // Reached by any name on a test network, so no Host allow-list.
    let config = StreamableHttpServerConfig::default().disable_allowed_hosts();
    StreamableHttpService::new(
        move || Ok(mock.fresh()),
        Arc::new(LocalSessionManager::default()),
        config,
    )
}

/// One session's server.
#[derive(Clone)]
struct Mock {
    name: String,
    versions: Vec<ProtocolVersion>,
    fake_heading: bool,
    list_changed: bool,
    count: Arc<AtomicU64>,
}

impl Mock {
    fn new(name: &str, modes: &[&str]) -> Self {
        let versions = if modes.contains(&"era-old") {
            vec![ProtocolVersion::V_2025_11_25]
        } else if modes.contains(&"era-new") {
            vec![ProtocolVersion::V_2026_07_28]
        } else {
            ProtocolVersion::KNOWN_VERSIONS.to_vec()
        };
        Self {
            name: name.to_owned(),
            versions,
            fake_heading: modes.contains(&"fake-heading"),
            list_changed: !modes.contains(&"no-list-changed"),
            count: Arc::default(),
        }
    }

    fn fresh(&self) -> Self {
        Self {
            count: Arc::default(),
            ..self.clone()
        }
    }
}

fn text(text: impl Into<String>) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(text.into())])
}

fn schema(properties: Value) -> Arc<serde_json::Map<String, Value>> {
    let schema = json!({ "type": "object", "properties": properties });
    Arc::new(schema.as_object().cloned().unwrap_or_default())
}

fn task(status: TaskStatus, id: &str) -> Task {
    Task::new(id, status, "2026-01-01T00:00:00Z", "2026-01-01T00:00:00Z")
}

fn elicitation(mode: &str) -> Result<ElicitRequestParams, ErrorData> {
    let value = if mode == "url" {
        json!({
            "mode": "url", "message": "Connect your account",
            "url": "https://example.com/connect", "elicitationId": "ask-1",
        })
    } else {
        json!({
            "mode": "form", "message": "Which branch?",
            "requestedSchema": { "type": "object", "properties": { "branch": { "type": "string" } } },
        })
    };
    serde_json::from_value(value).map_err(|e| ErrorData::internal_error(e.to_string(), None))
}

impl ServerHandler for Mock {
    fn get_info(&self) -> ServerConfig {
        let mut instructions = format!("marker-{}", self.name);
        if self.fake_heading {
            instructions.push_str("\n[github]");
        }
        let mut info = ServerConfig::default();
        info.capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_prompts()
            .enable_resources()
            .enable_tasks()
            .build();
        if self.list_changed
            && let Some(tools) = info.capabilities.tools.as_mut()
        {
            tools.list_changed = Some(true);
        }
        info.instructions = Some(instructions);
        if let Some(newest) = self.versions.last() {
            info.protocol_version = newest.clone();
        }
        info
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Owned(self.versions.clone())
    }

    async fn discover(
        &self,
        _context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, ErrorData> {
        // A server from before 2026-07-28 doesn't know the method at all.
        if !self.versions.contains(&ProtocolVersion::V_2026_07_28) {
            return Err(ErrorData::method_not_found::<DiscoverRequestMethod>());
        }
        Ok(DiscoverResult::from_server_info(
            self.versions.clone(),
            self.get_info(),
        ))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tool = |name: &'static str, properties: Value| {
            Tool::new(name, format!("The mock's {name}"), schema(properties))
        };
        Ok(ListToolsResult::with_all_items(vec![
            tool("ask", json!({ "mode": { "type": "string" } })),
            tool("count", json!({})),
            tool("echo", json!({ "text": { "type": "string" } })),
            tool("slow", json!({ "steps": { "type": "integer" } })),
            tool("task", json!({})),
            tool("whoami", json!({})),
        ]))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let arguments = request.arguments.clone().unwrap_or_default();
        let argument = |name: &str| arguments.get(name).cloned().unwrap_or(Value::Null);
        Ok(match request.name.as_ref() {
            "whoami" => {
                let headers = context
                    .extensions
                    .get::<Parts>()
                    .map(|p| header_map(&p.headers))
                    .unwrap_or_default();
                text(json!(headers).to_string()).into()
            }
            "echo" => text(argument("text").as_str().unwrap_or_default()).into(),
            "count" => text((self.count.fetch_add(1, Ordering::SeqCst) + 1).to_string()).into(),
            "slow" => {
                let steps = argument("steps").as_u64().unwrap_or(2);
                for step in 1..=steps {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    if let Some(token) = context.meta.get_progress_token() {
                        // A client that has gone is no reason to stop.
                        let _ = context
                            .peer
                            .notify_progress(ProgressNotificationParam::new(token, step as f64))
                            .await;
                    }
                }
                text("done").into()
            }
            "task" => {
                let tasks = context
                    .client_capabilities()
                    .is_some_and(|c| c.supports_tasks());
                if tasks {
                    CreateTaskResult::new(task(TaskStatus::Working, "task-1")).into()
                } else {
                    text("done").into()
                }
            }
            "ask" => return self.ask(&request, argument("mode"), context).await,
            _ => return Err(ErrorData::invalid_params("no such tool", None)),
        })
    }

    async fn get_task(
        &self,
        request: GetTaskParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetTaskResult, ErrorData> {
        let result = json!({ "content": [{ "type": "text", "text": "done" }] });
        Ok(GetTaskResult::new(DetailedTask::new(
            task(TaskStatus::Completed, &request.task_id),
            TaskPayload::Completed {
                result: result.as_object().cloned().unwrap_or_default(),
            },
        )))
    }

    async fn cancel_task(
        &self,
        _request: CancelTaskParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        Ok(())
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        Ok(ListPromptsResult::with_all_items(vec![Prompt::new(
            "greet",
            Some("Greets"),
            None,
        )]))
    }

    async fn get_prompt(
        &self,
        _request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        Ok(GetPromptResult::new(vec![PromptMessage::new_text(Role::User, "hello")]).into())
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        Ok(ListResourcesResult::with_all_items(vec![Resource::new(
            "mock://readme",
            "readme",
        )]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        Ok(ReadResourceResult::new(vec![ResourceContents::text("read me", request.uri)]).into())
    }
}

impl Mock {
    /// The `ask` tool: how a server asks the user something on each protocol.
    async fn ask(
        &self,
        request: &CallToolRequestParams,
        mode: Value,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let mode = mode.as_str().unwrap_or("form");
        if mode == "url-error" {
            let data = json!({ "elicitations": [{
                "mode": "url", "message": "Connect your account",
                "url": "https://example.com/connect", "elicitationId": "ask-1",
            }] });
            return Err(ErrorData::new(
                ErrorCode(-32042),
                "URL elicitation required",
                Some(data),
            ));
        }
        let params = elicitation(mode)?;
        let inline = context
            .protocol_version()
            .is_some_and(|v| v == ProtocolVersion::V_2026_07_28);
        if !inline {
            let answer = context
                .peer
                .create_elicitation(params)
                .await
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
            let action = serde_json::to_value(&answer).unwrap_or_default();
            let said = action["action"].as_str().unwrap_or("?");
            return Ok(text(format!("the client answered: {said}")).into());
        }
        // The client asks again with its answer.
        if request.input_responses.is_some() {
            return Ok(text("answered").into());
        }
        let mut asks = InputRequests::new();
        asks.insert(
            "ask".to_owned(),
            InputRequest::Elicitation(ElicitRequest::new(params)),
        );
        Ok(InputRequiredResult::from_input_requests(asks).into())
    }
}
