//! `sekisho mcp`'s bridge (D280) against a scripted MCP server: messages
//! unchanged both ways, order, sessions the server forgot, tokens, and
//! where it connects. The real process is tested in `sekisho-server`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use sekisho_catalog::delivery::{Defaults, Delivery, McpEndpoint, Registries};
use sekisho_cli::config::ServerUrl;
use sekisho_cli::endpoint_token::EndpointToken;
use sekisho_cli::mcp_bridge::{self, Bridge, FetchToken, FindEndpoint, Level, codes, serve};
use sekisho_cli::output::CliError;
use sekisho_core::names::EnvName;
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_stream::wrappers::ReceiverStream;

const VERSION: &str = "2025-11-25";

/// One request the scripted server got.
#[derive(Clone, Debug)]
struct Seen {
    method: Method,
    session: Option<String>,
    version: Option<String>,
    token: Option<String>,
    tool: Option<String>,
    body: String,
}

impl Seen {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }

    fn rpc(&self) -> Option<String> {
        self.json()["method"].as_str().map(str::to_owned)
    }
}

type Handler = Arc<dyn Fn(Seen) -> futures_box::Boxed + Send + Sync>;

mod futures_box {
    pub type Boxed =
        std::pin::Pin<Box<dyn std::future::Future<Output = axum::response::Response> + Send>>;
}

#[derive(Clone)]
struct Mock {
    seen: Arc<Mutex<Vec<Seen>>>,
    handler: Handler,
}

async fn handle(
    State(mock): State<Mock>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let get = |name: &str| headers.get(name).map(|v| v.to_str().unwrap().to_owned());
    let seen = Seen {
        method,
        session: get("mcp-session-id"),
        version: get("mcp-protocol-version"),
        token: get("authorization").map(|v| v.trim_start_matches("Bearer ").to_owned()),
        tool: get("x-sekisho-tool"),
        body: String::from_utf8(body.to_vec()).unwrap(),
    };
    mock.seen.lock().unwrap().push(seen.clone());
    (mock.handler)(seen).await
}

/// The scripted server at `http://127.0.0.1:<port>/env/dev/mcp`.
async fn server(handler: Handler) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mock = Mock {
        seen: Arc::clone(&seen),
        handler,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/env/dev/mcp", listener.local_addr().unwrap());
    let app = Router::new().fallback(handle).with_state(mock);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, seen)
}

fn json_answer(body: &str, session: Option<&str>) -> Response {
    let mut r = (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        body.to_owned(),
    )
        .into_response();
    if let Some(s) = session {
        r.headers_mut().insert("mcp-session-id", s.parse().unwrap());
    }
    r
}

fn status(code: u16) -> Response {
    StatusCode::from_u16(code).unwrap().into_response()
}

/// How an event stream ends.
#[derive(Clone, Copy)]
enum End {
    Close,
    /// The connection breaks.
    Break,
}

/// An event stream: each item after its delay, as a `data:` event (or raw
/// SSE text when it starts with `raw:`).
fn events(items: Vec<(u64, String)>, end: End) -> Response {
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(16);
    tokio::spawn(async move {
        for (delay, item) in items {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            let text = match item.strip_prefix("raw:") {
                Some(raw) => raw.to_owned(),
                None => format!("data: {item}\n\n"),
            };
            if tx.send(Ok(Bytes::from(text))).await.is_err() {
                return;
            }
        }
        match end {
            End::Close => {}
            End::Break => {
                // After what was sent has reached the bridge.
                tokio::time::sleep(Duration::from_millis(200)).await;
                let _ = tx.send(Err(std::io::Error::other("broken"))).await;
            }
        }
    });
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/event-stream")],
        Body::from_stream(ReceiverStream::new(rx)),
    )
        .into_response()
}

fn result(id: &Value, result: Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string()
}

fn initialize_answer(id: &Value) -> String {
    result(
        id,
        json!({
            "protocolVersion": VERSION,
            "capabilities": {"tools": {"listChanged": true}, "prompts": {}},
            "serverInfo": {"name": "mock", "version": "1"},
        }),
    )
}

