//! `sekisho-mock-model`: an OpenAI-compatible model for the end-to-end tests.
//!
//! `POST /v1/chat/completions` answers with `x-mock-chunks` chunks (default
//! 20), one every `x-mock-interval-ms` (default 1000), and reports
//! usage: 1000 prompt tokens and one completion token per chunk. With
//! `"stream": true` it streams server-sent events ending in `[DONE]`;
//! otherwise it answers one JSON body with the same usage. The answer names
//! the requested model, or `x-mock-model` when given (as providers report a
//! dated model name). `x-mock-usage: none` leaves the usage out, as a host
//! that never reports it does: a stream's last chunk, or the body's `usage`.
//! `x-mock-usage: running` puts the usage so far in every chunk as well, as
//! vLLM does with `continuous_usage_stats`.
//! `x-mock-encoding: gzip` compresses the JSON body.
//! `x-mock-status: n` answers status `n` with an OpenAI error instead, as a
//! provider that refuses the request does.
//!
//! `POST /v1/messages` answers like Anthropic's Messages API, with the same
//! chunks, interval and usage. With `"stream": true` it streams Anthropic's
//! events: `message_start` (with the prompt's usage), one
//! `content_block_delta` per chunk, then `message_delta` (with the output
//! count) and `message_stop`. `x-mock-error-after: n` ends the stream after
//! `n` deltas with an `overloaded_error` event, as a provider that fails
//! mid-answer does.
//!
//! `POST /anthropic/v1/messages` (a host serving Messages under its own
//! path) answers like `/v1/messages`, and `POST /v1/messages/count_tokens`
//! answers `{"input_tokens": 1000}`.
//!
//! `POST /v1/responses` answers like OpenAI's Responses API, with the same
//! chunks, interval and usage: one JSON body, or with `"stream": true`
//! `response.created`, one `response.output_text.delta` per chunk, then
//! `response.completed` with the usage.
//!
//! Gemini: `POST /v1beta/models/{model}:{action}` answers
//! `generateContent` (one JSON body), `streamGenerateContent` (server-sent
//! events with `alt=sse`, `usageMetadata` in each chunk and `finishReason`
//! on the last) and `countTokens` (`{"totalTokens": 1000}`). Gemini's
//! OpenAI-compatible endpoint, `POST /v1beta/openai/chat/completions`,
//! answers like `/v1/chat/completions`.
//!
//! `x-mock-cached: n` makes `n` of the 1000 prompt tokens cache reads, in
//! each format's own convention: Chat Completions
//! `prompt_tokens_details.cached_tokens` within `prompt_tokens`; Messages
//! `cache_read_input_tokens` beside `input_tokens = 1000 - n`; Responses
//! `input_tokens_details.cached_tokens` within `input_tokens`; Gemini
//! `cachedContentTokenCount` within `promptTokenCount`.
//!
//! Azure's `v1` paths, `POST /openai/v1/chat/completions` and
//! `POST /openai/v1/responses`, answer like `/v1/chat/completions` and
//! `/v1/responses`.
//!
//! Bedrock's Converse API: `POST /model/{model}/converse` answers one JSON
//! body, and `POST /model/{model}/converse-stream` streams AWS event-stream
//! messages (`messageStart`, one `contentBlockDelta` per chunk,
//! `contentBlockStop`, `messageStop`, then `metadata` with the usage), with
//! the same chunks, interval and usage.
//!
//! Catalogs (plan 3): the mock also serves Git over smart HTTP at
//! `/git/<repo>.git` (`POST /_git/{repo}/commit` with `{"files": {path:
//! text}, "remove": [path], "message"}` commits to `main`, making the repo
//! when new), a container registry at `/v2/` (`PUT /_registry/{repo}/{tag}`
//! with `{"digest"}` sets a tag), A2A agents' cards at `/a2a/` (`PUT
//! /_cards/{agent}` with the card sets `<agent>/.well-known/agent-card.json`)
//! and GitHub's API for Git mode at `/repos/` over those repositories
//! (`POST /_github/{owner}/{repo}/pulls/{n}/merge` merges a pull request).
//! Packages (plan 4): an npm registry at `/npm/` and a Python index at
//! `/simple/`, each version with the publish time a test gives it
//! ([`packages`]). None of these is recorded.
//!
//! A model whose name starts with `quick-` answers 2 chunks 5 ms apart
//! unless the headers say otherwise, since a real coding tool can't send
//! them.
//!
//! A model whose name starts with `caller-` calls tools, in Messages,
//! Responses and Gemini's `generateContent`: a prompt holding
//! `E2ECALL:<tool>:<base64url JSON arguments>` makes it call the offered tool
//! named `<tool>` (or ending with it), and it then says what the tool said
//! ([`caller`]). Each request's `GET /_requests` entry lists the tools it
//! offered, as `tools`.
//!
//! MCP (plan 5): the mock MCP servers and their authorization server
//! ([`mcp_server`], [`upstream_oauth`]), which keep their own request log.
//! With `MOCK_HOOKS_HTTP` and `MOCK_HOOKS_GRPC` set, the same binary serves
//! the stand-in gateway hooks ([`stand_in_hooks`]) on those addresses.
//!
//! TLS (plan 5b): a second listener, `MOCK_TLS_LISTEN` (default
//! `0.0.0.0:8443`), reads the ClientHello of whoever connects over `https://`,
//! records what it offered (SNI, key exchange groups, key shares) and closes
//! the connection: it never finishes a handshake. `GET /_tls/hellos` lists
//! the last 100 ([`tls_hello`]).
//!
//! An OTLP trace sink (plan 6, task 2): OTLP/gRPC on `MOCK_OTLP_GRPC_LISTEN`
//! (default `0.0.0.0:4317`) and OTLP/HTTP at `POST /v1/traces`. `GET
//! /_otlp/received` lists each export with its headers and every span's
//! attributes, and `DELETE /_otlp/received` empties the list ([`otlp`]).
//!
//! Receivers of webhooks (plan 6, task 14): `POST /_webhooks/{answer}/{test}`
//! answers as asked, and `GET /_webhooks/{test}` lists what came
//! ([`webhooks`]).
//!
//! Every other path answers 200 `{"mock": "unrouted"}`, so a request that
//! should never have reached the provider is visible. Every request except
//! `/_…` and `/healthz` is recorded: `GET /_requests` lists them (method, raw
//! path and query, headers, the body's `model`, and the `e2emark…` markers
//! the body holds, never the body itself) and `GET /_last_headers` returns
//! the last one's headers,
//! so a test can check what reached the provider. A chat completions or
//! Converse stream sent with `x-mock-stream-id` records how it ended:
//! `GET /_streams` lists `{"id", "sent", "of", "closed"}`, where `closed`
//! means the connection closed before the stream's last event, after
//! `sent` of its `of` answer chunks. Listens on `MOCK_LISTEN`
//! (default `0.0.0.0:8000`) with `TCP_NODELAY` on.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::Path;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::serve::ListenerExt;
use axum::{Json, Router};
use sekisho_testkit::git_http::{self, Repo};
use sekisho_testkit::stand_in_hooks::{self, Hooks};
use sekisho_testkit::{
    a2a_agent, agents, caller, eventstream, github, mcp_server, otlp, packages, registry,
    tls_hello, upstream_oauth, webhooks,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

/// Every request received, oldest first.
type Seen = Arc<Mutex<Vec<Value>>>;

#[tokio::main]
async fn main() {
    let addr = std::env::var("MOCK_LISTEN").unwrap_or_else(|_| "0.0.0.0:8000".into());
    let seen: Seen = Arc::default();
    stand_in_hooks_from_env().await;
    let hellos = tls_hello::Hellos::default();
    let tls_addr = std::env::var("MOCK_TLS_LISTEN").unwrap_or_else(|_| "0.0.0.0:8443".into());
    let tls_listener = tokio::net::TcpListener::bind(&tls_addr)
        .await
        .unwrap_or_else(|e| panic!("cannot listen on {tls_addr}: {e}"));
    tokio::spawn(tls_hello::serve(tls_listener, hellos.clone()));
    let sink = otlp::Sink::default();
    otlp_grpc_from_env(&sink);
    let oauth = upstream_oauth::OAuth::default();
    let catalog = Catalog::new();
    let (github_router, _) = github::router(catalog.root.clone());
    let outside = Router::new()
        .merge(git_http::serve(catalog.root.clone()))
        .merge(registry::router(catalog.images.clone(), false))
        .merge(agents::router(catalog.cards.clone()))
        .merge(github_router)
        .merge(packages::router(packages::Packages::default()))
        .merge(
            Router::new()
                .route("/_git/{repo}/commit", post(git_commit))
                .route("/_registry/{*path}", put(set_image))
                .route("/_cards/{agent}", put(set_card))
                .with_state(catalog),
        );
    let app = Router::new()
        .route("/v1/chat/completions", post(completions))
        .route("/v1/messages", post(messages))
        .route("/v1/messages/count_tokens", post(count_tokens))
        .route("/anthropic/v1/messages", post(messages))
        .route("/v1/responses", post(responses))
        .route("/v1beta/models/{call}", post(gemini))
        .route("/v1beta/openai/chat/completions", post(completions))
        .route("/openai/v1/chat/completions", post(completions))
        .route("/openai/v1/responses", post(responses))
        .route("/model/{model}/converse", post(converse))
        .route("/model/{model}/converse-stream", post(converse_stream))
        .route("/_requests", get(requests))
        .route("/_last_headers", get(last_headers))
        .route("/_streams", get(streams))
        .route("/healthz", get(|| async { "ok" }))
        .with_state(seen.clone())
        .merge(outside)
        .merge(mcp_server::router(oauth.clone()))
        .merge(a2a_agent::router())
        .merge(tls_hello::router(hellos))
        .merge(sink.router())
        .merge(upstream_oauth::router(oauth))
        .merge(webhooks::router())
        .fallback(unrouted)
        .layer(middleware::from_fn_with_state(seen, record));
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("cannot listen on {addr}: {e}"))
        .tap_io(|tcp| {
            // Without it, small SSE writes wait for ACKs (the spike's 40 ms).
            let _ = tcp.set_nodelay(true);
        });
    println!("sekisho-mock-model listening on {addr}");
    axum::serve(listener, app).await.expect("serve");
}

