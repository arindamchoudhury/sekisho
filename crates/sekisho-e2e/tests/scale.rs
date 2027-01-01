//! Many environments at the gateway (plan 1d, design risk 9; plan 5, risk 4):
//! one `llm:` block with a model entry per environment and model, and for
//! every environment an MCP endpoint with five servers that sign people in,
//! and an agent. It then holds 1,000 idle MCP streams open, each sent a
//! keep-alive every second through Sekisho's stream hook.
//!
//! It adds 100 environments, the size Sekisho is designed for (D401). They
//! stay behind and slow each later config load, which can then take longer
//! than `wait_route` waits, so run it last; `make e2e` leaves it out
//! of both runs of the suite and runs it once after them. It needs more than
//! 1,000 open files:
//!
//! ```text
//! ulimit -n 4096
//! cargo test -p sekisho-e2e --test scale -- --ignored --nocapture
//! docker compose -f e2e/docker-compose.yml down -v
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use reqwest::{Client, RequestBuilder, StatusCode};
use sekisho_e2e::*;
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep};
use url::Url;

/// The size Sekisho is designed for (D401).
const MORE_ENVIRONMENTS: usize = 100;
/// [`MODEL`] first: the route without hooks serves the models of one
/// environment only, and that one is sure to be among them.
const MODELS: [&str; 5] = [
    MODEL,
    "scale-model-1",
    "scale-model-2",
    "scale-model-3",
    "scale-model-4",
];
const SERVERS: usize = 5;
const STREAMS: usize = 1000;
/// The mock as agentgateway and Sekisho reach it.
const UPSTREAM: &str = "mock-model:8000";
const PROTOCOL: &str = "2025-11-25";
/// The design's target for a change to be live at the gateway.
const LIVE: Duration = Duration::from_secs(5);

/// What every environment lists, and the person who uses them.
struct World {
    email: String,
    password: String,
    /// Their session on Sekisho's API.
    api: String,
    servers: Vec<String>,
    agent: String,
}

async fn world() -> World {
    seed().await;
    for model in MODELS {
        ensure(
            "/api/v1/models",
            json!({ "name": model, "provider": "mock", "input_price": "3", "output_price": "15" }),
        )
        .await;
    }
    let source = unique("scale");
    let agent = unique("scale-agent");
    set_card(&agent, agent_card(&format!("{MOCK_INTERNAL}/a2a/{agent}"))).await;
    let servers: String = (0..SERVERS)
        .map(|i| {
            format!(
                "- apiVersion: sekisho/v1alpha1\n  kind: MCPServer\n  name: s{i}\n  \
                 remote:\n    url: {MOCK_INTERNAL}/mcp/{source}-s{i}/auth-oauth\n  \
                 sign_in: oauth\n"
            )
        })
        .collect();
    let helper = format!(
        "apiVersion: sekisho/v1alpha1\nkind: A2AAgent\nname: helper\n\
         description: The helper agent.\nurl: {MOCK_INTERNAL}/a2a/{agent}\n"
    );
    git_commit(
        &source,
        &[("servers.yaml", &servers), ("helper.yaml", &helper)],
    )
    .await;
    let report = add_source(&source, "catalog", &source).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    let email = format!("{}@example.com", unique("scale-person"));
    let (_, password) = invite(&admin_token().await, &email, &[GROUP]).await;
    let api = sign_in(&email, &password).await.access;
    World {
        email,
        password,
        api,
        servers: (0..SERVERS).map(|i| format!("s{i}@{source}")).collect(),
        agent: format!("helper@{source}"),
    }
}