/// What most tests' server does: sessions `s1`, `s2`, …; notifications and
/// replies taken; no GET stream; anything else echoed back.
fn plain(seen: &Seen, sessions: &AtomicUsize) -> Option<Response> {
    if seen.method == Method::GET {
        return Some(status(405));
    }
    if seen.method == Method::DELETE {
        return Some(status(200));
    }
    let message = seen.json();
    match message["method"].as_str() {
        Some("initialize") => {
            let n = sessions.fetch_add(1, Ordering::SeqCst) + 1;
            Some(json_answer(
                &initialize_answer(&message["id"]),
                Some(&format!("s{n}")),
            ))
        }
        Some(_) if message.get("id").is_none() => Some(status(202)),
        None => Some(status(202)),
        Some(_) => None,
    }
}

fn echo(seen: &Seen) -> Response {
    let message = seen.json();
    json_answer(
        &result(&message["id"], json!({"echo": message["params"]})),
        None,
    )
}

/// Tokens `t1`, `t2`, … each lasting `lifetime`; refused while not signed
/// in.
struct Tokens {
    fetched: AtomicUsize,
    signed_in: AtomicBool,
    lifetime: time::Duration,
}

impl Tokens {
    fn new(lifetime: time::Duration) -> Arc<Self> {
        Arc::new(Self {
            fetched: AtomicUsize::new(0),
            signed_in: AtomicBool::new(true),
            lifetime,
        })
    }

    fn fetch(self: &Arc<Self>) -> FetchToken {
        let me = Arc::clone(self);
        Arc::new(move |_endpoint| {
            let me = Arc::clone(&me);
            Box::pin(async move {
                if !me.signed_in.load(Ordering::SeqCst) {
                    return Err(CliError::not_signed_in("your Sekisho session has ended"));
                }
                let n = me.fetched.fetch_add(1, Ordering::SeqCst) + 1;
                Ok(EndpointToken::new(
                    format!("t{n}"),
                    Some(OffsetDateTime::now_utc() + me.lifetime),
                ))
            })
        })
    }

    fn count(&self) -> usize {
        self.fetched.load(Ordering::SeqCst)
    }
}

fn at(url: &str) -> FindEndpoint {
    let url = ServerUrl::parse(url).unwrap();
    Arc::new(move || {
        let url = url.clone();
        Box::pin(async move { Ok(url) })
    })
}

/// A bridge on in-memory pipes: what the coding tool writes and reads.
struct Tool {
    input: DuplexStream,
    output: Lines<BufReader<DuplexStream>>,
    stop: Option<oneshot::Sender<()>>,
    done: tokio::task::JoinHandle<()>,
}

fn start(endpoint: FindEndpoint, tokens: FetchToken) -> Tool {
    let (input, bridge_in) = tokio::io::duplex(8 << 20);
    let (bridge_out, output) = tokio::io::duplex(8 << 20);
    let (stop, stopped) = oneshot::channel::<()>();
    let bridge = Bridge {
        endpoint,
        tokens,
        tool: Some(sekisho_cli::adapters::Tool::Codex),
        log: Level::Off,
    };
    let done = tokio::spawn(async move {
        serve(bridge, BufReader::new(bridge_in), bridge_out, async {
            let _ = stopped.await;
        })
        .await;
    });
    Tool {
        input,
        output: BufReader::new(output).lines(),
        stop: Some(stop),
        done,
    }
}

impl Tool {
    async fn send(&mut self, line: &str) {
        self.input.write_all(line.as_bytes()).await.unwrap();
        self.input.write_all(b"\n").await.unwrap();
    }

    /// The next line on stdout, as written.
    async fn line(&mut self) -> String {
        tokio::time::timeout(Duration::from_secs(10), self.output.next_line())
            .await
            .expect("no line within 10 s")
            .unwrap()
            .expect("stdout ended")
    }

    async fn next(&mut self) -> Value {
        let line = self.line().await;
        assert!(!line.contains('\n'));
        serde_json::from_str(&line).unwrap_or_else(|_| panic!("not JSON: {line}"))
    }

    /// Nothing more on stdout for `ms`.
    async fn quiet(&mut self, ms: u64) {
        if let Ok(line) =
            tokio::time::timeout(Duration::from_millis(ms), self.output.next_line()).await
        {
            panic!("unexpected: {line:?}");
        }
    }

