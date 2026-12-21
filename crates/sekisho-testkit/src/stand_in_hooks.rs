//! Stand-ins for the gateway hooks, to try agentgateway's behaviour before
//! Sekisho's own hooks exist: an `extAuthz` HTTP server, a token exchange at
//! `POST /oauth/exchange` and an `ext_proc` gRPC server.
//!
//! Each answers by a list of rules set with `POST /_script/{ext-authz,
//! exchange,ext-proc}`, read as each message arrives, and records what it was
//! sent (`GET /_seen`). The first rule whose `when` matches wins; with none,
//! the request passes unchanged and the exchange gives `tok-<subject_token>`.
//!
//! `when` may name `method`, `pathPrefix`, `header` (names and exact values),
//! `bodyContains` and, for a response phase, `status`; the exchange matches
//! form fields by name.
//!
//! An `extAuthz` rule: `status`, `headers`, `body`. An exchange rule:
//! `status`, `body`. An `ext_proc` rule: `phase` (`requestHeaders`,
//! `requestBody`, `responseHeaders`, `responseBody`), `setHeaders`,
//! `removeHeaders`, `sessionPrefix` (added to `mcp-session-id` on the way to
//! the client and taken off on the way back), `replaceBody`, `metadata`, or
//! `immediate` with `status`, `headers` and `body`. A `metadata` value may
//! hold `{n}`, which becomes the count of the answers given with metadata so
//! far, so each request gets an ID of its own.
//!
//! The rate-limit service (`RateLimitService`, on the `ext_proc` port) answers
//! every call `OK` and records it under `rls`: the domain and each
//! descriptor's entries and `hits_addend` (plan 6, task 2).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue as HttpValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use prost_types::value::Kind;
use sekisho_proto::common::{HeaderValue, HeaderValueOption, HttpStatus};
use sekisho_proto::ext_proc::body_mutation::Mutation;
use sekisho_proto::ext_proc::external_processor_server::{
    ExternalProcessor, ExternalProcessorServer,
};
use sekisho_proto::ext_proc::processing_request::Request as Message;
use sekisho_proto::ext_proc::processing_response::Response as Answer;
use sekisho_proto::ext_proc::{
    BodyMutation, BodyResponse, CommonResponse, HeaderMutation, HeadersResponse, HttpBody,
    HttpHeaders, ImmediateResponse, ProcessingRequest, ProcessingResponse, StreamedBodyResponse,
    TrailersResponse,
};
use sekisho_proto::ratelimit::rate_limit_response::Code;
use sekisho_proto::ratelimit::rate_limit_service_server::{
    RateLimitService, RateLimitServiceServer,
};
use sekisho_proto::ratelimit::{RateLimitRequest, RateLimitResponse};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Status, Streaming};

/// `BodySendMode::FULL_DUPLEX_STREAMED`.
const FULL_DUPLEX: i32 = 4;
const SESSION: &str = "mcp-session-id";

/// The scripts and what was received, shared by the HTTP and gRPC servers.
#[derive(Clone, Default)]
pub struct Hooks(Arc<Mutex<Data>>);

#[derive(Default)]
struct Data {
    scripts: BTreeMap<String, Vec<Value>>,
    seen: BTreeMap<&'static str, Vec<Value>>,
}

impl Hooks {
    fn record(&self, which: &'static str, value: Value) {
        self.0
            .lock()
            .unwrap()
            .seen
            .entry(which)
            .or_default()
            .push(value);
    }

    /// The first rule of `which` that `matches`.
    fn rule(&self, which: &str, matches: impl Fn(&Value) -> bool) -> Option<Value> {
        let data = self.0.lock().unwrap();
        data.scripts
            .get(which)?
            .iter()
            .find(|r| matches(r))
            .cloned()
    }
}

/// What a rule's `when` is compared with.
#[derive(Default, Clone)]
struct Facts {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: String,
    status: Option<u64>,
}

fn holds(when: &Value, facts: &Facts) -> bool {
    let Some(when) = when.as_object() else {
        return true;
    };
    when.iter().all(|(key, want)| match key.as_str() {
        "method" => want == &json!(facts.method),
        "pathPrefix" => want.as_str().is_some_and(|p| facts.path.starts_with(p)),
        "header" => want.as_object().is_some_and(|headers| {
            headers
                .iter()
                .all(|(name, v)| v.as_str() == facts.headers.get(name).map(String::as_str))
        }),
        "bodyContains" => want.as_str().is_some_and(|s| facts.body.contains(s)),
        "status" => want.as_u64() == facts.status,
        _ => false,
    })
}