impl World {
    async fn save(&self, env: &str) {
        let (s, body) = admin(
            "PUT",
            &format!("/api/v1/environments/{env}"),
            Some(json!({
                "models": MODELS, "access_groups": [GROUP],
                "mcp_servers": self.servers, "a2a_agents": [self.agent],
            })),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{body}");
    }

    /// The person's key for `env`, which uses their connections.
    async fn key(&self, env: &str) -> String {
        let body = json!({
            "environment": env, "name": unique("key"), "personal_connections": true,
            "expires_at": in_a_month()
        });
        let (s, body) = by(&self.api, "POST", "/api/v1/me/keys", Some(body)).await;
        assert_eq!(s, StatusCode::CREATED, "{body}");
        body["token"].as_str().unwrap().to_owned()
    }

    /// Connects the person's account at each server, through `env`. The
    /// connections serve every environment with the same servers.
    async fn connect(&self, env: &str) {
        for i in 0..SERVERS {
            let body = json!({ "environment": env, "server": format!("s{i}") });
            let (s, body) = by(&self.api, "POST", "/api/v1/me/connections", Some(body)).await;
            assert_eq!(s, StatusCode::OK, "{body}");
            let link = Url::parse(body["url"].as_str().unwrap()).unwrap();
            let (status, page) =
                connect_upstream(&self.email, &self.password, link, UPSTREAM).await;
            assert_eq!(status, StatusCode::OK, "{page}");
        }
    }
}

/// An MCP session on `env`'s endpoint.
struct Session {
    env: String,
    key: String,
    id: String,
}

fn post(client: &Client, env: &str, key: &str, message: &Value) -> RequestBuilder {
    client
        .post(format!("{GATEWAY}/env/{env}/mcp"))
        .bearer_auth(key)
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", PROTOCOL)
        .json(message)
}

impl Session {
    /// `initialize` and `initialized`; the status when the endpoint refuses.
    async fn open(client: &Client, env: &str, key: &str) -> Result<Self, String> {
        let initialize = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": PROTOCOL, "capabilities": {},
            "clientInfo": { "name": "scale", "version": "1" }
        } });
        let response = post(client, env, key, &initialize)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let status = response.status();
        let id = response
            .headers()
            .get("mcp-session-id")
            .map(|v| v.to_str().unwrap().to_owned());
        let answer = mcp_answer(response, 1).await;
        let Some(id) = id.filter(|_| status == StatusCode::OK && answer["result"].is_object())
        else {
            return Err(format!("{status} {answer}"));
        };
        let session = Self {
            env: env.to_owned(),
            key: key.to_owned(),
            id,
        };
        let ready = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        let response = session
            .post(client, &ready)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !response.status().is_success() {
            return Err(format!("initialized: {}", response.status()));
        }
        Ok(session)
    }

    fn post(&self, client: &Client, message: &Value) -> RequestBuilder {
        post(client, &self.env, &self.key, message).header("mcp-session-id", &self.id)
    }

    async fn request(&self, client: &Client, method: &str, params: Value) -> Value {
        let message = json!({ "jsonrpc": "2.0", "id": 2, "method": method, "params": params });
        let response = self.post(client, &message).send().await.unwrap();
        mcp_answer(response, 2).await
    }

    /// Whether it lists every server's `echo` and the agent.
    async fn lists_all(&self, client: &Client) -> bool {
        let answer = self.request(client, "tools/list", json!({})).await;
        let names: BTreeSet<&str> = answer["result"]["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["name"].as_str())
            .collect();
        (0..SERVERS).all(|i| names.contains(format!("s{i}_echo").as_str()))
            && names.contains("sekisho_ask_helper")
    }

    /// The median time of 50 calls to a server's `echo`, after five to warm
    /// up: each is a token exchange too.
    async fn call_median(&self, client: &Client) -> Duration {
        let mut times = Vec::new();
        for i in 0..55 {
            let params = json!({ "name": "s0_echo", "arguments": { "text": "hello" } });
            let started = Instant::now();
            let answer = self.request(client, "tools/call", params).await;
            assert_eq!(answer["result"]["content"][0]["text"], "hello", "{answer}");
            if i >= 5 {
                times.push(started.elapsed());
            }
        }
        median(times)
    }
}

/// The medians of 50 one-chunk chat requests to `env`'s first model and to
/// the route without hooks, taken in turns, after five of each to warm up.
async fn model_medians(env: &str, key: &str) -> (Duration, Duration) {
    let client = http();
    let time = async |path: &str, token: Option<&str>| {
        let started = Instant::now();
        let resp = chat_request(&client, path, token, MODELS[0], 1, 0, false)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
        resp.bytes().await.unwrap();
        started.elapsed()
    };
    let path = format!("/env/{env}/openai");
    let (mut bare, mut hooked) = (Vec::new(), Vec::new());
    for i in 0..55 {
        let b = time("/bare/openai", None).await;
        let h = time(&path, Some(key)).await;
        if i >= 5 {
            bare.push(b);
            hooked.push(h);
        }
    }
    (median(bare), median(hooked))
}

