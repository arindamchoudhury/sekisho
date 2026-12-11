//! `sekisho mcp` (Task 15b) in the tools container, driven by `rmcp`'s
//! client over its stdin and stdout, as a coding tool there would.

use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rmcp::ClientHandler;
use rmcp::model::{CallToolRequestParams, ClientConfig, ProtocolVersion};
use rmcp::service::{
    ClientLifecycleMode, ClientServiceExt, NotificationContext, RoleClient, RunningService,
    ServiceError,
};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{Notify, mpsc};

pub use rmcp::service::ClientLifecycleMode as Lifecycle;

/// What the client was told unasked.
#[derive(Clone, Default)]
pub struct Told {
    pub tools_changed: Arc<AtomicUsize>,
    pub changed: Arc<Notify>,
}

impl ClientHandler for Told {
    /// `initialize` asks for 2025-11-25, as today's tools do. rmcp's default
    /// is its latest, 2026-07-28, which no client sends in `initialize`:
    /// agentgateway takes that for a modern request without its header and
    /// answers 400, with or without the bridge.
    fn get_info(&self) -> ClientConfig {
        ClientConfig::default().with_protocol_version(ProtocolVersion::V_2025_11_25)
    }

    async fn on_tool_list_changed(&self, _context: NotificationContext<RoleClient>) {
        self.tools_changed.fetch_add(1, Ordering::SeqCst);
        self.changed.notify_waiters();
    }
}

/// Lines of stderr, each with when it was read.
type Log = Arc<Mutex<Vec<(Instant, String)>>>;

/// A bridge started but not yet spoken to.
pub struct Started {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    log: Log,
    codes: mpsc::UnboundedReceiver<String>,
}

/// A bridge and the client speaking to it.
pub struct Bridge {
    pub client: RunningService<RoleClient, Told>,
    pub told: Told,
    child: Child,
    log: Log,
}

/// Starts `script` in the tools container with `env`; the script ends by
/// running `sekisho mcp`, maybe inside `sekisho run`.
pub fn spawn(env: &[(&str, &str)], script: &str) -> Started {
    let file =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../e2e/docker-compose.yml");
    let mut command = Command::new("docker");
    command
        .arg("compose")
        .arg("-f")
        .arg(file)
        .args(["exec", "-T"]);
    for (k, v) in env {
        command.arg("-e").arg(format!("{k}={v}"));
    }
    command
        .args(["tools", "bash", "-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().expect("docker compose exec");
    let log: Log = Arc::default();
    let (tx, codes) = mpsc::unbounded_channel();
    let mut stderr = BufReader::new(child.stderr.take().unwrap()).lines();
    let kept = Arc::clone(&log);
    tokio::spawn(async move {
        while let Ok(Some(line)) = stderr.next_line().await {
            if let Some((_, code)) = line.split_once("enter the code ") {
                let _ = tx.send(code.trim().to_owned());
            }
            kept.lock().unwrap().push((Instant::now(), line));
        }
    });
    Started {
        stdin: child.stdin.take().unwrap(),
        stdout: child.stdout.take().unwrap(),
        child,
        log,
        codes,
    }
}

/// The old protocol's handshake, as most coding tools do it today.
pub fn old() -> ClientLifecycleMode {
    ClientLifecycleMode::Initialize
}

/// A new client's: `server/discover` first, then `initialize` when the
/// server is older.
pub fn new_then_old() -> ClientLifecycleMode {
    ClientLifecycleMode::Auto {
        preferred_versions: vec![ProtocolVersion::V_2026_07_28],
        legacy_version: Some(ProtocolVersion::V_2025_11_25),
    }
}

impl Started {
    /// The device code the run showed.
    pub async fn device_code(&mut self) -> String {
        tokio::time::timeout(Duration::from_secs(60), self.codes.recv())
            .await
            .unwrap_or_else(|_| panic!("no device code within 60 s:\n{}", text(&self.log)))
            .expect("stderr ended")
    }

    /// The client's handshake through the bridge.
    pub async fn connect(self, lifecycle: ClientLifecycleMode) -> Bridge {
        self.try_connect(lifecycle)
            .await
            .unwrap_or_else(|e| panic!("{e}"))
    }

    /// The same, or why it failed and what stderr held.
    pub async fn try_connect(self, lifecycle: ClientLifecycleMode) -> Result<Bridge, String> {
        let told = Told::default();
        let served = tokio::time::timeout(
            Duration::from_secs(60),
            told.clone()
                .serve_with_lifecycle((self.stdout, self.stdin), lifecycle),
        )
        .await;
        let client = match served {
            Ok(Ok(client)) => client,
            Ok(Err(e)) => return Err(format!("the handshake failed: {e}\n{}", text(&self.log))),
            Err(_) => return Err(format!("no handshake within 60 s:\n{}", text(&self.log))),
        };
        Ok(Bridge {
            client,
            told,
            child: self.child,
            log: self.log,
        })
    }
}

fn text(log: &Log) -> String {
    log.lock()
        .unwrap()
        .iter()
        .map(|(_, l)| l.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// A tool's text, or the error a person reads: `<code>: <message>`.
pub type Said = Result<String, String>;

impl Bridge {
    /// The tools listed, sorted.
    pub async fn tools(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .client
            .list_all_tools()
            .await
            .unwrap_or_else(|e| panic!("tools/list: {e}\n{}", self.stderr()))
            .into_iter()
            .map(|t| t.name.into_owned())
            .collect();
        names.sort();
        names
    }

    /// Calls `name` with `arguments`.
    pub async fn call(&self, name: &str, arguments: Value) -> Said {
        let mut params = CallToolRequestParams::new(name.to_owned());
        params.arguments = arguments.as_object().cloned();
        match self.client.call_tool(params).await {
            Ok(result) => {
                let result = serde_json::to_value(&result).unwrap();
                let text = result["content"][0]["text"].as_str().unwrap_or_default();
                if result["isError"] == true {
                    Err(text.to_owned())
                } else {
                    Ok(text.to_owned())
                }
            }
            Err(ServiceError::McpError(e)) => Err(format!("{}: {}", e.code.0, e.message)),
            Err(e) => Err(format!("{e}")),
        }
    }

    /// Everything on stderr so far.
    pub fn stderr(&self) -> String {
        text(&self.log)
    }

    /// When stderr first held `what` at or after `since`.
    pub fn logged_after(&self, since: Instant, what: &str) -> Option<Instant> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .find(|(at, line)| *at >= since && line.contains(what))
            .map(|(at, _)| *at)
    }

    /// Closes stdin: how long the bridge (and `docker compose exec`) took
    /// to exit, and stderr.
    pub async fn close(mut self) -> (Duration, String) {
        let _ = self.client.close().await;
        let closed = Instant::now();
        tokio::time::timeout(Duration::from_secs(10), self.child.wait())
            .await
            .expect("still running 10 s after stdin closed")
            .unwrap();
        (closed.elapsed(), text(&self.log))
    }
}