fn pairs(value: &Value) -> impl Iterator<Item = (&String, &str)> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k, v.as_str()?)))
}

/// The `extAuthz` hook (every path), the exchange and the controls.
pub fn http_router(hooks: Hooks) -> Router {
    Router::new()
        .route("/_script/{which}", post(script))
        .route("/_seen", get(seen).delete(clear_seen))
        .route("/oauth/exchange", post(exchange))
        .fallback(authz)
        .with_state(hooks)
}

async fn script(
    State(hooks): State<Hooks>,
    Path(which): Path<String>,
    Json(rules): Json<Vec<Value>>,
) -> StatusCode {
    hooks.0.lock().unwrap().scripts.insert(which, rules);
    StatusCode::NO_CONTENT
}

async fn seen(State(hooks): State<Hooks>) -> Json<Value> {
    Json(json!(hooks.0.lock().unwrap().seen))
}

/// Forgets what was seen (the scripts stay).
async fn clear_seen(State(hooks): State<Hooks>) -> StatusCode {
    hooks.0.lock().unwrap().seen.clear();
    StatusCode::NO_CONTENT
}

fn text_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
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

async fn authz(
    State(hooks): State<Hooks>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let facts = Facts {
        method: method.to_string(),
        path: uri.path().to_owned(),
        headers: text_headers(&headers),
        body: String::from_utf8_lossy(&body).into_owned(),
        status: None,
    };
    hooks.record(
        "authz",
        json!({
            "method": facts.method, "path": facts.path,
            "headers": facts.headers, "body": facts.body,
        }),
    );
    let Some(rule) = hooks.rule("ext-authz", |r| holds(&r["when"], &facts)) else {
        return StatusCode::OK.into_response();
    };
    let status = rule["status"]
        .as_u64()
        .and_then(|s| StatusCode::from_u16(u16::try_from(s).ok()?).ok())
        .unwrap_or(StatusCode::OK);
    let mut answer = (status, rule["body"].as_str().unwrap_or_default().to_owned()).into_response();
    for (name, value) in pairs(&rule["headers"]) {
        if let (Ok(name), Ok(value)) = (name.parse::<HeaderName>(), HttpValue::from_str(value)) {
            answer.headers_mut().insert(name, value);
        }
    }
    answer
}

async fn exchange(State(hooks): State<Hooks>, headers: HeaderMap, body: String) -> Response {
    // Kept whole, so a test sees repeated fields as they were encoded.
    hooks.record(
        "exchange",
        json!({ "headers": text_headers(&headers), "body": body }),
    );
    let fields: BTreeMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect();
    let rule = hooks.rule("exchange", |r| {
        pairs(&r["when"]).all(|(name, v)| fields.get(name).map(String::as_str) == Some(v))
    });
    if let Some(rule) = rule {
        let status = rule["status"]
            .as_u64()
            .and_then(|s| StatusCode::from_u16(u16::try_from(s).ok()?).ok())
            .unwrap_or(StatusCode::OK);
        return (status, Json(rule["body"].clone())).into_response();
    }
    let subject = fields.get("subject_token").cloned().unwrap_or_default();
    Json(json!({
        "access_token": format!("tok-{subject}"),
        "issued_token_type": "urn:ietf:params:oauth:token-type:access_token",
        "token_type": "Bearer",
        "expires_in": 300,
    }))
    .into_response()
}

/// The `ext_proc` hook.
pub fn ext_proc_service(hooks: Hooks) -> ExternalProcessorServer<Processor> {
    ExternalProcessorServer::new(Processor(hooks))
}

pub struct Processor(Hooks);

#[tonic::async_trait]
impl ExternalProcessor for Processor {
    type ProcessStream = ReceiverStream<Result<ProcessingResponse, Status>>;

    async fn process(
        &self,
        request: Request<Streaming<ProcessingRequest>>,
    ) -> Result<tonic::Response<Self::ProcessStream>, Status> {
        let (tx, rx) = mpsc::channel(16);
        tokio::spawn(run(self.0.clone(), request.into_inner(), tx));
        Ok(tonic::Response::new(ReceiverStream::new(rx)))
    }
}