/// Polls a model request to `env` until it is served, and returns the time
/// since `saved`. Gives up after a minute; the caller judges the time.
async fn model_live(env: &str, key: &str, saved: Instant) -> Duration {
    loop {
        let resp = chat_request(
            &http(),
            &format!("/env/{env}/openai"),
            Some(key),
            MODELS[0],
            1,
            0,
            false,
        )
        .send()
        .await
        .unwrap();
        if resp.status() == StatusCode::OK {
            return saved.elapsed();
        }
        assert!(
            saved.elapsed() < Duration::from_secs(60),
            "{env} never served a model: {}",
            resp.status()
        );
        sleep(Duration::from_millis(50)).await;
    }
}

/// The same for `env`'s endpoint: a session that lists every server and the
/// agent.
async fn mcp_live(env: &str, key: &str, saved: Instant) -> (Duration, Session) {
    let client = http();
    loop {
        let seen = match Session::open(&client, env, key).await {
            Ok(session) if session.lists_all(&client).await => {
                return (saved.elapsed(), session);
            }
            Ok(_) => "not every server is listed".to_owned(),
            Err(e) => e,
        };
        assert!(
            saved.elapsed() < Duration::from_secs(60),
            "{env} never listed everything: {seen}"
        );
        sleep(Duration::from_millis(100)).await;
    }
}

/// One idle stream: how many chunks it has had, and whether it has ended.
#[derive(Clone, Default)]
struct Idle {
    chunks: Arc<AtomicU64>,
    ended: Arc<AtomicBool>,
}

/// `STREAMS` sessions spread over `envs`, each with its stream for server
/// messages open and read. Dropping the set closes them.
async fn open_streams(envs: &[(String, String)]) -> (Vec<Idle>, JoinSet<()>) {
    // No time limit: these stay open.
    let client = Client::new();
    let permits = Arc::new(Semaphore::new(20));
    let mut opening = JoinSet::new();
    for i in 0..STREAMS {
        let (env, key) = envs[i % envs.len()].clone();
        let (client, permits) = (client.clone(), permits.clone());
        opening.spawn(async move {
            let _permit = permits.acquire_owned().await.unwrap();
            let session = Session::open(&client, &env, &key)
                .await
                .unwrap_or_else(|e| panic!("stream {i}, {env}: {e}"));
            let stream = client
                .get(format!("{GATEWAY}/env/{env}/mcp"))
                .bearer_auth(&key)
                .header("accept", "text/event-stream")
                .header("mcp-protocol-version", PROTOCOL)
                .header("mcp-session-id", &session.id)
                .send()
                .await
                .unwrap_or_else(|e| panic!("stream {i}, {env}: {e}"));
            assert_eq!(stream.status(), StatusCode::OK, "stream {i}, {env}");
            stream
        });
    }
    let mut streams = Vec::new();
    let mut reading = JoinSet::new();
    while let Some(opened) = opening.join_next().await {
        let mut stream = opened.expect("every stream opens");
        let idle = Idle::default();
        streams.push(idle.clone());
        reading.spawn(async move {
            while let Ok(Some(_)) = stream.chunk().await {
                idle.chunks.fetch_add(1, Ordering::Relaxed);
            }
            idle.ended.store(true, Ordering::Relaxed);
        });
    }
    (streams, reading)
}

/// Over ten seconds: how many streams have ended, and the fewest chunks one
/// of them got. A keep-alive comes every second.
async fn watch(streams: &[Idle]) -> (usize, u64) {
    let had: Vec<u64> = streams
        .iter()
        .map(|s| s.chunks.load(Ordering::Relaxed))
        .collect();
    sleep(Duration::from_secs(10)).await;
    let ended = streams
        .iter()
        .filter(|s| s.ended.load(Ordering::Relaxed))
        .count();
    let fewest = streams
        .iter()
        .zip(had)
        .map(|(s, had)| s.chunks.load(Ordering::Relaxed) - had)
        .min()
        .unwrap_or_default();
    (ended, fewest)
}