/// Serves the OTLP/gRPC sink. A port that can't be bound is reported and
/// left out: the mock's other work doesn't depend on it.
fn otlp_grpc_from_env(sink: &otlp::Sink) {
    let addr = std::env::var("MOCK_OTLP_GRPC_LISTEN").unwrap_or_else(|_| "0.0.0.0:4317".into());
    let Ok(addr) = addr.parse::<std::net::SocketAddr>() else {
        eprintln!("no OTLP/gRPC sink: {addr} is not an address");
        return;
    };
    let service = sink.grpc_service();
    tokio::spawn(async move {
        if let Err(e) = tonic::transport::Server::builder()
            .add_service(service)
            .serve(addr)
            .await
        {
            eprintln!("no OTLP/gRPC sink on {addr}: {e}");
        }
    });
}

/// Serves the stand-in hooks when both of their addresses are set.
async fn stand_in_hooks_from_env() {
    let (Ok(http), Ok(grpc)) = (
        std::env::var("MOCK_HOOKS_HTTP"),
        std::env::var("MOCK_HOOKS_GRPC"),
    ) else {
        return;
    };
    let hooks = Hooks::default();
    let listener = tokio::net::TcpListener::bind(&http)
        .await
        .unwrap_or_else(|e| panic!("cannot listen on {http}: {e}"));
    let app = stand_in_hooks::http_router(hooks.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve hooks") });
    let grpc = grpc.parse().expect("MOCK_HOOKS_GRPC is an address");
    tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(stand_in_hooks::rate_limit_service(hooks.clone()))
            .add_service(stand_in_hooks::ext_proc_service(hooks))
            .serve(grpc)
            .await
            .expect("serve ext_proc");
    });
}

