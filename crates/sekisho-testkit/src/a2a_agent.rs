//! Mock A2A agents at `POST /a2a/{agent}` (the same path their cards are
//! served under, see [`crate::agents`]): JSON-RPC over HTTP in both of the
//! protocol's shapes, picked by the method's name. v1.0 has `SendMessage`,
//! `SendStreamingMessage`, `GetTask`, `CancelTask` and `SubscribeToTask`;
//! v0.3 has `message/send`, `message/stream`, `tasks/get`, `tasks/cancel`
//! and `tasks/resubscribe`.
//!
//! Each agent keeps its own tasks. A message makes a task (or continues the
//! one its `taskId` names, or fails with `-32001` when there is none) and
//! gets a context ID if it brings none. The first text part of the message
//! picks what happens:
//!
//! - `stream:N` (streaming methods): the task, then `N` status updates 200
//!   ms apart, the last one final. The default is 3. The kinds below that
//!   say something (`say:`, `done:`, `needs:`, `fail:`, `data`, `files`,
//!   `big:`) stream as the default, and end with what they say instead of
//!   a final status update.
//! - `forever` (streaming methods): the task, then an update every 200 ms
//!   until the caller hangs up.
//! - `drop` (streaming methods): the task and one update, then the
//!   connection breaks without a final event.
//! - `say:X`: a message that says X, with no task (non-streaming).
//! - `done:X`: a completed task whose artifact says X.
//! - `needs:X`: an `input-required` task whose status message says X.
//! - `fail:X`: a failed task whose status message says X.
//! - `data`: a completed task whose artifact is the data `{"k": 1}`.
//! - `files`: a completed task whose artifact holds files: an `https` URL, an
//!   `http` one, `file:`, `javascript:` and `data:` ones, a 10-byte file and
//!   a 300 KiB one.
//! - `big:N`: a completed task whose artifact is `N` bytes of text.
//! - anything else: one answer, a completed task with nothing in it.
//!
//! A task keeps the text it was made with, so `GetTask` answers as the
//! message did (the `forever` kind and the rest answer "completed").
//!
//! `GET /a2a-requests/{agent}` lists what reached the agent: method, path,
//! headers and body, and `{"stream_closed": n}` entries for streams the
//! caller hung up (`n` events were sent).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};
use tokio::sync::mpsc;

const INTERVAL: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Version {
    V03,
    V10,
}

/// `(agent, task id)` to the task's context ID and the text it began with.
type Tasks = Arc<Mutex<HashMap<(String, String), (String, String)>>>;

#[derive(Clone, Default)]
struct Agents {
    tasks: Tasks,
    log: Arc<Mutex<HashMap<String, Vec<Value>>>>,
    next: Arc<AtomicU64>,
}

/// The mock agents and their request log.
pub fn router() -> Router {
    Router::new()
        .route("/a2a/{*path}", post(call))
        .route("/a2a-requests/{name}", get(requests))
        .with_state(Agents::default())
}

async fn requests(State(agents): State<Agents>, Path(name): Path<String>) -> Json<Vec<Value>> {
    Json(
        agents
            .log
            .lock()
            .unwrap()
            .get(&name)
            .cloned()
            .unwrap_or_default(),
    )
}

fn headers_json(headers: &HeaderMap) -> Value {
    let mut map = serde_json::Map::new();
    for (name, value) in headers {
        map.insert(
            name.as_str().to_owned(),
            Value::String(String::from_utf8_lossy(value.as_bytes()).into_owned()),
        );
    }
    Value::Object(map)
}

fn version_of(method: &str) -> Option<Version> {
    match method {
        "SendMessage" | "SendStreamingMessage" | "GetTask" | "CancelTask" | "SubscribeToTask" => {
            Some(Version::V10)
        }
        "message/send" | "message/stream" | "tasks/get" | "tasks/cancel" | "tasks/resubscribe" => {
            Some(Version::V03)
        }
        _ => None,
    }
}

fn state_name(version: Version, state: &str) -> String {
    match version {
        Version::V10 => format!("TASK_STATE_{}", state.to_ascii_uppercase()),
        Version::V03 => state.to_ascii_lowercase(),
    }
}

fn task(version: Version, id: &str, context: &str, state: &str) -> Value {
    let status = json!({ "state": state_name(version, state) });
    match version {
        Version::V10 => json!({ "id": id, "contextId": context, "status": status }),
        Version::V03 => {
            json!({ "kind": "task", "id": id, "contextId": context, "status": status })
        }
    }
}

/// A task as the answer to a send: wrapped in v1.0.
fn task_result(version: Version, id: &str, context: &str, state: &str) -> Value {
    let task = task(version, id, context, state);
    match version {
        Version::V10 => json!({ "task": task }),
        Version::V03 => task,
    }
}

fn text_part(version: Version, text: &str) -> Value {
    match version {
        Version::V10 => json!({ "text": text }),
        Version::V03 => json!({ "kind": "text", "text": text }),
    }
}