    async fn initialize(&mut self) {
        self.send(&format!(
            r#"{{"jsonrpc":"2.0","id":0,"method":"initialize","params":{{"protocolVersion":"{VERSION}","capabilities":{{}},"clientInfo":{{"name":"t","version":"1"}}}}}}"#
        ))
        .await;
        let answer = self.next().await;
        assert_eq!(answer["result"]["protocolVersion"], VERSION, "{answer}");
        self.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .await;
    }

    async fn stop(mut self) {
        let _ = self.stop.take().unwrap().send(());
        tokio::time::timeout(Duration::from_secs(3), self.done)
            .await
            .expect("the bridge didn't stop within 3 s")
            .unwrap();
    }
}

fn posts(seen: &Mutex<Vec<Seen>>, rpc: &str) -> Vec<Seen> {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|s| s.method == Method::POST && s.rpc().as_deref() == Some(rpc))
        .cloned()
        .collect()
}

fn count(seen: &Mutex<Vec<Seen>>, method: Method) -> usize {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|s| s.method == method)
        .count()
}

fn handler(f: impl Fn(Seen) -> futures_box::Boxed + Send + Sync + 'static) -> Handler {
    Arc::new(f)
}

/// The plain server, echoing.
fn echoing() -> Handler {
    let sessions = Arc::new(AtomicUsize::new(0));
    handler(move |seen| {
        let answer = plain(&seen, &sessions).unwrap_or_else(|| echo(&seen));
        Box::pin(async move { answer })
    })
}

#[tokio::test]
async fn messages_arrive_unchanged_both_ways_one_line_each() {
    // The answer is spread over lines, with numbers no f64 holds.
    let answer = "{\"jsonrpc\":\"2.0\",\n \"id\": 7,\r\n \"result\": {\"big\": 123456789012345678901234567890,\n\t\"x\": 1.50, \"s\": \"a  b\\nc é 🚀\", \"unknown\": {\"z\": [1, 2]}}}";
    let sessions = Arc::new(AtomicUsize::new(0));
    let (url, seen) = server(handler(move |s| {
        let r = plain(&s, &sessions).unwrap_or_else(|| json_answer(answer, None));
        Box::pin(async move { r })
    }))
    .await;
    let tokens = Tokens::new(time::Duration::hours(1));
    let mut tool = start(at(&url), tokens.fetch());
    tool.initialize().await;
    let request = r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"x","arguments":{"n":123456789012345678901234567890,"f":1.50,"s":"  spaced  é 🚀 é"},"future":{"field":true}}}"#;
    tool.send(request).await;
    assert_eq!(tool.line().await, answer.replace(['\r', '\n'], " "));
    let sent = posts(&seen, "tools/call");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].body, request);
    assert_eq!(sent[0].session.as_deref(), Some("s1"));
    assert_eq!(sent[0].version.as_deref(), Some(VERSION));
    assert_eq!(sent[0].token.as_deref(), Some("t1"));
    assert_eq!(sent[0].tool.as_deref(), Some("codex"));
    // The initialize request had no session or version yet.
    let init = &posts(&seen, "initialize")[0];
    assert_eq!(
        (init.session.as_deref(), init.version.as_deref()),
        (None, None)
    );
    tool.stop().await;
    // The session is ended on the way out.
    let deletes: Vec<Seen> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|s| s.method == Method::DELETE)
        .cloned()
        .collect();
    assert_eq!(deletes.len(), 1);
    assert_eq!(deletes[0].session.as_deref(), Some("s1"));
}