/// Models whose name starts with this answer at once: real coding tools
/// can't send `x-mock-chunks` or `x-mock-interval-ms`.
const QUICK: &str = "quick-";

/// `x-mock-chunks`, else 2 for a quick model and 20 for others.
fn chunks(headers: &HeaderMap, model: &str) -> u64 {
    let default = if model.starts_with(QUICK) { 2 } else { 20 };
    header_number(headers, "x-mock-chunks", default)
}

/// `x-mock-interval-ms`, else 5 ms for a quick model and 1 s for others.
fn interval(headers: &HeaderMap, model: &str) -> Duration {
    let default = if model.starts_with(QUICK) { 5 } else { 1000 };
    Duration::from_millis(header_number(headers, "x-mock-interval-ms", default))
}

fn header_number(headers: &HeaderMap, name: &str, default: u64) -> u64 {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

async fn record(State(seen): State<Seen>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    // What catalogs reach (Git, the registry, cards, GitHub) is not a
    // provider's request.
    let catalog = [
        "/git/",
        "/v2/",
        "/a2a/",
        "/repos/",
        "/token",
        "/npm/",
        "/simple/",
        "/files/",
        "/mcp/",
        "/mcp-requests/",
        "/mcp-tools/",
        "/v1/traces",
        "/upstream-oauth/",
        "/.well-known/",
    ]
    .iter()
    .any(|p| path.starts_with(p));
    if path.starts_with("/_") || path == "/healthz" || catalog {
        return next.run(req).await;
    }
    {
        let headers: BTreeMap<String, String> = req
            .headers()
            .iter()
            .map(|(k, v)| {
                (
                    k.to_string(),
                    String::from_utf8_lossy(v.as_bytes()).into_owned(),
                )
            })
            .collect();
        let path_and_query = req
            .uri()
            .path_and_query()
            .map_or(path, |p| p.as_str())
            .to_owned();
        let method = req.method().as_str().to_owned();
        // The body is read for its model and markers only, never kept.
        let (parts, body) = req.into_parts();
        let Ok(bytes) = axum::body::to_bytes(body, 64 << 20).await else {
            return axum::http::StatusCode::PAYLOAD_TOO_LARGE.into_response();
        };
        let parsed = serde_json::from_slice::<Value>(&bytes).ok();
        let model = parsed
            .as_ref()
            .and_then(|v| v["model"].as_str().map(str::to_owned));
        // The names of the tools the request offers, never their schemas.
        let tools = parsed.as_ref().map(caller::offered).unwrap_or_default();
        seen.lock().unwrap().push(json!({
            "method": method,
            "path": path_and_query,
            "headers": headers,
            "model": model,
            "markers": markers(&bytes),
            "tools": tools,
        }));
        let req = Request::from_parts(parts, Body::from(bytes));
        next.run(req).await
    }
}

/// What starts a test's marker in a request body (`e2emark` and letters or
/// digits), so a test sees that its text reached the model without the
/// mock keeping the body.
const MARKER: &[u8] = b"e2emark";

/// The markers in `body`, sorted, each once. JSON escapes nothing in them.
fn markers(body: &[u8]) -> Vec<String> {
    let mut found = std::collections::BTreeSet::new();
    let mut at = 0;
    while let Some(i) = body[at..].windows(MARKER.len()).position(|w| w == MARKER) {
        let start = at + i;
        let end = body[start + MARKER.len()..]
            .iter()
            .position(|b| !b.is_ascii_alphanumeric())
            .map_or(body.len(), |n| start + MARKER.len() + n);
        found.insert(String::from_utf8_lossy(&body[start..end]).into_owned());
        at = end.max(start + 1);
    }
    found.into_iter().collect()
}

async fn requests(State(seen): State<Seen>) -> Json<Vec<Value>> {
    Json(seen.lock().unwrap().clone())
}

async fn last_headers(State(seen): State<Seen>) -> Json<Value> {
    let seen = seen.lock().unwrap();
    Json(seen.last().map_or(json!({}), |r| r["headers"].clone()))
}

/// How each stream sent with `x-mock-stream-id` ended, oldest first.
static STREAMS: Mutex<Vec<Value>> = Mutex::new(Vec::new());

async fn streams() -> Json<Vec<Value>> {
    Json(STREAMS.lock().unwrap().clone())
}

/// The `x-mock-stream-id` a stream's end is recorded under.
fn stream_id(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-mock-stream-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

/// Records that the stream `id` ended after `sent` of `of` chunks, with its
/// connection `closed` before its last event or not.
fn stream_ended(id: &Option<String>, sent: u64, of: u64, closed: bool) {
    if let Some(id) = id {
        STREAMS
            .lock()
            .unwrap()
            .push(json!({ "id": id, "sent": sent, "of": of, "closed": closed }));
    }
}

async fn unrouted() -> Json<Value> {
    Json(json!({ "mock": "unrouted" }))
}

/// The prompt's tokens that are cache reads (`x-mock-cached`), at most all
/// 1000.
fn cached(headers: &HeaderMap) -> u64 {
    header_number(headers, "x-mock-cached", 0).min(PROMPT)
}

/// The prompt's tokens in every answer.
const PROMPT: u64 = 1000;

/// A server-sent event stream fed by a task.
fn sse(rx: mpsc::Receiver<Result<Bytes, Infallible>>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from_stream(ReceiverStream::new(rx)),
    )
        .into_response()
}

async fn count_tokens() -> Json<Value> {
    Json(json!({ "input_tokens": PROMPT }))
}

/// Responses' usage for the prompt, `cached` of it read from the cache, and
/// one output token per chunk.
fn responses_usage(cached: u64, chunks: u64) -> Value {
    json!({
        "input_tokens": PROMPT,
        "input_tokens_details": { "cached_tokens": cached },
        "output_tokens": chunks,
        "output_tokens_details": { "reasoning_tokens": 0 },
        "total_tokens": PROMPT + chunks,
    })
}

/// A Responses API `response` object.
fn response_object(model: &str, status: &str, text: Option<&str>, usage: Value) -> Value {
    let output = match text {
        Some(text) => json!([{
            "type": "message", "id": "msg_mock", "status": "completed", "role": "assistant",
            "content": [{ "type": "output_text", "text": text, "annotations": [] }],
        }]),
        None => json!([]),
    };
    json!({
        "id": "resp_mock", "object": "response", "created_at": 0, "status": status,
        "model": model, "output": output, "usage": usage,
        "error": null, "incomplete_details": null,
    })
}

async fn responses(headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let model = body["model"].as_str().unwrap_or("mock-model").to_owned();
    if model.starts_with(caller::PREFIX) {
        let stream = body["stream"].as_bool() == Some(true);
        return caller::responses(&model, stream, &caller::answer(&body).await);
    }
    let chunks = chunks(&headers, &model);
    let cached = cached(&headers);
    if body["stream"].as_bool() != Some(true) {
        let text: String = (0..chunks).map(|i| format!("t{i} ")).collect();
        let usage = responses_usage(cached, chunks);
        return Json(response_object(&model, "completed", Some(&text), usage)).into_response();
    }

    let interval = interval(&headers, &model);
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(4);
    tokio::spawn(async move {
        let mut sequence = 0u64;
        let mut event = |name: &str, mut value: Value| {
            value["type"] = json!(name);
            value["sequence_number"] = json!(sequence);
            sequence += 1;
            Ok(Bytes::from(format!("event: {name}\ndata: {value}\n\n")))
        };
        let created = response_object(&model, "in_progress", None, Value::Null);
        if tx
            .send(event("response.created", json!({ "response": created })))
            .await
            .is_err()
        {
            return;
        }
        let mut text = String::new();
        for i in 0..chunks {
            tokio::time::sleep(interval).await;
            let delta = format!("t{i} ");
            text.push_str(&delta);
            let value = json!({
                "item_id": "msg_mock", "output_index": 0, "content_index": 0,
                "delta": delta, "logprobs": [],
            });
            if tx
                .send(event("response.output_text.delta", value))
                .await
                .is_err()
            {
                return; // the client went away
            }
        }
        let usage = responses_usage(cached, chunks);
        let done = response_object(&model, "completed", Some(&text), usage);
        let _ = tx
            .send(event("response.completed", json!({ "response": done })))
            .await;
    });
    sse(rx)
}

/// Gemini's usage for the prompt, `cached` of it from the cache, and
/// `output` answer tokens.
fn gemini_usage(cached: u64, output: u64) -> Value {
    let mut usage = json!({
        "promptTokenCount": PROMPT,
        "candidatesTokenCount": output,
        "totalTokenCount": PROMPT + output,
    });
    if cached > 0 {
        usage["cachedContentTokenCount"] = json!(cached);
    }
    usage
}

/// One Gemini answer chunk: `text`, and `finishReason` when `last`.
fn gemini_chunk(model: &str, text: &str, last: bool, usage: Value) -> Value {
    let mut candidate = json!({
        "content": { "role": "model", "parts": [{ "text": text }] },
        "index": 0,
    });
    if last {
        candidate["finishReason"] = json!("STOP");
    }
    json!({ "candidates": [candidate], "usageMetadata": usage, "modelVersion": model })
}

/// `{model}:{action}`: `generateContent`, `streamGenerateContent` or
/// `countTokens`.
async fn gemini(
    axum::extract::Path(call): axum::extract::Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some((model, action)) = call.split_once(':') else {
        return unrouted().await.into_response();
    };
    let model = model.to_owned();
    if model.starts_with(caller::PREFIX) && action.ends_with("enerateContent") {
        let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let stream = action == "streamGenerateContent";
        return caller::gemini(&model, stream, &caller::answer(&body).await);
    }
    let chunks = chunks(&headers, &model);
    let cached = cached(&headers);
    match action {
        "countTokens" => Json(json!({ "totalTokens": PROMPT })).into_response(),
        "generateContent" => {
            let text: String = (0..chunks).map(|i| format!("t{i} ")).collect();
            Json(gemini_chunk(
                &model,
                &text,
                true,
                gemini_usage(cached, chunks),
            ))
            .into_response()
        }
        "streamGenerateContent" => {
            let interval = interval(&headers, &model);
            let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(4);
            tokio::spawn(async move {
                for i in 0..chunks {
                    tokio::time::sleep(interval).await;
                    let last = i + 1 == chunks;
                    let chunk =
                        gemini_chunk(&model, &format!("t{i} "), last, gemini_usage(cached, i + 1));
                    if tx
                        .send(Ok(Bytes::from(format!("data: {chunk}\r\n\r\n"))))
                        .await
                        .is_err()
                    {
                        return; // the client went away
                    }
                }
            });
            sse(rx)
        }
        _ => unrouted().await.into_response(),
    }
}

async fn messages(headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let model = body["model"].as_str().unwrap_or("mock-model").to_owned();
    if model.starts_with(caller::PREFIX) {
        let stream = body["stream"].as_bool() == Some(true);
        return caller::anthropic(&model, stream, &caller::answer(&body).await);
    }
    let chunks = chunks(&headers, &model);
    let cached = cached(&headers);
    if body["stream"].as_bool() != Some(true) {
        let text: String = (0..chunks).map(|i| format!("t{i} ")).collect();
        return Json(json!({
            "id": "msg_mock",
            "type": "message",
            "role": "assistant",
            "model": model,
            "content": [{ "type": "text", "text": text }],
            "stop_reason": "end_turn",
            "stop_sequence": null,
            "usage": {
                "input_tokens": PROMPT - cached, "cache_read_input_tokens": cached,
                "output_tokens": chunks,
            },
        }))
        .into_response();
    }

    let interval = interval(&headers, &model);
    let error_after = headers
        .get("x-mock-error-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(4);
    tokio::spawn(async move {
        let event =
            |name: &str, value: Value| Ok(Bytes::from(format!("event: {name}\ndata: {value}\n\n")));
        let start = json!({
            "type": "message_start",
            "message": {
                "id": "msg_mock", "type": "message", "role": "assistant", "model": model,
                "content": [], "stop_reason": null, "stop_sequence": null,
                "usage": {
                    "input_tokens": PROMPT - cached, "cache_read_input_tokens": cached,
                    "output_tokens": 1,
                },
            },
        });
        let block = json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } });
        for (name, value) in [("message_start", start), ("content_block_start", block)] {
            if tx.send(event(name, value)).await.is_err() {
                return;
            }
        }
        for i in 0..chunks {
            tokio::time::sleep(interval).await;
            let delta = json!({
                "type": "content_block_delta", "index": 0,
                "delta": { "type": "text_delta", "text": format!("t{i} ") },
            });
            if tx.send(event("content_block_delta", delta)).await.is_err() {
                return; // the client went away
            }
            if error_after == Some(i + 1) {
                let error = json!({ "type": "error", "error": { "type": "overloaded_error", "message": "Overloaded" } });
                let _ = tx.send(event("error", error)).await;
                return;
            }
        }
        for (name, value) in [
            (
                "content_block_stop",
                json!({ "type": "content_block_stop", "index": 0 }),
            ),
            (
                "message_delta",
                json!({
                    "type": "message_delta",
                    "delta": { "stop_reason": "end_turn", "stop_sequence": null },
                    "usage": { "output_tokens": chunks },
                }),
            ),
            ("message_stop", json!({ "type": "message_stop" })),
        ] {
            if tx.send(event(name, value)).await.is_err() {
                return;
            }
        }
    });
    (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from_stream(ReceiverStream::new(rx)),
    )
        .into_response()
}

