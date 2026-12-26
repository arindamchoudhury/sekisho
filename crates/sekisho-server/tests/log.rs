//! The log's level: the variable's, then the one an admin sets (D354).
//!
//! In a process of its own: the subscriber is installed once for all of it,
//! as the server does.

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sekisho_core::audit::AuditContext;
use sekisho_server::app::start_log_level;
use sekisho_server::log;
use sekisho_store::LogLevel;
use time::OffsetDateTime;
use tracing_subscriber::util::SubscriberInitExt as _;

/// What was logged so far.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Lines {
    fn has(&self, text: &str) -> bool {
        String::from_utf8_lossy(&self.0.lock().unwrap()).contains(text)
    }

    fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

/// One line of each kind the test looks for.
fn say() {
    tracing::warn!(target: "sekisho_server", "ours at warn");
    tracing::info!(target: "sekisho_server", "ours at info");
    tracing::debug!(target: "sekisho_server", "ours at debug");
    tracing::debug!(target: "audit", "the audit's at debug");
    tracing::warn!(target: "rmcp::service", "theirs at warn");
    tracing::info!(target: "rmcp::service", "theirs at info");
    tracing::debug!(target: "rmcp::service", "theirs at debug");
    tracing::debug!(target: "sekisho_hooks::authz", "another crate at debug");
    tracing::error!(target: "sekisho_server", "ours at error");
    tracing::error!(target: "rmcp::service", "theirs at error");
}

impl Lines {
    /// Which of [`say`]'s lines show now, in its order.
    fn shown(&self) -> [bool; 10] {
        self.clear();
        say();
        [
            "ours at warn",
            "ours at info",
            "ours at debug",
            "the audit's at debug",
            "theirs at warn",
            "theirs at info",
            "theirs at debug",
            "another crate at debug",
            "ours at error",
            "theirs at error",
        ]
        .map(|line| self.has(line))
    }

    /// Says them again until these show, and only these.
    async fn until(&self, expected: [bool; 10]) {
        let started = Instant::now();
        while self.shown() != expected {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "{expected:?}, not {:?}",
                self.shown()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

const AT_ERROR: [bool; 10] = [
    false, false, false, false, false, false, false, false, true, true,
];
const AT_WARN: [bool; 10] = [
    true, false, false, false, true, false, false, false, true, true,
];
/// Sekisho's own lines and the audit's, but not the libraries', which can
/// hold prompts and answers.
const AT_DEBUG: [bool; 10] = [true, true, true, true, true, true, false, true, true, true];

#[tokio::test]
async fn the_level_follows_the_variable_then_the_setting() {
    let (store, _) = sekisho_testkit::store().await;
    let lines = Lines::default();
    let writer = lines.clone();
    let (subscriber, handle) = log::subscriber(LogLevel::Warn, move || writer.clone());
    subscriber.init();
    assert_eq!(lines.shown(), AT_WARN);

    start_log_level((*store).clone(), handle, Duration::from_millis(50));
    let set = async |level| {
        store
            .set_log_level(level, OffsetDateTime::now_utc(), &AuditContext::system())
            .await
            .unwrap();
    };
    set(Some(LogLevel::Debug)).await;
    lines.until(AT_DEBUG).await;
    set(Some(LogLevel::Error)).await;
    lines.until(AT_ERROR).await;
    set(Some(LogLevel::Debug)).await;
    lines.until(AT_DEBUG).await;

    // A level that can't be read leaves the one in use, and says so.
    let store_it = async |value: &str| {
        sqlx::query("update install_settings set value = $1 where name = 'log_level'")
            .bind(value.as_bytes())
            .execute(store.pool())
            .await
            .unwrap();
    };
    lines.clear();
    store_it("loud").await;
    let started = Instant::now();
    while !lines.has("reading the log level failed") {
        assert!(started.elapsed() < Duration::from_secs(10), "no error");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(lines.shown(), AT_DEBUG);

    // None stored: the variable's again.
    store_it("debug").await;
    set(None).await;
    lines.until(AT_WARN).await;
}

#[test]
fn a_bad_log_level_stops_the_start() {
    for command in [
        &["migrate"][..],
        &["serve"],
        &["admin-link", "--email", "ada@example.com"],
        &[
            "gateway-agent",
            "--server",
            "http://127.0.0.1:1",
            "--config-path",
            "unused.yaml",
        ],
    ] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_sekisho"))
            .args(command)
            .env("SEKISHO_LOG", "inof")
            .env_remove("SEKISHO_DATABASE_URL")
            .env_remove("SEKISHO_GATEWAY_TOKEN")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{command:?}: {output:?}");
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(said.contains("SEKISHO_LOG"), "{command:?}: {said}");
        assert!(said.contains("error, warn, info or debug"), "{said}");
        assert!(output.stdout.is_empty(), "{command:?}: {output:?}");
    }
}

#[test]
fn a_level_is_one_of_four_words() {
    for (word, level) in [
        ("error", LogLevel::Error),
        ("warn", LogLevel::Warn),
        ("info", LogLevel::Info),
        ("debug", LogLevel::Debug),
    ] {
        assert_eq!(LogLevel::parse(word), Some(level));
        assert_eq!(level.as_str(), word);
    }
    for word in ["", "INFO", " info", "trace", "off", "sekisho=debug"] {
        assert_eq!(LogLevel::parse(word), None, "{word:?}");
    }
}