fn url_part(version: Version, url: &str, name: &str) -> Value {
    match version {
        Version::V10 => json!({ "url": url, "filename": name, "mediaType": "text/plain" }),
        Version::V03 => json!({ "kind": "file", "file": {
            "uri": url, "name": name, "mimeType": "text/plain",
        } }),
    }
}

fn bytes_part(version: Version, size: usize, name: &str) -> Value {
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(vec![b'f'; size]);
    match version {
        Version::V10 => json!({ "raw": data, "filename": name, "mediaType": "text/plain" }),
        Version::V03 => json!({ "kind": "file", "file": {
            "bytes": data, "name": name, "mimeType": "text/plain",
        } }),
    }
}

fn message(version: Version, text: &str) -> Value {
    match version {
        Version::V10 => json!({
            "messageId": "agent-msg", "role": "ROLE_AGENT",
            "parts": [text_part(version, text)],
        }),
        Version::V03 => json!({
            "kind": "message", "messageId": "agent-msg", "role": "agent",
            "parts": [text_part(version, text)],
        }),
    }
}

fn artifact(version: Version, parts: Vec<Value>) -> Value {
    let _ = version;
    json!({ "artifactId": "a1", "name": "result", "parts": parts })
}

/// The task as `text` makes it: what `GetTask` and the end of a stream say.
fn finished(version: Version, id: &str, context: &str, text: &str) -> Value {
    let mut task = task(version, id, context, "completed");
    let state = |name: &str| state_name(version, name);
    if let Some(said) = text.strip_prefix("needs:") {
        task["status"] =
            json!({ "state": state("input-required"), "message": message(version, said) });
    } else if let Some(said) = text.strip_prefix("fail:") {
        task["status"] = json!({ "state": state("failed"), "message": message(version, said) });
    } else if let Some(said) = text.strip_prefix("done:") {
        task["artifacts"] = json!([artifact(version, vec![text_part(version, said)])]);
    } else if text == "data" {
        let part = match version {
            Version::V10 => json!({ "data": { "k": 1 } }),
            Version::V03 => json!({ "kind": "data", "data": { "k": 1 } }),
        };
        task["artifacts"] = json!([artifact(version, vec![part])]);
    } else if text == "files" {
        task["artifacts"] = json!([artifact(
            version,
            vec![
                url_part(
                    version,
                    "https://files.example.com/report.txt",
                    "report.txt"
                ),
                url_part(version, "http://files.example.com/plain.txt", "plain.txt"),
                url_part(version, "file:///etc/passwd", "passwd"),
                url_part(version, "javascript:alert(1)", "script"),
                url_part(version, "data:text/plain;base64,aGk=", "inline"),
                bytes_part(version, 10, "small.txt"),
                bytes_part(version, 300 * 1024, "large.txt"),
            ]
        )]);
    } else if let Some(n) = text
        .strip_prefix("big:")
        .and_then(|n| n.parse::<usize>().ok())
    {
        task["artifacts"] = json!([artifact(version, vec![text_part(version, &"x".repeat(n))])]);
    }
    task
}

/// What a send answers: a message for `say:`, else the task, finished.
fn send_result(version: Version, id: &str, context: &str, text: &str) -> Value {
    if let Some(said) = text.strip_prefix("say:") {
        return match version {
            Version::V10 => json!({ "message": message(version, said) }),
            Version::V03 => message(version, said),
        };
    }
    let task = finished(version, id, context, text);
    match version {
        Version::V10 => json!({ "task": task }),
        Version::V03 => task,
    }
}

fn update(version: Version, id: &str, context: &str, state: &str, last: bool) -> Value {
    let status = json!({ "state": state_name(version, state) });
    match version {
        Version::V10 => json!({ "statusUpdate": {
            "taskId": id, "contextId": context, "status": status, "final": last,
        } }),
        Version::V03 => json!({
            "kind": "status-update", "taskId": id, "contextId": context,
            "status": status, "final": last,
        }),
    }
}