async fn completions(headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let status = u16::try_from(header_number(&headers, "x-mock-status", 200)).ok();
    if let Some(status) = status.and_then(|s| axum::http::StatusCode::from_u16(s).ok())
        && !status.is_success()
    {
        let error = json!({ "message": "refused", "type": "mock_error", "code": null });
        return (status, Json(json!({ "error": error }))).into_response();
    }
    let asked = body["model"].as_str().unwrap_or("mock-model");
    let chunks = chunks(&headers, asked);
    let interval = interval(&headers, asked);
    let model = headers
        .get("x-mock-model")
        .and_then(|v| v.to_str().ok())
        .or(body["model"].as_str())
        .unwrap_or("mock-model")
        .to_owned();
    let mut usage = json!({
        "prompt_tokens": PROMPT,
        "completion_tokens": chunks,
        "total_tokens": PROMPT + chunks,
    });
    let cached = cached(&headers);
    if cached > 0 {
        usage["prompt_tokens_details"] = json!({ "cached_tokens": cached });
    }
    let reports = |mode: &[u8]| {
        headers
            .get("x-mock-usage")
            .is_some_and(|v| v.as_bytes() == mode)
    };
    let (unreported, running) = (reports(b"none"), reports(b"running"));
    if body["stream"].as_bool() != Some(true) {
        let text: String = (0..chunks).map(|i| format!("t{i} ")).collect();
        let mut answer = json!({
            "id": "mock",
            "object": "chat.completion",
            "created": 0,
            "model": model,
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": text },
                "finish_reason": "stop",
            }],
        });
        if !unreported {
            answer["usage"] = usage;
        }
        if headers.get("x-mock-encoding").is_none_or(|v| v != "gzip") {
            return Json(answer).into_response();
        }
        let headers = [
            (header::CONTENT_TYPE, "application/json"),
            (header::CONTENT_ENCODING, "gzip"),
        ];
        return (headers, packages::gzip(answer.to_string().as_bytes())).into_response();
    }

    let id = stream_id(&headers);
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(4);
    tokio::spawn(async move {
        let event = |value: Value| Ok(Bytes::from(format!("data: {value}\n\n")));
        let chunk = |delta: Value, finish: Value| {
            json!({
                "id": "mock",
                "object": "chat.completion.chunk",
                "created": 0,
                "model": model,
                "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }],
            })
        };
        for i in 0..chunks {
            tokio::time::sleep(interval).await;
            let mut content = chunk(json!({ "content": format!("t{i} ") }), Value::Null);
            if running {
                content["usage"] = usage.clone();
                content["usage"]["completion_tokens"] = json!(i + 1);
                content["usage"]["total_tokens"] = json!(PROMPT + i + 1);
            }
            if tx.send(event(content)).await.is_err() {
                stream_ended(&id, i, chunks, true);
                return; // the client went away
            }
        }
        let mut last = chunk(json!({}), json!("stop"));
        if running {
            last["usage"] = usage.clone();
        }
        let mut closed = tx.send(event(last)).await.is_err();
        if !unreported {
            let mut with_usage = chunk(json!({}), Value::Null);
            with_usage["choices"] = json!([]);
            with_usage["usage"] = usage;
            closed |= tx.send(event(with_usage)).await.is_err();
        }
        closed |= tx
            .send(Ok(Bytes::from_static(b"data: [DONE]\n\n")))
            .await
            .is_err();
        stream_ended(&id, chunks, chunks, closed);
    });
    (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from_stream(ReceiverStream::new(rx)),
    )
        .into_response()
}

