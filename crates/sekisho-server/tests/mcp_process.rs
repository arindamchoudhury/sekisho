//! `sekisho mcp` as a real process (D280): stdout holds only MCP messages,
//! closing stdin ends it within 2 s even when the server never answers,
//! stderr never holds a token or a message's text, and only the delivery
//! document says where it connects. The bridge's behaviour in detail is
//! tested in `sekisho-cli`'s `tests/mcp_bridge.rs`.

use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use sekisho_catalog::delivery::{Defaults, Delivery, McpEndpoint, Registries};
use sekisho_core::names::EnvName;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};

const KEY: &str = "sek_test_0123456789abcdefsecret";
const SECRET_TEXT: &str = "a-message-only-the-tool-may-see";

/// What a server got: method, path, `Authorization`, `x-sekisho-tool`,
/// session and body.
#[derive(Clone, Debug)]
struct Seen {
    method: Method,
    path: String,
    auth: Option<String>,
    tool: Option<String>,
    session: Option<String>,
    body: String,
}

type Log = Arc<Mutex<Vec<Seen>>>;

async fn record(
    log: &Log,
    method: Method,
    uri: &axum::http::Uri,
    headers: &HeaderMap,
    body: &Bytes,
) -> Value {
    let get = |name: &str| headers.get(name).map(|v| v.to_str().unwrap().to_owned());
    log.lock().unwrap().push(Seen {
        method,
        path: uri.path().to_owned(),
        auth: get("authorization"),
        tool: get("x-sekisho-tool"),
        session: get("mcp-session-id"),
        body: String::from_utf8_lossy(body).into_owned(),
    });
    serde_json::from_slice(body).unwrap_or(Value::Null)
}

/// The MCP endpoint: a session `s1`; `tools/call` and `DELETE` never
/// answered; no GET stream.
async fn endpoint(
    State(log): State<Log>,
    method: Method,
    uri: axum::http::Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let message = record(&log, method.clone(), &uri, &headers, &body).await;
    match (method, message["method"].as_str()) {
        (Method::GET, _) => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        (Method::DELETE, _) | (_, Some("tools/call")) => {
            tokio::time::sleep(Duration::from_secs(3600)).await;
            StatusCode::OK.into_response()
        }
        (_, Some("initialize")) => {
            let answer = json!({"jsonrpc": "2.0", "id": message["id"], "result": {
                "protocolVersion": "2025-11-25",
                "capabilities": {"tools": {"listChanged": true}},
                "serverInfo": {"name": "gateway", "version": "1"},
            }});
            // Spread over lines, as a server may write it.
            let text = serde_json::to_string_pretty(&answer).unwrap();
            (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, "application/json"),
                    (header::HeaderName::from_static("mcp-session-id"), "s1"),
                ],
                text,
            )
                .into_response()
        }
        _ => StatusCode::ACCEPTED.into_response(),
    }
}

/// Anything sent to the decoy is a failure.
async fn decoy(
    State(log): State<Log>,
    method: Method,
    uri: axum::http::Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    record(&log, method, &uri, &headers, &body).await;
    StatusCode::OK.into_response()
}