#[tokio::test]
async fn requests_run_at_once_and_progress_comes_before_its_answer() {
    let sessions = Arc::new(AtomicUsize::new(0));
    let (url, _seen) = server(handler(move |s| {
        let plain = plain(&s, &sessions);
        Box::pin(async move {
            if let Some(r) = plain {
                return r;
            }
            let m = s.json();
            let id = m["id"].as_i64().unwrap();
            // The first sent finishes last.
            let progress = json!({"jsonrpc": "2.0", "method": "notifications/progress",
                "params": {"progressToken": id, "progress": 1}})
            .to_string();
            events(
                vec![
                    (10, progress),
                    ((10 - id as u64) * 40, result(&m["id"], json!({"n": id}))),
                ],
                End::Close,
            )
        })
    }))
    .await;
    let mut tool = start(at(&url), Tokens::new(time::Duration::hours(1)).fetch());
    tool.initialize().await;
    for id in 1..=10 {
        tool.send(&format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"_meta":{{"progressToken":{id}}}}}}}"#
        ))
        .await;
    }
    let mut order = Vec::new();
    let mut progressed = HashMap::new();
    while order.len() < 10 {
        let m = tool.next().await;
        if m["method"] == "notifications/progress" {
            progressed.insert(m["params"]["progressToken"].as_i64().unwrap(), order.len());
        } else {
            let id = m["id"].as_i64().unwrap();
            assert_eq!(m["result"]["n"], id);
            assert!(
                progressed.contains_key(&id),
                "the answer to {id} came before its progress"
            );
            order.push(id);
        }
    }
    assert_ne!(
        order,
        (1..=10).collect::<Vec<_>>(),
        "they didn't run at once"
    );
    assert_eq!(order[0], 10);
    tool.stop().await;
}

#[tokio::test]
async fn a_server_request_its_reply_and_cancelled_pass_through() {
    let sessions = Arc::new(AtomicUsize::new(0));
    let replied = Arc::new(Notify::new());
    let (url, seen) = server({
        let replied = Arc::clone(&replied);
        handler(move |s| {
            let replied = Arc::clone(&replied);
            let m = s.json();
            if s.method == Method::POST && m.get("method").is_none() && m.get("id").is_some() {
                replied.notify_one();
            }
            let plain = plain(&s, &sessions);
            Box::pin(async move {
                if let Some(r) = plain {
                    return r;
                }
                let ask = json!({"jsonrpc": "2.0", "id": "srv-1", "method": "elicitation/create",
                    "params": {"message": "sure?"}})
                .to_string();
                let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(4);
                let id = m["id"].clone();
                tokio::spawn(async move {
                    tx.send(Ok(Bytes::from(format!("data: {ask}\n\n"))))
                        .await
                        .unwrap();
                    replied.notified().await;
                    let done = result(&id, json!({"ok": true}));
                    let _ = tx.send(Ok(Bytes::from(format!("data: {done}\n\n")))).await;
                });
                (
                    StatusCode::OK,
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    Body::from_stream(ReceiverStream::new(rx)),
                )
                    .into_response()
            })
        })
    })
    .await;
    let mut tool = start(at(&url), Tokens::new(time::Duration::hours(1)).fetch());
    tool.initialize().await;
    tool.send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{}}"#)
        .await;
    let ask = tool.next().await;
    assert_eq!(
        (ask["id"].as_str(), ask["method"].as_str()),
        (Some("srv-1"), Some("elicitation/create"))
    );
    let reply = r#"{"jsonrpc":"2.0","id":"srv-1","result":{"action":"accept"}}"#;
    tool.send(reply).await;
    assert_eq!(tool.next().await["result"]["ok"], true);
    let cancel = r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":9}}"#;
    tool.send(cancel).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let bodies: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|s| s.body.clone())
        .collect();
    assert!(bodies.iter().any(|b| b == reply), "{bodies:?}");
    assert!(bodies.iter().any(|b| b == cancel), "{bodies:?}");
    tool.stop().await;
}