/// Converse's usage for 1000 input tokens and one output token per chunk.
fn converse_usage(chunks: u64) -> Value {
    json!({ "inputTokens": 1000, "outputTokens": chunks, "totalTokens": 1000 + chunks })
}

async fn converse(headers: HeaderMap) -> Json<Value> {
    let chunks = header_number(&headers, "x-mock-chunks", 20);
    let text: String = (0..chunks).map(|i| format!("t{i} ")).collect();
    Json(json!({
        "output": { "message": { "role": "assistant", "content": [{ "text": text }] } },
        "stopReason": "end_turn",
        "usage": converse_usage(chunks),
        "metrics": { "latencyMs": 1 },
    }))
}

async fn converse_stream(headers: HeaderMap) -> Response {
    let chunks = header_number(&headers, "x-mock-chunks", 20);
    let interval = Duration::from_millis(header_number(&headers, "x-mock-interval-ms", 1000));
    let id = stream_id(&headers);
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(4);
    tokio::spawn(async move {
        let event = |kind: &str, value: Value| {
            Ok(Bytes::from(eventstream::frame(
                kind,
                value.to_string().as_bytes(),
            )))
        };
        if tx
            .send(event("messageStart", json!({ "role": "assistant" })))
            .await
            .is_err()
        {
            stream_ended(&id, 0, chunks, true);
            return;
        }
        for i in 0..chunks {
            tokio::time::sleep(interval).await;
            let delta = json!({ "contentBlockIndex": 0, "delta": { "text": format!("t{i} ") } });
            if tx.send(event("contentBlockDelta", delta)).await.is_err() {
                stream_ended(&id, i, chunks, true);
                return; // the client went away
            }
        }
        for (kind, value) in [
            ("contentBlockStop", json!({ "contentBlockIndex": 0 })),
            ("messageStop", json!({ "stopReason": "end_turn" })),
            (
                "metadata",
                json!({ "usage": converse_usage(chunks), "metrics": { "latencyMs": 1 } }),
            ),
        ] {
            if tx.send(event(kind, value)).await.is_err() {
                stream_ended(&id, chunks, chunks, true);
                return;
            }
        }
        stream_ended(&id, chunks, chunks, false);
    });
    (
        [(header::CONTENT_TYPE, "application/vnd.amazon.eventstream")],
        Body::from_stream(ReceiverStream::new(rx)),
    )
        .into_response()
}