/// Each container's CPU, as a percentage of one core averaged over five
/// samples, and its memory at the last.
fn cpu() -> BTreeMap<String, (f64, String)> {
    const SAMPLES: u32 = 5;
    let containers = ["agentgateway", "sekisho", "mock-model", "postgres"]
        .map(|service| format!("sekisho-e2e-{service}-1"));
    let mut seen: BTreeMap<String, (f64, String)> = BTreeMap::new();
    for _ in 0..SAMPLES {
        let out = Command::new("docker")
            .args(["stats", "--no-stream", "--format"])
            .arg("{{.Name}}\t{{.CPUPerc}}\t{{.MemUsage}}")
            .args(&containers)
            .output()
            .expect("docker");
        assert!(out.status.success(), "docker stats");
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let mut parts = line.split('\t');
            let (name, percent, memory) = (
                parts.next().unwrap(),
                parts.next().unwrap(),
                parts.next().unwrap(),
            );
            let entry = seen.entry(name.to_owned()).or_default();
            entry.0 += percent.trim_end_matches('%').parse::<f64>().unwrap() / f64::from(SAMPLES);
            entry.1 = memory.to_owned();
        }
    }
    seen
}

fn print_cpu(when: &str) {
    for (name, (percent, memory)) in cpu() {
        println!("CPU {when}: {name} {percent:.1}% {memory}");
    }
}

/// The config versions the gateway agent has written, in order.
fn applied_versions() -> Vec<u64> {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../e2e/docker-compose.yml");
    let out = Command::new("docker")
        .args(["compose", "-f"])
        .arg(&file)
        .args(["logs", "--no-color", "gateway-agent"])
        .output()
        .expect("docker");
    assert!(out.status.success(), "the gateway agent's logs");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|line| line.contains("gateway config applied"))
        .map(|line| {
            // The log colors its fields: drop the escape sequences.
            let mut plain = String::new();
            let mut escape = false;
            for c in line.chars() {
                match c {
                    '\u{1b}' => escape = true,
                    'm' if escape => escape = false,
                    _ if !escape => plain.push(c),
                    _ => {}
                }
            }
            plain
                .split("version=")
                .nth(1)
                .and_then(|v| v.split_whitespace().next())
                .and_then(|v| v.parse().ok())
                .unwrap_or_else(|| panic!("no version in {plain}"))
        })
        .collect()
}