fn header_facts(headers: &HttpHeaders) -> BTreeMap<String, String> {
    headers
        .headers
        .iter()
        .flat_map(|map| &map.headers)
        .map(|h| {
            let value = if h.raw_value.is_empty() {
                h.value.clone()
            } else {
                String::from_utf8_lossy(&h.raw_value).into_owned()
            };
            (h.key.to_ascii_lowercase(), value)
        })
        .collect()
}

async fn run(
    hooks: Hooks,
    mut inbound: Streaming<ProcessingRequest>,
    tx: mpsc::Sender<Result<ProcessingResponse, Status>>,
) {
    // The request's facts, which later phases' rules match against.
    let mut facts = Facts::default();
    let mut modes = (0, FULL_DUPLEX);
    while let Some(Ok(message)) = inbound.next().await {
        if let Some(config) = &message.protocol_config {
            modes = (config.request_body_mode, config.response_body_mode);
        }
        let Some(message) = message.request else {
            continue;
        };
        let (phase, headers, body) = match &message {
            Message::RequestHeaders(h) => ("requestHeaders", Some(header_facts(h)), None),
            Message::ResponseHeaders(h) => ("responseHeaders", Some(header_facts(h)), None),
            Message::RequestBody(b) => ("requestBody", None, Some(b)),
            Message::ResponseBody(b) => ("responseBody", None, Some(b)),
            Message::RequestTrailers(_) => ("requestTrailers", None, None),
            Message::ResponseTrailers(_) => ("responseTrailers", None, None),
        };
        let body = body.map(|b| String::from_utf8_lossy(&b.body).into_owned());
        match phase {
            "requestHeaders" => {
                let headers = headers.clone().unwrap_or_default();
                facts.method = headers.get(":method").cloned().unwrap_or_default();
                facts.path = headers.get(":path").cloned().unwrap_or_default();
                facts.headers = headers;
            }
            "responseHeaders" => {
                facts.status = headers
                    .as_ref()
                    .and_then(|h| h.get(":status"))
                    .and_then(|s| s.parse().ok());
            }
            _ => {}
        }
        if let Some(body) = &body {
            facts.body.clone_from(body);
        }
        hooks.record(
            "extProc",
            json!({
                "phase": phase, "method": facts.method, "path": facts.path,
                "headers": headers, "body": body,
            }),
        );
        let rule = hooks.rule("ext-proc", |r| {
            r["phase"] == phase && holds(&r["when"], &facts)
        });
        let mode = if phase == "requestBody" {
            modes.0
        } else {
            modes.1
        };
        let response = answer(message, headers, rule.unwrap_or(Value::Null), mode);
        let ends = matches!(response.response, Some(Answer::ImmediateResponse(_)));
        if tx.send(Ok(response)).await.is_err() || ends {
            return;
        }
    }
}

fn option(name: &str, value: &str) -> HeaderValueOption {
    HeaderValueOption {
        header: Some(HeaderValue {
            key: name.to_owned(),
            value: String::new(),
            raw_value: value.as_bytes().to_vec(),
        }),
        // OVERWRITE_IF_EXISTS_OR_ADD.
        append_action: 2,
        ..Default::default()
    }
}