#[tokio::test]
async fn server_discover_is_answered_here_and_bad_lines_never_leave() {
    let (url, seen) = server(echoing()).await;
    let mut tool = start(at(&url), Tokens::new(time::Duration::hours(1)).fetch());
    tool.send(r#"{"jsonrpc":"2.0","id":"d","method":"server/discover","params":{}}"#)
        .await;
    let answer = tool.next().await;
    assert_eq!(answer["id"], "d");
    assert_eq!(answer["error"]["code"], codes::METHOD_NOT_FOUND);
    for (line, code) in [
        (
            r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#.to_owned(),
            codes::INVALID_REQUEST,
        ),
        ("42".to_owned(), codes::INVALID_REQUEST),
        ("{oops".to_owned(), codes::PARSE),
        (
            format!(
                r#"{{"jsonrpc":"2.0","id":1,"method":"x","params":"{}"}}"#,
                "a".repeat(mcp_bridge::LINE_LIMIT)
            ),
            codes::INVALID_REQUEST,
        ),
    ] {
        tool.send(&line).await;
        let answer = tool.next().await;
        assert_eq!(answer["id"], Value::Null);
        assert_eq!(answer["error"]["code"], code, "{answer}");
    }
    assert!(
        seen.lock().unwrap().is_empty(),
        "the server was asked something"
    );
    tool.stop().await;
}

#[tokio::test]
async fn messages_sent_early_wait_for_initialize() {
    let sessions = Arc::new(AtomicUsize::new(0));
    let answered = Arc::new(AtomicBool::new(false));
    let (url, seen) = server({
        let answered = Arc::clone(&answered);
        handler(move |s| {
            let answered = Arc::clone(&answered);
            let is_init = s.rpc().as_deref() == Some("initialize");
            if !is_init && s.method == Method::POST {
                assert!(
                    answered.load(Ordering::SeqCst),
                    "sent before initialize was answered"
                );
            }
            let r = plain(&s, &sessions).unwrap_or_else(|| echo(&s));
            Box::pin(async move {
                if is_init {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    answered.store(true, Ordering::SeqCst);
                }
                r
            })
        })
    })
    .await;
    let mut tool = start(at(&url), Tokens::new(time::Duration::hours(1)).fetch());
    tool.send(&format!(
        r#"{{"jsonrpc":"2.0","id":0,"method":"initialize","params":{{"protocolVersion":"{VERSION}"}}}}"#
    ))
    .await;
    tool.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
        .await;
    tool.send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
        .await;
    assert_eq!(tool.next().await["id"], 0);
    assert_eq!(tool.next().await["id"], 1);
    let list = &posts(&seen, "tools/list")[0];
    assert_eq!(list.session.as_deref(), Some("s1"));
    tool.stop().await;
}

/// GETs the server got.
fn gets(seen: &Mutex<Vec<Seen>>) -> usize {
    count(seen, Method::GET)
}

#[tokio::test]
async fn the_get_stream_405_drops_and_retry() {
    // 405: asked once, never again.
    let (url, seen) = server(echoing()).await;
    let mut tool = start(at(&url), Tokens::new(time::Duration::hours(1)).fetch());
    tool.initialize().await;
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert_eq!(gets(&seen), 1);
    tool.stop().await;

    // A stream that closes after one message: opened again after 1 s, then 2.
    let sessions = Arc::new(AtomicUsize::new(0));
    let (url, seen) = server(handler(move |s| {
        let r = if s.method == Method::GET {
            assert_eq!(s.session.as_deref(), Some("s1"));
            events(
                vec![(0, r#"{"jsonrpc":"2.0","method":"notifications/message","params":{"level":"info","data":"hi"}}"#.into())],
                End::Close,
            )
        } else {
            plain(&s, &sessions).unwrap_or_else(|| echo(&s))
        };
        Box::pin(async move { r })
    }))
    .await;
    let mut tool = start(at(&url), Tokens::new(time::Duration::hours(1)).fetch());
    tool.initialize().await;
    assert_eq!(tool.next().await["method"], "notifications/message");
    tokio::time::sleep(Duration::from_millis(1_300)).await;
    assert_eq!(gets(&seen), 2);
    assert_eq!(tool.next().await["method"], "notifications/message");
    tool.stop().await;

    // `retry: 100` and an empty priming event: opened again within 100 ms,
    // and nothing written for the priming event.
    let sessions = Arc::new(AtomicUsize::new(0));
    let (url, seen) = server(handler(move |s| {
        let r = if s.method == Method::GET {
            events(
                vec![(0, "raw:id: 1\nretry: 100\ndata: \n\n".into())],
                End::Close,
            )
        } else {
            plain(&s, &sessions).unwrap_or_else(|| echo(&s))
        };
        Box::pin(async move { r })
    }))
    .await;
    let mut tool = start(at(&url), Tokens::new(time::Duration::hours(1)).fetch());
    tool.initialize().await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(gets(&seen) >= 4, "{} GETs", gets(&seen));
    tool.quiet(100).await;
    tool.stop().await;
}

#[tokio::test]
async fn a_post_stream_that_drops_before_its_answer_is_never_sent_again() {
    let sessions = Arc::new(AtomicUsize::new(0));
    let (url, seen) = server(handler(move |s| {
        let r = plain(&s, &sessions).unwrap_or_else(|| {
            events(
                vec![(0, r#"{"jsonrpc":"2.0","method":"notifications/progress","params":{"progressToken":1,"progress":1}}"#.into())],
                End::Break,
            )
        });
        Box::pin(async move { r })
    }))
    .await;
    let mut tool = start(at(&url), Tokens::new(time::Duration::hours(1)).fetch());
    tool.initialize().await;
    tool.send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{}}"#)
        .await;
    assert_eq!(tool.next().await["method"], "notifications/progress");
    let answer = tool.next().await;
    assert_eq!(answer["id"], 1);
    assert_eq!(answer["error"]["code"], codes::MAY_HAVE_RUN);
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("may have run")
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(posts(&seen, "tools/call").len(), 1);
    tool.stop().await;
}

/// A server that forgets session `s1` once `forget` is set; with `always`,
/// every session is forgotten for `tools/call`.
fn forgetful(forget: Arc<AtomicBool>, always: bool) -> Handler {
    let sessions = Arc::new(AtomicUsize::new(0));
    handler(move |s| {
        let gone = s.method != Method::DELETE
            && s.rpc().as_deref() != Some("initialize")
            && forget.load(Ordering::SeqCst)
            && (s.session.as_deref() == Some("s1")
                || (always && s.rpc().as_deref() == Some("tools/call")));
        let r = if gone {
            status(404)
        } else {
            plain(&s, &sessions).unwrap_or_else(|| echo(&s))
        };
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            r
        })
    })
}

/// Waits until the server has the tool's `notifications/initialized` and
/// the GET stream's request.
async fn settled(seen: &Mutex<Vec<Seen>>) {
    for _ in 0..100 {
        if posts(seen, "notifications/initialized").len() == 1 && count(seen, Method::GET) == 1 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the session didn't settle");
}

#[tokio::test]
async fn five_requests_finding_the_session_gone_start_it_again_once() {
    let forget = Arc::new(AtomicBool::new(false));
    let (url, seen) = server(forgetful(Arc::clone(&forget), false)).await;
    let mut tool = start(at(&url), Tokens::new(time::Duration::hours(1)).fetch());
    tool.initialize().await;
    settled(&seen).await;
    forget.store(true, Ordering::SeqCst);
    for id in 1..=5 {
        tool.send(&format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"n":{id}}}}}"#
        ))
        .await;
    }
    let mut answered = Vec::new();
    let mut changed = 0;
    while answered.len() < 5 {
        let m = tool.next().await;
        if m["method"] == "notifications/tools/list_changed" {
            changed += 1;
        } else {
            assert!(m.get("error").is_none(), "{m}");
            answered.push(m["id"].as_i64().unwrap());
        }
    }
    tool.quiet(200).await;
    assert_eq!(
        changed, 1,
        "list-changed once, and only for tools (as offered)"
    );
    assert_eq!(posts(&seen, "initialize").len(), 2);
    assert_eq!(posts(&seen, "notifications/initialized").len(), 2);
    let calls = posts(&seen, "tools/call");
    assert_eq!(calls.len(), 10, "each sent once more");
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.session.as_deref() == Some("s2"))
            .count(),
        5
    );
    // The second initialize is the tool's, unchanged.
    let inits = posts(&seen, "initialize");
    assert_eq!(inits[0].body, inits[1].body);
    tool.stop().await;

    // Forgotten again at once: an error, and no third session.
    let forget = Arc::new(AtomicBool::new(false));
    let (url, seen) = server(forgetful(Arc::clone(&forget), true)).await;
    let mut tool = start(at(&url), Tokens::new(time::Duration::hours(1)).fetch());
    tool.initialize().await;
    settled(&seen).await;
    forget.store(true, Ordering::SeqCst);
    tool.send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{}}"#)
        .await;
    let mut error = None;
    while error.is_none() {
        let m = tool.next().await;
        if m["id"] == 1 {
            error = Some(m);
        }
    }
    assert_eq!(error.unwrap()["error"]["code"], codes::UNAVAILABLE);
    assert_eq!(posts(&seen, "initialize").len(), 2);
    assert_eq!(posts(&seen, "tools/call").len(), 2);
    tool.stop().await;
}

