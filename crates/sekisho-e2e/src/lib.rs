//! End-to-end acceptance tests against the stack in
//! `e2e/docker-compose.yml`: `tests/e2e.rs` (plans 1 to 1c),
//! `tests/people.rs` (plan 2's sign-in and people), `tests/hosts.rs`
//! (plan 1d), `tests/catalogs.rs` (plan 3), `tests/delivery.rs` (plan 4's
//! coding tools, in the stack's `tools` container) and `tests/scale.rs`.
//! They are ignored by default:
//!
//! ```text
//! docker compose -f e2e/docker-compose.yml up -d --build --wait
//! cargo test -p sekisho-e2e -- --ignored --test-threads=1
//! docker compose -f e2e/docker-compose.yml down -v
//! ```
//!
//! This library holds what they share: the stack's addresses, calls to
//! Sekisho's API as the admin, a browser that signs people in through Dex
//! (the code flow and the device flow), commands in the tools container,
//! and `sekisho mcp` there behind `rmcp`'s client.

pub mod bridge;
mod sign_in;
mod tools;
mod walk;

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::{Client, StatusCode};
use sekisho_hooks::tokens::count_text;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::time::{Instant, sleep};

pub use sign_in::*;
pub use tools::*;
pub use walk::*;

/// What a prompt holds to make a `caller-` model (the mock's, see
/// `sekisho_testkit::caller`) call the offered tool named `tool`, or ending
/// with it, with `args`.
pub fn call_prompt(tool: &str, args: &Value) -> String {
    use base64::Engine as _;
    let args = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(args.to_string());
    format!("E2ECALL:{tool}:{args}")
}

/// What follows a [`call_prompt`] (after a space) to make the model call
/// `tool` with `args` once the call before it is answered.
pub fn then_prompt(tool: &str, args: &Value) -> String {
    call_prompt(tool, args).replacen("E2ECALL:", "E2ETHEN:", 1)
}

pub const ADMIN: &str = "http://127.0.0.1:18080";
pub const GATEWAY: &str = "http://127.0.0.1:3000";
/// The second agentgateway, on the same config and session key.
pub const GATEWAY_2: &str = "http://127.0.0.1:3001";
pub const MOCK: &str = "http://127.0.0.1:18000";
pub const BOOTSTRAP: &str = "e2e-bootstrap-token-0123456789";
pub const MOCK_PROVIDER_KEY: &str = "mock-provider-key-e2e";
pub const MODEL: &str = "mock-model";
/// A second model on the mock provider, for environments that must differ.
pub const MODEL_B: &str = "mock-model-b";
/// Built-in provider kinds pointed at the mock: their keys and models.
pub const ANTHROPIC_KEY: &str = "mock-anthropic-key-e2e";
pub const OPENAI_KEY: &str = "mock-openai-key-e2e";
pub const CLAUDE_MODEL: &str = "claude-mock";
pub const GPT_MODEL: &str = "gpt-mock";

pub fn http() -> Client {
    Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap()
}

/// A call to Sekisho's API as the admin (see [`admin_token`]). A 401 (the
/// admin's session ended, say by a restart's lost cache) signs in again once.
pub async fn admin(method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let (status, answer) = by(&admin_token().await, method, path, body.clone()).await;
    if status != StatusCode::UNAUTHORIZED {
        return (status, answer);
    }
    *ADMIN_SESSION.lock().await = None;
    by(&admin_token().await, method, path, body).await
}