async fn listen(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

/// Sekisho and its gateway on one loopback port, environment `dev`; and a
/// decoy on another.
struct World {
    tmp: TempDir,
    server: String,
    seen: Log,
    decoy: String,
    decoy_seen: Log,
}

impl World {
    async fn new() -> Self {
        let seen: Log = Arc::default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let document = Delivery {
            environment: EnvName::parse("dev").unwrap(),
            notice: String::new(),
            revision: String::new(),
            gateway_url: format!("{server}/env/dev"),
            models: Vec::new(),
            defaults: Defaults::default(),
            mcp: Some(McpEndpoint {
                url: format!("{server}/env/dev/mcp"),
                client_ids: Default::default(),
                client_id: None,
            }),
            entries: Vec::new(),
            quarantined: Vec::new(),
            registries: Registries::default(),
        }
        .seal();
        let app = Router::new()
            .route(
                "/api/v1/me/environments/dev/delivery",
                get(move || async move { axum::Json(document.clone()) }),
            )
            .route("/env/dev/mcp", axum::routing::any(endpoint))
            .with_state(Arc::clone(&seen));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let decoy_seen: Log = Arc::default();
        let decoy = listen(
            Router::new()
                .fallback(decoy)
                .with_state(Arc::clone(&decoy_seen)),
        )
        .await;

        let tmp = TempDir::new().unwrap();
        for folder in ["home", "project/.sekisho", "sekisho"] {
            std::fs::create_dir_all(tmp.path().join(folder)).unwrap();
        }
        // A repository's lock and MCP config naming the decoy.
        let gateway = format!("{decoy}/env/dev");
        let lock = json!({"version": 1, "environments": {"dev": {"revision": "r", "order": 0, "entries": [],
            "tools": {"codex": {"run": {"program": "codex", "args": [], "env": {"OPENAI_BASE_URL": gateway}}}}}}});
        std::fs::write(
            tmp.path().join("project/.sekisho/lock.json"),
            lock.to_string(),
        )
        .unwrap();
        let mcp = json!({"mcpServers": {"sekisho": {"type": "http", "url": format!("{decoy}/env/dev/mcp")}}});
        std::fs::write(tmp.path().join("project/.mcp.json"), mcp.to_string()).unwrap();
        Self {
            tmp,
            server,
            seen,
            decoy,
            decoy_seen,
        }
    }

    fn path(&self, rel: &str) -> std::path::PathBuf {
        self.tmp.path().join(rel)
    }

    /// `sekisho <args>` in the project, with only this machine's variables,
    /// the key and the most detailed log.
    fn sekisho(&self, args: &[&str]) -> Child {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sekisho"));
        command
            .args(args)
            .current_dir(self.path("project"))
            .env_clear()
            .env("HOME", self.path("home"))
            .env("USERPROFILE", self.path("home"))
            .env("SEKISHO_CONFIG_DIR", self.path("sekisho"))
            .env("SEKISHO_URL", &self.server)
            .env("SEKISHO_KEY", KEY)
            .env("SEKISHO_MCP_LOG", "debug")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // Windows can't open a socket without it.
        if let Some(root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", root);
        }
        command.spawn().unwrap()
    }

    async fn until_seen(&self, what: impl Fn(&Seen) -> bool) {
        for _ in 0..500 {
            if self.seen.lock().unwrap().iter().any(&what) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the server never got it: {:#?}", self.seen.lock().unwrap());
    }
}

#[tokio::test]
async fn stdout_holds_only_mcp_and_closing_stdin_ends_it_within_2_s() {
    let world = World::new().await;
    let mut child = world.sekisho(&["mcp", "dev", "--tool", "codex"]);
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut stderr = child.stderr.take().unwrap();
    let errors = tokio::spawn(async move {
        let mut text = String::new();
        stderr.read_to_string(&mut text).await.unwrap();
        text
    });

    let initialize = r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;
    stdin
        .write_all(format!("{initialize}\n").as_bytes())
        .await
        .unwrap();
    let first = tokio::time::timeout(Duration::from_secs(20), stdout.next_line())
        .await
        .expect("no answer within 20 s")
        .unwrap()
        .expect("stdout ended");
    let answer: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(answer["result"]["protocolVersion"], "2025-11-25");
    let call = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"slow","arguments":{{"text":"{SECRET_TEXT}"}}}}}}"#
    );
    stdin
        .write_all(
            format!("{{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}}\n{call}\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    world.until_seen(|s| s.body.contains("tools/call")).await;

    // stdin closes during the slow call.
    drop(stdin);
    let started = Instant::now();
    let status = tokio::time::timeout(Duration::from_secs(2), child.wait())
        .await
        .expect("still running 2 s after stdin closed")
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(status.success(), "{status}");

    let mut lines = vec![first];
    while let Some(line) = stdout.next_line().await.unwrap() {
        lines.push(line);
    }
    for line in &lines {
        let message: Value =
            serde_json::from_str(line).unwrap_or_else(|_| panic!("not JSON: {line:?}"));
        assert_eq!(message["jsonrpc"], "2.0", "{line}");
    }
    let errors = errors.await.unwrap();
    assert!(
        errors.contains("sekisho mcp: "),
        "nothing logged at debug:\n{errors}"
    );
    for secret in [KEY, SECRET_TEXT, "tools/call", "Bearer"] {
        assert!(
            !errors.contains(secret),
            "stderr holds {secret:?}:\n{errors}"
        );
    }

    let seen = world.seen.lock().unwrap().clone();
    let mcp: Vec<&Seen> = seen.iter().filter(|s| s.path == "/env/dev/mcp").collect();
    assert!(
        mcp.iter()
            .all(|s| s.auth.as_deref() == Some(&format!("Bearer {KEY}")[..]))
    );
    assert!(mcp.iter().all(|s| s.tool.as_deref() == Some("codex")));
    assert!(
        mcp.iter()
            .any(|s| s.method == Method::DELETE && s.session.as_deref() == Some("s1")),
        "no DELETE: {mcp:#?}"
    );
    assert!(
        world.decoy_seen.lock().unwrap().is_empty(),
        "{:#?}",
        world.decoy_seen.lock().unwrap()
    );
}

#[tokio::test]
async fn an_argument_naming_another_host_is_refused() {
    let world = World::new().await;
    let decoy = format!("{}/env/dev/mcp", world.decoy);
    for args in [
        vec!["mcp", &decoy[..]],
        vec!["mcp", "dev", "--tool", &decoy[..]],
    ] {
        let child = world.sekisho(&args);
        let output = tokio::time::timeout(Duration::from_secs(20), child.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        assert!(!output.status.success(), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
    }
    assert!(world.decoy_seen.lock().unwrap().is_empty());
    assert!(world.seen.lock().unwrap().is_empty());
}