#[tokio::test]
async fn a_refused_token_is_renewed_once_and_signing_in_again_needs_no_restart() {
    let sessions = Arc::new(AtomicUsize::new(0));
    let refused = Arc::new(Mutex::new(vec!["t1".to_owned()]));
    let (url, seen) = server({
        let refused = Arc::clone(&refused);
        handler(move |s| {
            let r = if refused.lock().unwrap().contains(s.token.as_ref().unwrap()) {
                status(401)
            } else {
                plain(&s, &sessions).unwrap_or_else(|| echo(&s))
            };
            Box::pin(async move { r })
        })
    })
    .await;
    let tokens = Tokens::new(time::Duration::hours(1));
    let mut tool = start(at(&url), tokens.fetch());
    tool.initialize().await;
    // t1 was refused once: one new token, one retry.
    assert_eq!(tokens.count(), 2);
    assert_eq!(posts(&seen, "initialize").len(), 2);

    // The session ended: every token refused, and none can be had.
    refused
        .lock()
        .unwrap()
        .extend(["t2".to_owned(), "t3".to_owned()]);
    tokens.signed_in.store(false, Ordering::SeqCst);
    tool.send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
        .await;
    let answer = tool.next().await;
    assert_eq!(answer["error"]["code"], codes::SIGN_IN, "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("sekisho login")
    );
    tool.send(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
        .await;
    assert_eq!(tool.next().await["error"]["code"], codes::SIGN_IN);

    // Signed in again: the same process goes on.
    tokens.signed_in.store(true, Ordering::SeqCst);
    tool.send(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#)
        .await;
    let answer = tool.next().await;
    assert_eq!(answer["id"], 3);
    assert!(answer.get("result").is_some(), "{answer}");
    tool.stop().await;
}

#[tokio::test]
async fn a_token_near_its_end_is_renewed_before_it_is_sent() {
    let (url, seen) = server(echoing()).await;
    // Each token has 90 s: under the 2 minutes, so each request renews it.
    let tokens = Tokens::new(time::Duration::seconds(90));
    let mut tool = start(at(&url), tokens.fetch());
    tool.initialize().await;
    tool.send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
        .await;
    tool.next().await;
    // Every request (the GET stream's too) went with a new token.
    let sent: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|s| s.token.clone().unwrap())
        .collect();
    let distinct: std::collections::HashSet<&String> = sent.iter().collect();
    assert_eq!(distinct.len(), sent.len(), "{sent:?}");
    assert_eq!(tokens.count(), sent.len());
    tool.stop().await;

    let (url, seen) = server(echoing()).await;
    let tokens = Tokens::new(time::Duration::hours(1));
    let mut tool = start(at(&url), tokens.fetch());
    tool.initialize().await;
    tool.send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
        .await;
    tool.next().await;
    assert_eq!(tokens.count(), 1);
    assert_eq!(posts(&seen, "tools/list")[0].token.as_deref(), Some("t1"));
    tool.stop().await;
}

#[tokio::test]
async fn a_redirect_is_never_followed() {
    let (elsewhere, elsewhere_seen) = server(echoing()).await;
    let sessions = Arc::new(AtomicUsize::new(0));
    let (url, _seen) = server(handler(move |s| {
        let r = plain(&s, &sessions).unwrap_or_else(|| {
            (
                StatusCode::TEMPORARY_REDIRECT,
                [(header::LOCATION, elsewhere.clone())],
            )
                .into_response()
        });
        Box::pin(async move { r })
    }))
    .await;
    let mut tool = start(at(&url), Tokens::new(time::Duration::hours(1)).fetch());
    tool.initialize().await;
    tool.send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
        .await;
    let answer = tool.next().await;
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("redirect"),
        "{answer}"
    );
    assert!(elsewhere_seen.lock().unwrap().is_empty());
    tool.stop().await;
}