/// A call to Sekisho's API with this access token.
pub async fn by(token: &str, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut req = http()
        .request(method.parse().unwrap(), format!("{ADMIN}{path}"))
        .bearer_auth(token);
    if let Some(body) = body {
        req = req.json(&body);
    }
    let resp = req
        .send()
        .await
        .expect("Sekisho's API reachable (is the stack up?)");
    let status = resp.status();
    let text = resp.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

/// A name no earlier run used.
pub fn unique(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{prefix}-{}", nanos % 1_000_000_000_000)
}

/// The mock provider and model, and `data-team`. Safe to call again.
pub async fn seed() {
    let (s, _) = admin(
        "POST",
        "/api/v1/providers",
        // The mock is on Docker's private network.
        Some(json!({
            "name": "mock", "kind": "openai_compatible", "base_url": "http://mock-model:8000/v1",
            "api_key": MOCK_PROVIDER_KEY, "allow_private_network": true
        })),
    )
    .await;
    assert!(
        s == StatusCode::CREATED || s == StatusCode::CONFLICT,
        "provider: {s}"
    );
    let (s, _) = admin(
        "POST",
        "/api/v1/models",
        Some(
            json!({ "name": MODEL, "provider": "mock", "input_price": "3", "output_price": "15" }),
        ),
    )
    .await;
    assert!(
        s == StatusCode::CREATED || s == StatusCode::CONFLICT,
        "model: {s}"
    );
    put_env("data-team").await;
}

pub async fn put_env(name: &str) {
    put_env_models(name, &[MODEL]).await;
}

pub async fn put_env_models(name: &str, models: &[&str]) {
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/environments/{name}"),
        Some(json!({ "models": models, "access_groups": [GROUP] })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
}

/// Creates a provider or model unless an earlier run did.
pub async fn ensure(path: &str, body: Value) {
    let (s, answer) = admin("POST", path, Some(body)).await;
    assert!(
        s == StatusCode::CREATED || s == StatusCode::CONFLICT,
        "{path}: {s} {answer}"
    );
}

/// Every request the mock model has received, oldest first.
pub async fn mock_requests() -> Vec<Value> {
    http()
        .get(format!("{MOCK}/_requests"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

pub fn chat_body(model: &str) -> Value {
    json!({ "model": model, "messages": [{ "role": "user", "content": "hi" }] })
}

/// Sends one HTTP/1.1 request to the gateway byte for byte, so the path
/// reaches agentgateway exactly as written (reqwest resolves `%2e%2e`), and
/// returns the status.
pub async fn raw_status(method: &str, path: &str, token: &str, body: &Value) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let body = body.to_string();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nhost: 127.0.0.1:3000\r\nauthorization: Bearer {token}\r\n\
         content-type: application/json\r\nx-mock-chunks: 1\r\nx-mock-interval-ms: 0\r\n\
         content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let exchange = async {
        let mut tcp = tokio::net::TcpStream::connect("127.0.0.1:3000")
            .await
            .unwrap();
        tcp.write_all(request.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        tcp.read_to_end(&mut response).await.unwrap();
        response
    };
    let response = tokio::time::timeout(Duration::from_secs(30), exchange)
        .await
        .expect("an answer within 30 s");
    let text = String::from_utf8_lossy(&response);
    text.split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("no status line: {text}"))
}

/// A month from now, for a person's key: one with no end is refused (D405).
pub fn in_a_month() -> String {
    let at = OffsetDateTime::now_utc() + time::Duration::days(30);
    at.format(&Rfc3339).expect("times format")
}

/// A fresh key of the admin's for `env`: (id, token). Keys are made by
/// their owners; the admin is in [`GROUP`], which every test environment
/// admits.
pub async fn new_key(env: &str) -> (String, String) {
    let (s, body) = admin(
        "POST",
        "/api/v1/me/keys",
        Some(json!({ "environment": env, "name": unique("key"), "expires_at": in_a_month() })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    (
        body["id"].as_str().unwrap().into(),
        body["token"].as_str().unwrap().into(),
    )
}

/// An environment budget of `usd` this month; returns its id.
pub async fn env_budget(env: &str, usd: &str) -> String {
    let (s, body) = admin(
        "POST",
        "/api/v1/budgets",
        Some(json!({ "name": unique("budget"), "scope": "environment", "environment": env, "limit": usd, "window": "month" })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    body["id"].as_str().unwrap().into()
}

pub async fn spent(budget: &str) -> String {
    let (_, body) = admin("GET", &format!("/api/v1/budgets/{budget}/status"), None).await;
    body["spent"].as_str().unwrap_or("?").into()
}

pub async fn wait_spent(budget: &str, usd: &str) {
    let start = Instant::now();
    loop {
        let now = spent(budget).await;
        if now == usd {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "spent {now}, expected {usd}"
        );
        sleep(Duration::from_millis(100)).await;
    }
}

pub fn chat_request(
    client: &Client,
    path: &str,
    token: Option<&str>,
    model: &str,
    chunks: u32,
    interval_ms: u32,
    stream: bool,
) -> reqwest::RequestBuilder {
    let mut req = client
        .post(format!("{GATEWAY}{path}/v1/chat/completions"))
        .header("x-mock-chunks", chunks.to_string())
        .header("x-mock-interval-ms", interval_ms.to_string())
        .json(&json!({ "model": model, "stream": stream, "messages": [{ "role": "user", "content": "hi" }] }));
    if let Some(token) = token {
        req = req.bearer_auth(token);
    }
    req
}

/// A non-streaming request to `env`'s OpenAI route.
pub async fn chat(env: &str, token: &str, chunks: u32) -> (StatusCode, Value) {
    let resp = chat_request(
        &http(),
        &format!("/env/{env}/openai"),
        Some(token),
        MODEL,
        chunks,
        0,
        false,
    )
    .send()
    .await
    .unwrap();
    let status = resp.status();
    let text = resp.text().await.unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(json!({ "raw": text })),
    )
}

/// Waits until `env`'s OpenAI route is live and its key is accepted.
pub async fn wait_route(env: &str, token: &str) {
    wait_route_at(env, token, "openai").await;
}

/// Waits until `env`'s models are live on its `format` route and its key is
/// accepted.
///
/// One `llm:` block serves every environment, so agentgateway answers 404
/// for any model of an environment it doesn't have yet, and a request for a
/// model the environment lists reaches the provider and is charged. So the
/// probe asks for a model nothing lists (refused before any provider,
/// costing nothing) only to learn that Sekisho's hook takes the key, and the
/// environment is looked up in the config the gateway agent wrote.
pub async fn wait_route_at(env: &str, token: &str, format: &str) {
    let start = Instant::now();
    loop {
        let resp = chat_request(
            &http(),
            &format!("/env/{env}/{format}"),
            Some(token),
            "e2e-probe-not-allowed",
            0,
            0,
            false,
        )
        .send()
        .await
        .unwrap();
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        // A JSON "reason": Sekisho's hook doesn't know the key yet.
        if !body.contains("\"reason\"") {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{format} route for {env}: the key isn't taken: {status} {body}"
        );
        sleep(Duration::from_millis(100)).await;
    }
    let config = loop {
        let config = gateway_config();
        if lists_env(&config, env) {
            break config;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "{env} not in the gateway's config"
        );
        sleep(Duration::from_millis(100)).await;
    };
    // agentgateway reloads a small file about 25 ms after a write. A large
    // one loads slowly, and a write that lands during a load is loaded only
    // after it, so the newest config can take two loads. No request tells
    // which config is loaded without being charged, so wait.
    // `tests/scale.rs` leaves far more behind and waits for a served request.
    let settle = if config.len() > 200_000 { 3500 } else { 500 };
    sleep(Duration::from_millis(settle)).await;
}

/// Whether `yaml` has a model entry (`id: <env>/<model>`) for `env`.
fn lists_env(yaml: &str, env: &str) -> bool {
    let prefix = format!("{env}/");
    yaml.lines().any(|line| {
        line.trim_start()
            .strip_prefix("- id:")
            .is_some_and(|id| id.trim().trim_matches(['\'', '"']).starts_with(&prefix))
    })
}

/// The config file the gateway agent last wrote for agentgateway.
pub fn gateway_config() -> String {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../e2e/docker-compose.yml");
    let out = Command::new("docker")
        .arg("compose")
        .arg("-f")
        .arg(&file)
        .args(["exec", "-T", "gateway-agent", "cat", "/config/config.yaml"])
        .output()
        .expect("docker");
    assert!(
        out.status.success(),
        "reading the gateway config: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("the config is UTF-8")
}

/// An environment of its own, live at the gateway, with a key.
pub async fn fresh_env(prefix: &str) -> (String, String, String) {
    seed().await;
    let env = unique(prefix);
    put_env(&env).await;
    let (id, token) = new_key(&env).await;
    wait_route(&env, &token).await;
    (env, id, token)
}

/// What `docker compose` prints for the stack.
pub fn compose_output(args: &[&str]) -> String {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../e2e/docker-compose.yml");
    let out = Command::new("docker")
        .arg("compose")
        .arg("-f")
        .arg(&file)
        .args(args)
        .output()
        .expect("docker");
    assert!(
        out.status.success(),
        "docker compose {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The audit records whose `column` is `of`, as JSON rows, straight from the
/// database: all that a row holds, and as soon as it is there.
pub fn audit_rows(column: &str, of: &str) -> Vec<Value> {
    rows("audit_events", column, of)
}

/// The model calls recorded in `env`, oldest first, once there are `n`: a
/// call is recorded a moment after its answer, and an estimate a few seconds
/// after.
pub async fn wait_model_calls(env: &str, n: usize) -> Vec<Value> {
    let started = Instant::now();
    loop {
        let calls = rows("model_calls", "environment_name", env);
        if calls.len() >= n {
            return calls;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{} of {n} calls recorded: {calls:#?}",
            calls.len()
        );
        sleep(Duration::from_millis(500)).await;
    }
}

/// The MCP tool calls and agent calls recorded in `env`, oldest first, once
/// there are `n`: a tool call is recorded when its stream has ended.
pub async fn wait_tool_calls(env: &str, n: usize) -> Vec<Value> {
    let started = Instant::now();
    loop {
        let calls = rows("tool_calls", "environment_name", env);
        if calls.len() >= n {
            return calls;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{} of {n} calls recorded: {calls:#?}",
            calls.len()
        );
        sleep(Duration::from_millis(500)).await;
    }
}

/// The audit events `event` of `env`, oldest first, once there are `n`.
/// Refusals are written within the minute that identical ones are collapsed
/// for.
pub async fn wait_audit_events(env: &str, event: &str, n: usize) -> Vec<Value> {
    let started = Instant::now();
    loop {
        let mut found = audit_rows("environment_name", env);
        found.retain(|row| row["event"] == event);
        if found.len() >= n {
            return found;
        }
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "{} of {n} {event} events of {env}: {:#?}",
            found.len(),
            audit_rows("environment_name", env)
        );
        sleep(Duration::from_secs(1)).await;
    }
}

/// Checks that `marker` is nowhere in Sekisho's database, while `there` is:
/// the check is not vacuous.
pub fn assert_nowhere_in_the_database(marker: &str, there: &str) {
    let dump = compose_output(&[
        "exec",
        "-T",
        "postgres",
        "pg_dump",
        "-U",
        "postgres",
        "--data-only",
        "postgres",
    ]);
    assert!(dump.contains(there), "the dump has no {there}");
    // Bytes are dumped as hex.
    let hex: String = marker.bytes().map(|b| format!("{b:02x}")).collect();
    let found: Vec<&str> = dump
        .lines()
        .filter(|line| line.contains(marker) || line.contains(&hex))
        .collect();
    assert!(found.is_empty(), "{marker} was kept: {found:#?}");
}

/// The rows of `table` whose `column` is `of`, oldest first, as JSON.
fn rows(table: &str, column: &str, of: &str) -> Vec<Value> {
    assert!(
        of.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c)),
        "{of}"
    );
    let sql = format!(
        "select row_to_json(t) from {table} t where {column} = '{of}' order by occurred_at, id"
    );
    compose_output(&[
        "exec", "-T", "postgres", "psql", "-U", "postgres", "-tAc", &sql,
    ])
    .lines()
    .filter(|line| !line.trim().is_empty())
    .map(|line| serde_json::from_str(line).expect("a JSON row"))
    .collect()
}

/// The first record of `env` with `reason` on `route`, waited for past the
/// minute identical refusals are collapsed for.
pub async fn wait_audit_row(env: &str, reason: &str, route: &str) -> Value {
    let started = Instant::now();
    loop {
        let found = audit_rows("environment_name", env)
            .into_iter()
            .find(|r| r["reason"] == reason && r["route"] == route);
        if let Some(row) = found {
            return row;
        }
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "no {reason} record of {env} on {route}: {:#?}",
            audit_rows("environment_name", env)
        );
        sleep(Duration::from_secs(5)).await;
    }
}

pub fn compose(args: &[&str]) {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../e2e/docker-compose.yml");
    let status = Command::new("docker")
        .arg("compose")
        .arg("-f")
        .arg(&file)
        .args(args)
        .status()
        .expect("docker");
    assert!(status.success(), "docker compose {args:?}");
}

// --- When Sekisho's hooks can't be reached ---

/// Recreates both replicas of Sekisho, with `fail_open` as the hooks the
/// operator lets fail open (empty for none), and waits until they are up.
/// Both, because each publishes the gateway's config from its own settings:
/// with different ones they overwrite each other.
pub fn recreate_sekisho(fail_open: &str) -> bool {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../e2e/docker-compose.yml");
    Command::new("docker")
        .args(["compose", "-f", file, "up", "-d", "--no-build", "--no-deps"])
        .args(["--force-recreate", "--wait", "sekisho", "sekisho-short"])
        .env("SEKISHO_E2E_FAIL_OPEN", fail_open)
        .status()
        .is_ok_and(|s| s.success())
}

/// Stops both replicas: one left running still asks the MCP servers for their
/// tool lists (D339), which a test would count as a request let through.
pub fn stop_sekisho() -> bool {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../e2e/docker-compose.yml");
    Command::new("docker")
        .args(["compose", "-f", file, "stop", "sekisho", "sekisho-short"])
        .status()
        .is_ok_and(|s| s.success())
}

/// Puts both replicas back as the stack has it if the test fails part way.
pub struct RestoreSekisho;

impl Drop for RestoreSekisho {
    fn drop(&mut self) {
        if std::thread::panicking() {
            recreate_sekisho("");
        }
    }
}

/// Two replicas with a request's hooks apart: the stream guard in `sekisho`,
/// the rate-limit service in `sekisho-short`. Undone when dropped.
pub struct TwoReplicas;

impl TwoReplicas {
    pub async fn start() -> Self {
        let apart = Self; // undone if this fails part way
        assert!(Self::recreate("sekisho-short:9081"), "recreating sekisho");
        let start = Instant::now();
        while !gateway_config().contains("host: sekisho-short:9081") {
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "the gateway config never named the second replica"
            );
            sleep(Duration::from_secs(1)).await;
        }
        sleep(Duration::from_secs(2)).await; // agentgateway reads it
        apart
    }

    fn recreate(target: &str) -> bool {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../e2e/docker-compose.yml");
        Command::new("docker")
            .args(["compose", "-f", file, "up", "-d", "--no-build", "--no-deps"])
            .args(["--force-recreate", "--wait", "sekisho", "sekisho-short"])
            .env("SEKISHO_E2E_RATELIMIT_TARGET", target)
            .status()
            .is_ok_and(|s| s.success())
    }
}

impl Drop for TwoReplicas {
    fn drop(&mut self) {
        let restored = Self::recreate("");
        if !std::thread::panicking() {
            assert!(restored, "restoring sekisho");
        }
    }
}

/// How the rendered config sets `hook`'s ("extAuthz" or "extProc") failure
/// mode in each route: (route name, mode).
pub fn failure_modes(config: &str, hook: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    // What comes before the first route is the config's `llm` section, which
    // holds the model routes' policies.
    for (at, route) in config.split("\n- name: ").enumerate() {
        let name = match at {
            0 => "llm",
            _ => route.lines().next().unwrap_or_default(),
        }
        .to_owned();
        let Some(at) = route.find(&format!("\n    {hook}:\n")) else {
            continue;
        };
        let mode = route[at..]
            .lines()
            .find_map(|line| line.trim().strip_prefix("failureMode: "))
            .unwrap_or_default();
        found.push((name, mode.to_owned()));
    }
    found
}

/// The gateway's config, once the model routes' policies (the config's `llm`
/// section) have `hook` in `mode`.
pub async fn config_where_models(hook: &str, mode: &str) -> String {
    let start = Instant::now();
    loop {
        let config = gateway_config();
        let seen = failure_modes(&config, hook);
        if seen
            .iter()
            .any(|(name, m)| !name.starts_with("mcp-") && !name.starts_with("a2a.") && m == mode)
        {
            return config;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "no model route got {hook} {mode}: {seen:?}"
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

pub fn median(mut values: Vec<Duration>) -> Duration {
    values.sort();
    values[values.len() / 2]
}

// Requests as each coding tool sends them, what reached the mock, and what
// was charged: shared by `tests/e2e.rs` and `tests/hosts.rs`.

/// A fresh environment for `models` with a $1 budget and a key, live on its
/// `format` route: (env, key id, token, budget id). Names start with `via-`
/// so they sort after `data-team`: the bare route of plan 1's latency test
/// serves the provider of the first model entry of an OpenAI kind, by
/// environment name.
pub async fn cloud_env(
    prefix: &str,
    models: &[&str],
    format: &str,
) -> (String, String, String, String) {
    let env = unique(&format!("via-{prefix}"));
    put_env_models(&env, models).await;
    let budget = env_budget(&env, "1").await;
    let (id, token) = new_key(&env).await;
    wait_route_at(&env, &token, format).await;
    (env, id, token, budget)
}

/// An environment on the mock's built-in Anthropic provider, with a $1
/// budget: (env, key id, token, budget id).
pub async fn claude_env(prefix: &str) -> (String, String, String, String) {
    seed().await;
    ensure(
        "/api/v1/providers",
        json!({
            "name": "mock-anthropic", "kind": "anthropic", "base_url": "http://mock-model:8000",
            "api_key": ANTHROPIC_KEY, "allow_private_network": true
        }),
    )
    .await;
    ensure(
        "/api/v1/models",
        json!({ "name": CLAUDE_MODEL, "provider": "mock-anthropic", "input_price": "3", "output_price": "15" }),
    )
    .await;
    cloud_env(prefix, &[CLAUDE_MODEL], "anthropic").await
}

/// agentgateway's Claude factor for a Claude model without a version,
/// rounded as Sekisho rounds an estimated answer.
pub fn claude(tokens: i64) -> i64 {
    (tokens as f64 * 1.3).round() as i64
}

/// The o200k tokens of `deltas`, each counted on its own as the stream hook
/// counts them.
pub fn o200k(deltas: &[String]) -> i64 {
    deltas.iter().map(|d| count_text(d) as i64).sum()
}

/// An Anthropic Messages request as Claude Code sends it: the Sekisho token
/// as both `Authorization` and `x-api-key`.
pub fn messages_request(
    env: &str,
    token: &str,
    model: &str,
    chunks: u32,
    interval_ms: u32,
    stream: bool,
) -> reqwest::RequestBuilder {
    http()
        .post(format!("{GATEWAY}/env/{env}/anthropic/v1/messages"))
        .bearer_auth(token)
        .header("x-api-key", token)
        .header("anthropic-version", "2023-06-01")
        .header("x-mock-chunks", chunks.to_string())
        .header("x-mock-interval-ms", interval_ms.to_string())
        .json(&json!({
            "model": model, "max_tokens": 64, "stream": stream,
            "messages": [{ "role": "user", "content": "hi" }]
        }))
}

/// An OpenAI Responses request as Codex sends it.
pub fn responses_request(
    env: &str,
    token: &str,
    model: &str,
    chunks: u32,
    interval_ms: u32,
    stream: bool,
) -> reqwest::RequestBuilder {
    http()
        .post(format!("{GATEWAY}/env/{env}/openai/v1/responses"))
        .bearer_auth(token)
        .header("x-mock-chunks", chunks.to_string())
        .header("x-mock-interval-ms", interval_ms.to_string())
        .json(&json!({ "model": model, "input": "hi", "stream": stream }))
}

/// The requests the mock received since `before`, each checked to carry no
/// Sekisho token in any header or in its path.
pub async fn requests_since(before: usize) -> Vec<Value> {
    let seen = mock_requests().await;
    let new = seen[before..].to_vec();
    for r in &new {
        assert!(!r["path"].as_str().unwrap().contains("sek_"), "{r}");
        let headers = r["headers"].as_object().unwrap();
        assert!(
            headers
                .values()
                .all(|v| !v.as_str().unwrap().contains("sek_")),
            "{r}"
        );
    }
    new
}

/// The one request the mock received since `before`, checked to carry no
/// Sekisho token and no client credential header.
pub async fn the_request_since(before: usize) -> Value {
    let new = requests_since(before).await;
    assert_eq!(new.len(), 1, "{new:?}");
    let r = new[0].clone();
    for client_header in ["x-api-key", "api-key"] {
        assert!(
            r["headers"].get(client_header).is_none(),
            "{client_header}: {r}"
        );
    }
    r
}

pub fn header<'a>(r: &'a Value, name: &str) -> &'a str {
    r["headers"][name].as_str().unwrap_or_default()
}

/// `usd` as a budget's status shows it ("0.000249"), in micro-USD.
pub fn micro_usd(usd: &str) -> i64 {
    let (whole, fraction) = usd.split_once('.').unwrap_or((usd, ""));
    let fraction = format!("{fraction:0<6}");
    let whole: i64 = whole
        .parse()
        .unwrap_or_else(|_| panic!("not an amount: {usd}"));
    whole * 1_000_000 + fraction[..6].parse::<i64>().unwrap()
}

/// The answer text of each complete server-sent event in `sse`, in the
/// OpenAI chat, Anthropic Messages or OpenAI Responses format.
pub fn deltas(sse: &str) -> Vec<String> {
    let complete = &sse[..sse.rfind('\n').map_or(0, |end| end + 1)];
    complete
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .filter_map(|data| serde_json::from_str::<Value>(data.trim_start()).ok())
        .filter_map(|event| {
            event["choices"][0]["delta"]["content"]
                .as_str()
                .or(event["delta"]["text"].as_str())
                .or((event["type"] == "response.output_text.delta")
                    .then(|| event["delta"].as_str())
                    .flatten())
                .map(str::to_owned)
        })
        .collect()
}

/// Streams `request` until `keep` answer deltas have arrived, then hangs up
/// as a client does on Esc. Returns the deltas read.
pub async fn read_then_hang_up(request: reqwest::RequestBuilder, keep: usize) -> Vec<String> {
    let mut resp = request.send().await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mut text = String::new();
    while let Some(bytes) = resp.chunk().await.unwrap() {
        text.push_str(&String::from_utf8_lossy(&bytes));
        let read = deltas(&text);
        if read.len() >= keep {
            return read; // dropping the response closes the connection
        }
    }
    panic!("the stream ended before {keep} deltas: {text}");
}

/// How the mock's stream sent with `x-mock-stream-id: id` ended, once it
/// has: `{"id", "sent", "of", "closed"}`, `closed` when the connection
/// closed before the stream's last event. Waits up to 10 s.
pub async fn mock_stream_end(id: &str) -> Value {
    let start = Instant::now();
    loop {
        let ends: Vec<Value> = http()
            .get(format!("{MOCK}/_streams"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(end) = ends.into_iter().find(|e| e["id"] == id) {
            return end;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the mock's stream {id} didn't end within 10 s"
        );
        sleep(Duration::from_millis(100)).await;
    }
}

/// Reads a whole streamed answer and returns its text.
pub async fn read_stream(request: reqwest::RequestBuilder) -> String {
    let resp = request.send().await.unwrap();
    let status = resp.status();
    let text = resp.text().await.unwrap();
    assert_eq!(status, StatusCode::OK, "{text}");
    text
}

/// Waits up to 10 s for `budget` to be charged, then a second more for any
/// second charge, and returns its spend in micro-USD.
pub async fn charged(budget: &str) -> i64 {
    let start = Instant::now();
    loop {
        if micro_usd(&spent(budget).await) > 0 {
            sleep(Duration::from_secs(1)).await;
            return micro_usd(&spent(budget).await);
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "nothing charged within 10 s"
        );
        sleep(Duration::from_millis(100)).await;
    }
}

/// Waits up to 10 s for `budget`'s spend to reach exactly `micro` micro-USD.
pub async fn wait_charged(budget: &str, micro: i64) {
    let start = Instant::now();
    loop {
        let now = micro_usd(&spent(budget).await);
        if now == micro {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "charged {now} micro-USD, expected {micro}"
        );
        sleep(Duration::from_millis(100)).await;
    }
}

pub fn assert_between(spent: i64, low: i64, high: i64) {
    println!("charged {spent} micro-USD; expected {low}..={high}");
    assert!(
        (low..=high).contains(&spent),
        "charged {spent} micro-USD, expected {low}..={high}"
    );
}

// ------------------------------------------------------------ catalogs (plan 3)

/// The mock as Sekisho reaches it inside the stack: Git, the registry,
/// agent cards and GitHub.
pub const MOCK_INTERNAL: &str = "http://mock-model:8000";

/// A repository on the mock, as Sekisho clones it.
pub fn git_url(repo: &str) -> String {
    format!("{MOCK_INTERNAL}/git/{repo}.git")
}

pub(crate) async fn mock_call(method: reqwest::Method, path: &str, body: Value) -> Value {
    let r = http()
        .request(method, format!("{MOCK}{path}"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{path}: {}", r.status());
    r.json().await.unwrap_or(Value::Null)
}

/// Commits `files` (path, text) on the mock repository's `main`: the commit.
pub async fn git_commit(repo: &str, files: &[(&str, &str)]) -> String {
    let files: serde_json::Map<String, Value> = files
        .iter()
        .map(|(p, t)| ((*p).to_owned(), Value::String((*t).to_owned())))
        .collect();
    let body = mock_call(
        reqwest::Method::POST,
        &format!("/_git/{repo}/commit"),
        serde_json::json!({ "files": files }),
    )
    .await;
    body["commit"].as_str().unwrap().to_owned()
}

/// Removes `paths` on the mock repository's `main`: the commit.
pub async fn git_remove(repo: &str, paths: &[&str]) -> String {
    let body = mock_call(
        reqwest::Method::POST,
        &format!("/_git/{repo}/commit"),
        serde_json::json!({ "remove": paths }),
    )
    .await;
    body["commit"].as_str().unwrap().to_owned()
}

/// Points the mock registry's `repo:tag` at `digest`.
pub async fn set_image(repo: &str, tag: &str, digest: &str) {
    mock_call(
        reqwest::Method::PUT,
        &format!("/_registry/{repo}/{tag}"),
        serde_json::json!({ "digest": digest }),
    )
    .await;
}

/// Serves `card` as the mock agent's v1.0 card.
pub async fn set_card(agent: &str, card: Value) {
    mock_call(reqwest::Method::PUT, &format!("/_cards/{agent}"), card).await;
}

/// Adds a source of `kind` reading the mock repository `repo`, and waits
/// for its first sync: its report.
pub async fn add_source(name: &str, kind: &str, repo: &str) -> Value {
    let (s, body) = admin(
        "POST",
        "/api/v1/catalog-sources",
        Some(serde_json::json!({
            "name": name, "kind": kind, "url": git_url(repo), "allow_private_network": true
        })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    wait_sync(name, None).await
}

/// The latest sync's report once it isn't `after` (a sync ID).
pub async fn wait_sync(source: &str, after: Option<&str>) -> Value {
    let path = format!("/api/v1/catalog-sources/{source}/syncs/latest");
    for _ in 0..600 {
        let (s, body) = admin("GET", &path, None).await;
        if s == StatusCode::OK && body["id"].as_str() != after {
            return body;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no new sync of {source}");
}

/// Syncs `source` now and waits for the report.
pub async fn sync_now(source: &str) -> Value {
    let path = format!("/api/v1/catalog-sources/{source}/syncs/latest");
    let (_, before) = admin("GET", &path, None).await;
    let before = before["id"].as_str().map(str::to_owned);
    loop {
        let (s, body) = admin(
            "POST",
            &format!("/api/v1/catalog-sources/{source}/sync"),
            None,
        )
        .await;
        match s {
            StatusCode::ACCEPTED => break,
            StatusCode::CONFLICT => tokio::time::sleep(Duration::from_millis(200)).await,
            _ => panic!("sync of {source}: {s} {body}"),
        }
    }
    wait_sync(source, before.as_deref()).await
}

/// A v1.0 card for a mock A2A agent at `url`.
pub fn agent_card(url: &str) -> Value {
    serde_json::json!({
        "name": "Agent", "description": "An agent.", "version": "1.0.0",
        "supportedInterfaces": [
            {"url": url, "protocolBinding": "JSONRPC", "protocolVersion": "1.0"}
        ],
        "capabilities": {"streaming": true}, "skills": []
    })
}

/// The first answer to request `id` in `response`.
pub async fn mcp_answer(mut response: reqwest::Response, id: i64) -> Value {
    let stream = response
        .headers()
        .get("content-type")
        .is_some_and(|v| v.to_str().unwrap().starts_with("text/event-stream"));
    if !stream {
        let text = response.text().await.unwrap();
        return serde_json::from_str(&text).unwrap_or(Value::String(text));
    }
    let mut seen = String::new();
    while let Some(chunk) = response.chunk().await.unwrap() {
        seen.push_str(&String::from_utf8_lossy(&chunk));
        for line in seen.lines() {
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            if let Ok(message) = serde_json::from_str::<Value>(data.trim())
                && message["id"] == id
            {
                return message;
            }
        }
    }
    Value::String(seen)
}

// --- What the hook read about a client (plan 6) ---

/// An address a test claims as the connection's own, in `x-sekisho-peer`.
pub const FORGED_PEER: &str = "6.6.6.6";

/// The `X-Forwarded-For` line a proxy before the gateway would add after the
/// client's own. The stack trusts the gateway's peer
/// (`SEKISHO_TRUSTED_PROXIES`), so this is the address the hook should read.
pub const FORWARDED_ADDRESS: &str = "203.0.113.9";

/// What a test sends to show that a client's own words don't say who it is
/// connected from, or what the hook answered: forged `x-sekisho-*` headers,
/// and an `X-Forwarded-For` line of its own before the proxy's.
pub const FORGED_CONTEXT: [(&str, &str); 5] = [
    ("x-sekisho-peer", FORGED_PEER),
    ("x-sekisho-tool-version", "forged"),
    ("x-sekisho-session", "forged"),
    ("x-forwarded-for", "7.7.7.7"),
    ("x-forwarded-for", FORWARDED_ADDRESS),
];

/// Waits until the hook has logged a request on `route` by Claude Code at
/// `version` (`sekisho_hooks::context`, at debug, which only the e2e build
/// shows), and checks that the client address it read is
/// [`FORWARDED_ADDRESS`], for a request that sent [`FORGED_CONTEXT`]. That
/// shows the hook got every `X-Forwarded-For` line, not the first alone, and
/// started from the gateway's own peer, not the forged one.
pub async fn hook_saw_claude_code(version: &str, route: &str) {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../e2e/docker-compose.yml");
    let wanted = [
        format!("version=\"{version}\""),
        format!("route=\"{route}\""),
        "tool=\"claude-code\"".to_owned(),
    ];
    let start = Instant::now();
    let line = loop {
        let out = Command::new("docker")
            .arg("compose")
            .arg("-f")
            .arg(&file)
            .args(["logs", "--no-color", "--no-log-prefix", "sekisho"])
            .output()
            .expect("docker");
        assert!(out.status.success(), "docker compose logs: {out:?}");
        // The server colours its field names.
        let found = plain(&String::from_utf8_lossy(&out.stdout))
            .lines()
            .find(|line| wanted.iter().all(|part| line.contains(part.as_str())))
            .map(str::to_owned);
        if let Some(line) = found {
            break line;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the hook logged no {route} request of Claude Code {version}"
        );
        sleep(Duration::from_millis(200)).await;
    };
    let client = line
        .split_whitespace()
        .find_map(|word| word.strip_prefix("client="))
        .unwrap_or_else(|| panic!("no client address: {line}"));
    assert_eq!(client, FORWARDED_ADDRESS, "{line}");
}

/// `text` without its ANSI colour sequences.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            chars.by_ref().find(|c| *c == 'm');
        } else {
            out.push(c);
        }
    }
    out
}