/// What the mock serves to catalog syncs, and what tests change in it.
#[derive(Clone)]
struct Catalog {
    root: std::path::PathBuf,
    repos: Arc<Mutex<std::collections::HashMap<String, Repo>>>,
    images: Arc<Mutex<std::collections::HashMap<String, String>>>,
    cards: Arc<Mutex<std::collections::HashMap<String, Value>>>,
}

impl Catalog {
    fn new() -> Self {
        let root = std::env::temp_dir().join("sekisho-mock-git");
        std::fs::create_dir_all(&root).expect("make the Git folder");
        Self {
            root,
            repos: Arc::default(),
            images: Arc::default(),
            cards: Arc::default(),
        }
    }
}

fn plain_name(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// Commits `files` and removes `remove` on the repository's `main`.
async fn git_commit(
    State(c): State<Catalog>,
    Path(repo): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if !plain_name(&repo) {
        return (axum::http::StatusCode::BAD_REQUEST, "bad repository name").into_response();
    }
    let files: Vec<(String, String)> = body["files"]
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
                .collect()
        })
        .unwrap_or_default();
    let remove: Vec<String> = body["remove"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let message = body["message"].as_str().unwrap_or("commit").to_owned();
    let commit = tokio::task::spawn_blocking(move || {
        let mut repos = c.repos.lock().unwrap();
        let r = repos
            .entry(repo.clone())
            .or_insert_with(|| Repo::create(&c.root, &repo));
        let mut commit = String::new();
        if !files.is_empty() || remove.is_empty() {
            let files: Vec<(&str, &[u8])> = files
                .iter()
                .map(|(p, t)| (p.as_str(), t.as_bytes()))
                .collect();
            commit = r.commit(&files, &message);
        }
        if !remove.is_empty() {
            let paths: Vec<&str> = remove.iter().map(String::as_str).collect();
            commit = r.remove(&paths, &message);
        }
        commit
    })
    .await
    .expect("commit");
    Json(json!({ "commit": commit })).into_response()
}

/// `PUT /_registry/<repo>/<tag>` with `{"digest"}`.
async fn set_image(
    State(c): State<Catalog>,
    Path(path): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let (Some((repo, tag)), Some(digest)) = (path.rsplit_once('/'), body["digest"].as_str()) else {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            "use /_registry/<repo>/<tag>",
        )
            .into_response();
    };
    c.images
        .lock()
        .unwrap()
        .insert(format!("{repo}:{tag}"), digest.to_owned());
    Json(json!({ "ok": true })).into_response()
}

/// `PUT /_cards/<agent>` with the card, served at its v1.0 path.
async fn set_card(
    State(c): State<Catalog>,
    Path(agent): Path<String>,
    Json(card): Json<Value>,
) -> Response {
    c.cards
        .lock()
        .unwrap()
        .insert(format!("{agent}/.well-known/agent-card.json"), card);
    Json(json!({ "ok": true })).into_response()
}