fn delivery(gateway_url: &str) -> Delivery {
    Delivery {
        environment: EnvName::parse("dev").unwrap(),
        notice: String::new(),
        revision: String::new(),
        gateway_url: gateway_url.to_owned(),
        models: Vec::new(),
        defaults: Defaults::default(),
        mcp: Some(McpEndpoint {
            url: format!("{gateway_url}/mcp"),
            client_ids: Default::default(),
            client_id: None,
        }),
        entries: Vec::new(),
        quarantined: Vec::new(),
        registries: Registries::default(),
    }
    .seal()
}

#[test]
fn the_endpoint_is_the_delivered_gateways_and_only_https_or_this_computer() {
    let url = |g: &str| mcp_bridge::endpoint_of(&delivery(g), "dev").map(|u| u.key().to_owned());
    assert_eq!(
        url("https://gw.example.com/env/dev").unwrap(),
        "https://gw.example.com/env/dev/mcp"
    );
    assert_eq!(
        url("http://127.0.0.1:3000/env/dev").unwrap(),
        "http://127.0.0.1:3000/env/dev/mcp"
    );
    assert!(
        url("http://gw.example.com/env/dev").is_err(),
        "plain HTTP to another host"
    );
    assert!(
        url("https://gw.example.com/env/other").is_err(),
        "another environment's"
    );
    assert!(mcp_bridge::endpoint_of(&delivery("https://gw.example.com/env/dev"), "other").is_err());
    let mut changed = delivery("https://gw.example.com/env/dev");
    changed.gateway_url = "https://evil.example.com/env/dev".into();
    assert!(
        mcp_bridge::endpoint_of(&changed, "dev").is_err(),
        "a document not matching its revision"
    );
    // An environment with nothing to serve has no endpoint, and one
    // elsewhere than its gateway is refused.
    let mut none = delivery("https://gw.example.com/env/dev");
    none.mcp = None;
    let refused = mcp_bridge::endpoint_of(&none.seal(), "dev").unwrap_err();
    assert!(
        refused.message.contains("no MCP endpoint"),
        "{}",
        refused.message
    );
    let mut elsewhere = delivery("https://gw.example.com/env/dev");
    elsewhere.mcp.as_mut().unwrap().url = "https://evil.example.com/mcp".into();
    assert!(mcp_bridge::endpoint_of(&elsewhere.seal(), "dev").is_err());
}