fn envelope(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn not_found(id: &Value) -> Response {
    Json(json!({
        "jsonrpc": "2.0", "id": id,
        "error": { "code": -32001, "message": "Task not found" },
    }))
    .into_response()
}

fn text_of(params: &Value) -> String {
    params["message"]["parts"]
        .as_array()
        .and_then(|parts| parts.iter().find_map(|p| p["text"].as_str()))
        .unwrap_or_default()
        .to_owned()
}

async fn call(
    State(agents): State<Agents>,
    Path(path): Path<String>,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let bytes = axum::body::to_bytes(body, 8 * 1024 * 1024)
        .await
        .unwrap_or_default();
    let agent = path.split('/').next().unwrap_or_default().to_owned();
    agents
        .log
        .lock()
        .unwrap()
        .entry(agent.clone())
        .or_default()
        .push(json!({
            "method": parts.method.as_str(),
            "path": parts.uri.path(),
            "headers": headers_json(&parts.headers),
            "body": String::from_utf8_lossy(&bytes),
        }));
    if path != agent {
        return StatusCode::NOT_FOUND.into_response();
    }
    rpc(&agents, &agent, &bytes)
}

fn rpc(agents: &Agents, agent: &str, bytes: &Bytes) -> Response {
    let Ok(request) = serde_json::from_slice::<Value>(bytes) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let id = request["id"].clone();
    let method = request["method"].as_str().unwrap_or_default();
    let params = &request["params"];
    let Some(version) = version_of(method) else {
        return Json(json!({
            "jsonrpc": "2.0", "id": id,
            "error": { "code": -32601, "message": "Method not found" },
        }))
        .into_response();
    };
    let streaming = matches!(
        method,
        "SendStreamingMessage" | "message/stream" | "SubscribeToTask" | "tasks/resubscribe"
    );
    let known = |task: &str| {
        agents
            .tasks
            .lock()
            .unwrap()
            .get(&(agent.to_owned(), task.to_owned()))
            .cloned()
    };
    let known_context = |task: &str| known(task).map(|(context, _)| context);
    match method {
        "GetTask" | "tasks/get" | "CancelTask" | "tasks/cancel" => {
            let task_id = params["id"].as_str().unwrap_or_default();
            let Some((context, text)) = known(task_id) else {
                return not_found(&id);
            };
            let answer = if method.contains("ancel") {
                task(version, task_id, &context, "canceled")
            } else {
                finished(version, task_id, &context, &text)
            };
            Json(envelope(&id, answer)).into_response()
        }
        "SubscribeToTask" | "tasks/resubscribe" => {
            let task_id = params["id"].as_str().unwrap_or_default();
            let Some(context) = known_context(task_id) else {
                return not_found(&id);
            };
            stream(
                agents,
                agent,
                version,
                id,
                task_id.to_owned(),
                context,
                "stream:3",
            )
        }
        _ => {
            let continued = params["message"]["taskId"].as_str();
            let (task_id, context) = match continued {
                Some(task_id) => match known_context(task_id) {
                    Some(context) => (task_id.to_owned(), context),
                    None => return not_found(&id),
                },
                None => {
                    let n = agents.next.fetch_add(1, Ordering::Relaxed) + 1;
                    let context = params["message"]["contextId"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("ctx-{agent}-{n}"));
                    (format!("task-{agent}-{n}"), context)
                }
            };
            let text = text_of(params);
            agents.tasks.lock().unwrap().insert(
                (agent.to_owned(), task_id.clone()),
                (context.clone(), text.clone()),
            );
            if streaming {
                return stream(agents, agent, version, id, task_id, context, &text);
            }
            Json(envelope(
                &id,
                send_result(version, &task_id, &context, &text),
            ))
            .into_response()
        }
    }
}

fn event(value: &Value) -> Bytes {
    Bytes::from(format!("data: {value}\n\n"))
}

/// An event stream: the task, then the updates `text` asks for.
fn stream(
    agents: &Agents,
    agent: &str,
    version: Version,
    id: Value,
    task_id: String,
    context: String,
    text: &str,
) -> Response {
    let (updates, forever, breaks) = match text {
        "forever" => (u64::MAX, true, false),
        "drop" => (1, false, true),
        other => (
            other
                .strip_prefix("stream:")
                .and_then(|n| n.parse().ok())
                .unwrap_or(3),
            false,
            false,
        ),
    };
    let (log, agent) = (agents.log.clone(), agent.to_owned());
    // The kinds that say something end the stream with what they say.
    let says = text.starts_with("say:")
        || text.starts_with("done:")
        || text.starts_with("needs:")
        || text.starts_with("fail:")
        || text.starts_with("big:")
        || text == "data"
        || text == "files";
    let text = text.to_owned();
    // The channel carries an error too: a broken stream is one to the client.
    let (etx, erx) = mpsc::channel::<Result<Bytes, std::io::Error>>(1);
    tokio::spawn(async move {
        let mut sent = 0u64;
        let first = envelope(&id, task_result(version, &task_id, &context, "working"));
        if etx.send(Ok(event(&first))).await.is_err() {
            return;
        }
        sent += 1;
        let mut n = 0;
        while forever || n < updates {
            tokio::time::sleep(INTERVAL).await;
            n += 1;
            let last = !forever && n == updates && !breaks;
            let state = if last { "completed" } else { "working" };
            let body = if last && says {
                envelope(&id, send_result(version, &task_id, &context, &text))
            } else {
                envelope(&id, update(version, &task_id, &context, state, last))
            };
            if etx.send(Ok(event(&body))).await.is_err() {
                log.lock()
                    .unwrap()
                    .entry(agent.clone())
                    .or_default()
                    .push(json!({ "stream_closed": sent }));
                return;
            }
            sent += 1;
            if breaks {
                let _ = etx
                    .send(Err(std::io::Error::other("the mock agent hung up")))
                    .await;
                return;
            }
        }
    });
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache")
        .body(Body::from_stream(
            tokio_stream::wrappers::ReceiverStream::new(erx),
        ))
        .unwrap()
}