#[tokio::test]
#[ignore]
async fn many_environments_add_no_latency() {
    // Every target is measured before any is judged.
    let mut missed: Vec<String> = Vec::new();
    let mut check = |held: bool, what: String| {
        if !held {
            println!("MISSED: {what}");
            missed.push(what);
        }
    };
    let written_before = applied_versions().len();
    let world = world().await;
    let client = http();

    let first = unique("via-scale-first");
    let saved = Instant::now();
    world.save(&first).await;
    let first_key = world.key(&first).await;
    let live = model_live(&first, &first_key, saved).await;
    println!("our first environment was live {live:?} after it was saved");
    world.connect(&first).await;
    let (_, session) = mcp_live(&first, &first_key, saved).await;
    let (bare, before) = model_medians(&first, &first_key).await;
    let call_before = session.call_median(&client).await;
    println!(
        "with one environment of ours: model {bare:?} without hooks, {before:?} with; an MCP call {call_before:?}"
    );

    let started = Instant::now();
    let mut envs = Vec::new();
    for i in 0..MORE_ENVIRONMENTS {
        let env = unique(&format!("via-scale-{i:03}"));
        world.save(&env).await;
        envs.push(env);
    }
    let last_saved = Instant::now();
    println!(
        "added {MORE_ENVIRONMENTS} environments x {} models, {SERVERS} servers and an agent in {:?}",
        MODELS.len(),
        started.elapsed()
    );
    let last = envs.last().unwrap().clone();
    let last_key = world.key(&last).await;
    let model = model_live(&last, &last_key, last_saved).await;
    let (mcp, session) = mcp_live(&last, &last_key, last_saved).await;
    println!(
        "the last of the {MORE_ENVIRONMENTS} was live after it was saved: model {model:?}, MCP {mcp:?}"
    );
    check(
        model < LIVE,
        format!("the last of a burst: model {model:?}"),
    );
    check(mcp < LIVE, format!("the last of a burst: MCP {mcp:?}"));

    let (bare, after) = model_medians(&last, &last_key).await;
    let call_after = session.call_median(&client).await;
    println!(
        "with {MORE_ENVIRONMENTS} more: model {bare:?} without hooks, {after:?} with; an MCP call {call_after:?}"
    );
    check(
        after.saturating_sub(before) < Duration::from_millis(2),
        format!("the median grew by {:?}", after.saturating_sub(before)),
    );

    // A new environment is still live within 5 s of being saved.
    let newest = unique("via-scale-newest");
    let saved = Instant::now();
    world.save(&newest).await;
    let newest_key = world.key(&newest).await;
    let model = model_live(&newest, &newest_key, saved).await;
    let (mcp, _) = mcp_live(&newest, &newest_key, saved).await;
    println!("a new environment was live after it was saved: model {model:?}, MCP {mcp:?}");
    check(model < LIVE, format!("a new environment: model {model:?}"));
    check(mcp < LIVE, format!("a new environment: MCP {mcp:?}"));

    let mut keyed = Vec::new();
    for env in envs {
        let key = world.key(&env).await;
        keyed.push((env, key));
    }
    print_cpu("with no streams");
    let started = Instant::now();
    let (streams, reading) = open_streams(&keyed).await;
    println!("opened {STREAMS} streams in {:?}", started.elapsed());
    let (ended, fewest) = watch(&streams).await;
    println!("in 10 s: {ended} streams ended, the quietest got {fewest} chunks");
    check(ended == 0, format!("{ended} streams ended by themselves"));
    check(
        fewest >= 5,
        format!("a stream got {fewest} keep-alives in 10 s"),
    );
    print_cpu("with the streams");

    let (bare, streaming) = model_medians(&last, &last_key).await;
    let (_, session) = mcp_live(&last, &last_key, Instant::now()).await;
    let call_streaming = session.call_median(&client).await;
    println!(
        "with {STREAMS} streams: model {bare:?} without hooks, {streaming:?} with; an MCP call {call_streaming:?}"
    );
    check(
        streaming.saturating_sub(bare) < Duration::from_millis(5),
        format!(
            "hooks add {:?} with the streams open",
            streaming.saturating_sub(bare)
        ),
    );

    let late = unique("via-scale-late");
    let saved = Instant::now();
    world.save(&late).await;
    let late_key = world.key(&late).await;
    let model = model_live(&late, &late_key, saved).await;
    let (mcp, _) = mcp_live(&late, &late_key, saved).await;
    println!("with the streams, a new environment was live: model {model:?}, MCP {mcp:?}");
    check(model < LIVE, format!("with the streams: model {model:?}"));
    check(mcp < LIVE, format!("with the streams: MCP {mcp:?}"));
    // The reload ends no stream (D264).
    let (ended, fewest) = watch(&streams).await;
    println!("after the reload: {ended} streams ended, the quietest got {fewest} chunks");
    check(ended == 0, format!("{ended} streams ended at a reload"));
    check(
        fewest >= 5,
        format!("a stream got {fewest} keep-alives in 10 s after the reload"),
    );
    drop(reading);

    // Each version is written once (D311).
    let written = applied_versions().split_off(written_before);
    let versions: BTreeSet<&u64> = written.iter().collect();
    println!(
        "the gateway agent wrote {} configs, {} versions",
        written.len(),
        versions.len()
    );
    assert!(!written.is_empty());
    check(
        written.len() == versions.len(),
        "a version was written twice".to_owned(),
    );
    println!("gateway config: {} bytes", gateway_config().len());
    assert!(missed.is_empty(), "missed: {missed:#?}");
}