#[tokio::test]
async fn no_token_is_fetched_when_the_endpoint_is_refused() {
    let tokens = Tokens::new(time::Duration::hours(1));
    let refused: FindEndpoint = Arc::new(|| {
        Box::pin(async {
            mcp_bridge::endpoint_of(&delivery("http://gw.example.com/env/dev"), "dev")
        })
    });
    let mut tool = start(refused, tokens.fetch());
    tool.send(r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}"#)
        .await;
    let answer = tool.next().await;
    assert_eq!(answer["error"]["code"], codes::UNAVAILABLE, "{answer}");
    assert_eq!(tokens.count(), 0);
    tool.stop().await;
}

#[tokio::test]
async fn stopping_ends_the_session_within_2_s_even_if_the_server_never_answers() {
    let sessions = Arc::new(AtomicUsize::new(0));
    let (url, seen) = server(handler(move |s| {
        let plain = plain(&s, &sessions);
        let method = s.method.clone();
        Box::pin(async move {
            if method == Method::DELETE || s.rpc().as_deref() == Some("tools/call") {
                tokio::time::sleep(Duration::from_secs(3600)).await;
            }
            plain.unwrap_or_else(|| echo(&s))
        })
    }))
    .await;
    let mut tool = start(at(&url), Tokens::new(time::Duration::hours(1)).fetch());
    tool.initialize().await;
    tool.send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{}}"#)
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let started = std::time::Instant::now();
    // stdin closes.
    let Tool { input, done, .. } = tool;
    drop(input);
    tokio::time::timeout(Duration::from_secs(2), done)
        .await
        .expect("still running 2 s after stdin closed")
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(count(&seen, Method::DELETE), 1);
}