fn mutation(
    rule: &Value,
    phase_is_request: bool,
    headers: Option<&BTreeMap<String, String>>,
) -> Option<HeaderMutation> {
    let mut set: Vec<HeaderValueOption> = pairs(&rule["setHeaders"])
        .map(|(k, v)| option(k, v))
        .collect();
    let session = headers.and_then(|h| h.get(SESSION));
    if let (Some(prefix), Some(session)) = (rule["sessionPrefix"].as_str(), session) {
        if phase_is_request {
            if let Some(real) = session.strip_prefix(prefix) {
                set.push(option(SESSION, real));
            }
        } else {
            set.push(option(SESSION, &format!("{prefix}{session}")));
        }
    }
    let remove: Vec<String> = rule["removeHeaders"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    (!set.is_empty() || !remove.is_empty()).then_some(HeaderMutation {
        set_headers: set,
        remove_headers: remove,
    })
}

fn body_response(body: HttpBody, rule: &Value, mode: i32) -> BodyResponse {
    let replaced = rule["replaceBody"].as_str().map(|s| s.as_bytes().to_vec());
    let mutation = if mode == FULL_DUPLEX {
        // Full duplex drops a chunk that isn't sent back.
        Some(Mutation::StreamedResponse(StreamedBodyResponse {
            body: replaced.unwrap_or(body.body),
            end_of_stream: body.end_of_stream,
        }))
    } else {
        replaced.map(Mutation::Body)
    };
    BodyResponse {
        response: Some(CommonResponse {
            body_mutation: mutation.map(|m| BodyMutation { mutation: Some(m) }),
            ..Default::default()
        }),
    }
}

fn headers_response(mutation: Option<HeaderMutation>) -> HeadersResponse {
    HeadersResponse {
        response: Some(CommonResponse {
            header_mutation: mutation,
            ..Default::default()
        }),
    }
}

/// How many answers have carried metadata, for `{n}` in a value.
static METADATA_ANSWERS: AtomicU64 = AtomicU64::new(0);

fn metadata(value: &Value) -> Option<prost_types::Struct> {
    pairs(value).next()?;
    let n = METADATA_ANSWERS.fetch_add(1, Ordering::SeqCst) + 1;
    let fields: BTreeMap<String, prost_types::Value> = pairs(value)
        .map(|(k, v)| {
            let kind = Some(Kind::StringValue(v.replace("{n}", &n.to_string())));
            (k.clone(), prost_types::Value { kind })
        })
        .collect();
    Some(prost_types::Struct { fields })
}

/// The rate-limit service: answers `OK` and records each call.
pub fn rate_limit_service(hooks: Hooks) -> RateLimitServiceServer<Limiter> {
    RateLimitServiceServer::new(Limiter(hooks))
}

pub struct Limiter(Hooks);

#[tonic::async_trait]
impl RateLimitService for Limiter {
    async fn should_rate_limit(
        &self,
        request: tonic::Request<RateLimitRequest>,
    ) -> Result<tonic::Response<RateLimitResponse>, Status> {
        let request = request.into_inner();
        let descriptors: Vec<Value> = request
            .descriptors
            .iter()
            .map(|d| {
                let entries: Vec<Value> = d
                    .entries
                    .iter()
                    .map(|e| json!({ "key": e.key, "value": e.value }))
                    .collect();
                json!({ "entries": entries, "hits_addend": d.hits_addend })
            })
            .collect();
        self.0.record(
            "rls",
            json!({
                "domain": request.domain,
                "hits_addend": request.hits_addend,
                "descriptors": descriptors,
            }),
        );
        Ok(tonic::Response::new(RateLimitResponse {
            overall_code: Code::Ok as i32,
            ..Default::default()
        }))
    }
}

fn answer(
    message: Message,
    headers: Option<BTreeMap<String, String>>,
    rule: Value,
    mode: i32,
) -> ProcessingResponse {
    let immediate = &rule["immediate"];
    if immediate.is_object() {
        let set: Vec<HeaderValueOption> = pairs(&immediate["headers"])
            .map(|(k, v)| option(k, v))
            .collect();
        return ProcessingResponse {
            response: Some(Answer::ImmediateResponse(ImmediateResponse {
                status: Some(HttpStatus {
                    code: immediate["status"]
                        .as_i64()
                        .and_then(|s| i32::try_from(s).ok())
                        .unwrap_or(403),
                }),
                headers: Some(HeaderMutation {
                    set_headers: set,
                    ..Default::default()
                }),
                body: immediate["body"].as_str().unwrap_or_default().into(),
                grpc_status: None,
                details: "scripted".into(),
            })),
            ..Default::default()
        };
    }
    let response = match message {
        Message::RequestHeaders(_) => {
            Answer::RequestHeaders(headers_response(mutation(&rule, true, headers.as_ref())))
        }
        Message::ResponseHeaders(_) => {
            Answer::ResponseHeaders(headers_response(mutation(&rule, false, headers.as_ref())))
        }
        Message::RequestBody(body) => Answer::RequestBody(body_response(body, &rule, mode)),
        Message::ResponseBody(body) => Answer::ResponseBody(body_response(body, &rule, mode)),
        Message::RequestTrailers(_) => Answer::RequestTrailers(TrailersResponse::default()),
        Message::ResponseTrailers(_) => Answer::ResponseTrailers(TrailersResponse::default()),
    };
    ProcessingResponse {
        response: Some(response),
        dynamic_metadata: metadata(&rule["metadata"]),
        ..Default::default()
    }
}
