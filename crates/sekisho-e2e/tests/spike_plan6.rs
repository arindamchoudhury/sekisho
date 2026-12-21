//! The spike of plan 6, task 2: request IDs, the headers `extAuthz` is shown
//! and the trace channel, against the pinned agentgateway. Kept as regression
//! checks for a bump of the gateway; each asserts what the gateway does, with a
//! comment where that differs from what plan 6 assumed. The note is
//! `.private/research/spike-plan-6.md`.
//!
//! The stack's own gateway runs Sekisho's hooks, which don't show what they
//! were sent, so these tests use a gateway of their own (`agentgateway-spike`,
//! behind the compose profile `spike`) beside one mock that is the stand-in
//! hooks, a model, MCP servers, an A2A agent and the OTLP sink. Its config is
//! the production shapes of `render/{mod,mcp,a2a}.rs`, written by hand below.
//! Only the `spike-mock` and `agentgateway-spike` containers are used: the
//! rest of the stack may be down.
//!
//! ```text
//! cargo test -p sekisho-e2e --test spike_plan6 -- --ignored --test-threads=1
//! ```

use std::io::Write as _;
use std::process::{Command, Stdio};
use std::time::Duration;

use reqwest::StatusCode;
use sekisho_e2e::{compose, http, mcp_answer};
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

/// The mock (model, MCP servers, A2A agent, OTLP sink) and the stand-in hooks'
/// controls, as the test reaches them, and the spike gateway.
const MOCK: &str = "http://127.0.0.1:18100";
const HOOKS: &str = "http://127.0.0.1:18101";
const GATEWAY: &str = "http://127.0.0.1:3002";
/// The same, as the spike gateway reaches them.
const AUTHZ: &str = "spike-mock:9080";
const GRPC: &str = "spike-mock:9081";
const COMPOSE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../e2e/docker-compose.yml");
const OLD: &str = "2025-11-25";
/// A made-up key for the trace channel's `backendAuth`; test only.
const OTLP_KEY: &str = "spike-otlp-key-0123";

// ------------------------------------------------------------------ the stack

/// The spike's containers, up for the test and removed at its end.
struct Spike;

fn docker(args: &[&str]) -> bool {
    Command::new("docker")
        .args(["compose", "-f", COMPOSE, "--profile", "spike"])
        .args(args)
        .status()
        .is_ok_and(|s| s.success())
}

impl Spike {
    async fn start() -> Self {
        docker(&["rm", "-sf", "agentgateway-spike", "spike-mock"]);
        compose(&[
            "--profile",
            "spike",
            "up",
            "-d",
            "--no-build",
            "--force-recreate",
            "spike-mock",
        ]);
        let start = Instant::now();
        while http()
            .get(format!("{MOCK}/_otlp/received"))
            .send()
            .await
            .is_err()
        {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "the mock is down"
            );
            sleep(Duration::from_millis(200)).await;
        }
        Spike
    }

    /// Writes `config` where the gateway reads it, starts the gateway on it
    /// (again, if it ran) and waits until it answers. The config is also kept
    /// in the temp directory as `spike-plan6-<name>.json` for `validate.sh`.
    async fn apply(&self, name: &str, config: &Value) {
        // As Sekisho's renderer does: the gateway expands `$NAME`, so a
        // literal `$` is written `$$`.
        let text = serde_json::to_string_pretty(config)
            .unwrap()
            .replace('$', "$$");
        let kept = std::env::temp_dir().join(format!("spike-plan6-{name}.json"));
        std::fs::write(&kept, &text).unwrap();
        println!("config {name}: {}", kept.display());
        let mut child = Command::new("docker")
            .args(["compose", "-f", COMPOSE, "--profile", "spike", "exec", "-T"])
            .args(["spike-mock", "sh", "-c"])
            .arg("cat > /config/spike.yaml.tmp && mv /config/spike.yaml.tmp /config/spike.yaml")
            .stdin(Stdio::piped())
            .spawn()
            .expect("docker");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success(), "writing the config");
        compose(&[
            "--profile",
            "spike",
            "up",
            "-d",
            "--no-build",
            "--force-recreate",
            "agentgateway-spike",
        ]);
        let start = Instant::now();
        while http().get(format!("{GATEWAY}/")).send().await.is_err() {
            assert!(
                start.elapsed() < Duration::from_secs(40),
                "the gateway is down: {}",
                logs()
            );
            sleep(Duration::from_millis(300)).await;
        }
        sleep(Duration::from_millis(500)).await;
    }

    /// Forgets what the hooks and the sink have received.
    async fn forget(&self) {
        for url in [format!("{HOOKS}/_seen"), format!("{MOCK}/_otlp/received")] {
            http().delete(url).send().await.unwrap();
        }
    }
}

fn logs() -> String {
    let out = Command::new("docker")
        .args(["compose", "-f", COMPOSE, "--profile", "spike"])
        .args([
            "logs",
            "--no-log-prefix",
            "--tail",
            "40",
            "agentgateway-spike",
        ])
        .output();
    out.map(|o| {
        String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
    })
    .unwrap_or_default()
}

impl Drop for Spike {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("--- the spike gateway's log ---\n{}", logs());
        }
        // `SPIKE_KEEP=1` leaves the containers up, to look at them by hand.
        if std::env::var_os("SPIKE_KEEP").is_none() {
            docker(&["rm", "-sf", "agentgateway-spike", "spike-mock"]);
        }
    }
}

async fn script(which: &str, rules: Value) {
    let status = http()
        .post(format!("{HOOKS}/_script/{which}"))
        .json(&rules)
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, StatusCode::NO_CONTENT);
}

async fn seen(which: &str) -> Vec<Value> {
    let all: Value = http()
        .get(format!("{HOOKS}/_seen"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    all[which].as_array().cloned().unwrap_or_default()
}

/// The hooks' records of one kind once `enough` is true of them, or what they
/// hold after 15 s: a record can be written after the client has its answer
/// (the rate-limit call at the end of a request, for one).
async fn seen_when(which: &str, enough: impl Fn(&[Value]) -> bool) -> Vec<Value> {
    let start = Instant::now();
    loop {
        let found = seen(which).await;
        if enough(&found) || start.elapsed() > Duration::from_secs(15) {
            return found;
        }
        sleep(Duration::from_millis(200)).await;
    }
}

/// What the hooks answer: a person and key, the MCP servers and tools the
/// person may use, and the coding tool, as Sekisho's hooks would.
fn hook_answer() -> Value {
    json!([{ "headers": {
        "x-sekisho-key": "key-1",
        "x-sekisho-person": "person-1",
        "x-sekisho-caller": "caller-1",
        "x-sekisho-subject": "subject-1",
        "x-sekisho-mcp": ",open,locked,",
        "x-sekisho-mcp-tools": ",*,",
        "x-sekisho-tool": "claude-code",
    } }])
}

/// The stream guard gives each request an ID of its own.
fn guard_gives_ids() -> Value {
    json!([{ "phase": "requestHeaders", "metadata": { "sekisho_request": "req-{n}" } }])
}

// -------------------------------------------------------------- the OTLP sink

/// One span as the sink recorded it, with the transport and the headers of the
/// export that carried it.
#[derive(Clone, Debug)]
struct Span {
    transport: String,
    export_headers: Value,
    span: Value,
}

impl Span {
    fn attr(&self, name: &str) -> Option<&Value> {
        self.span["attributes"].get(name)
    }
}

async fn spans() -> Vec<Span> {
    let records: Vec<Value> = http()
        .get(format!("{MOCK}/_otlp/received"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut spans = Vec::new();
    for record in records {
        for batch in record["batches"].as_array().into_iter().flatten() {
            for span in batch["spans"].as_array().into_iter().flatten() {
                spans.push(Span {
                    transport: record["transport"].as_str().unwrap_or_default().into(),
                    export_headers: record["headers"].clone(),
                    span: span.clone(),
                });
            }
        }
    }
    spans
}

/// The spans the sink holds once `enough` is true of them, or what it holds
/// after 40 s (the exporter batches for about 5 s).
async fn spans_when(enough: impl Fn(&[Span]) -> bool) -> Vec<Span> {
    let start = Instant::now();
    loop {
        let found = spans().await;
        if enough(&found) || start.elapsed() > Duration::from_secs(40) {
            return found;
        }
        sleep(Duration::from_millis(500)).await;
    }
}

fn show(spans: &[Span]) {
    for s in spans {
        println!(
            "SPAN {} {} trace={} id={} parent={} attrs={}",
            s.transport,
            s.span["name"],
            s.span["trace_id"],
            s.span["span_id"],
            s.span["parent_span_id"],
            s.span["attributes"]
        );
    }
}

// ------------------------------------------------------------- the gateway config

/// What the model route's `extAuthz` is shown beyond `authorization` and
/// `origin`, for the spike (D227 tool, session IDs, address, trace).
const SHOWN: [&str; 6] = [
    "user-agent",
    "x-sekisho-tool",
    "x-claude-code-session-id",
    "session-id",
    "x-forwarded-for",
    "traceparent",
];

fn include(base: &[&str]) -> Vec<String> {
    base.iter()
        .chain(SHOWN.iter())
        .map(|name| (*name).to_owned())
        .collect()
}

const MODEL_ROUTE_RULE: &str = concat!(
    "request.method == 'POST'",
    " && request.path.matches('^/env/[a-z0-9-]{1,63}/(anthropic/v1/messages(/count_tokens)?",
    "|openai/v1/(chat/completions|responses)",
    "|gemini/v1(alpha|beta)?/models/[A-Za-z0-9._-]+:(generateContent|streamGenerateContent|countTokens))$')",
    " && request.pathAndQuery.matches('^[^?]*([?]beta=true|[?]alt=sse)?$')",
);

/// What `addRequestHeaders` adds on every route that asks `extAuthz`: the
/// address the connection came from, which no client can set (D229).
fn peer() -> Value {
    json!({ "x-sekisho-peer": "source.address" })
}

/// Probes of what a rate-limit descriptor entry can be built from: each is a
/// descriptor of its own, so that the ones that can't be evaluated are seen to
/// be left out.
const PROBES: [(&str, &str); 18] = [
    ("p_ua", "request.headers[\"user-agent\"]"),
    ("p_tool_header", "request.headers[\"x-sekisho-tool\"]"),
    ("p_session", "request.headers[\"x-claude-code-session-id\"]"),
    ("p_sid", "request.headers[\"session-id\"]"),
    ("p_xff", "request.headers[\"x-forwarded-for\"]"),
    ("p_traceparent", "request.headers[\"traceparent\"]"),
    ("p_absent", "request.headers[\"x-spike-absent\"]"),
    (
        "p_absent_default",
        "default(request.headers[\"x-spike-absent\"], \"\")",
    ),
    (
        "p_absent_unknown",
        "default(request.headers[\"x-spike-absent\"], \"unknown\")",
    ),
    (
        "p_absent_in",
        "\"x-spike-absent\" in request.headers ? request.headers[\"x-spike-absent\"] : \"\"",
    ),
    ("p_source", "source.address"),
    ("p_peer_header", "request.headers[\"x-sekisho-peer\"]"),
    ("p_authz_tool", "extauthz.tool"),
    (
        "p_authz_tool_default",
        "default(extauthz.tool, \"unknown\")",
    ),
    ("p_authz_absent", "extauthz.nothing"),
    ("p_authz_absent_default", "default(extauthz.nothing, \"\")"),
    (
        "p_xff_or_source",
        "default(request.headers[\"x-forwarded-for\"], source.address)",
    ),
    ("p_request_id", "extproc.sekisho_request"),
];

fn llm_policies(probes: bool) -> Value {
    let descriptor = |measure: &str, cost: Option<&str>| {
        let mut d = json!({
            "type": "tokens",
            "entries": [
                { "key": "env", "value": "metadata.sekisho_env" },
                { "key": "key", "value": "extauthz.key" },
                { "key": "person", "value": "extauthz.person" },
                { "key": "secret", "value": "\"spike-secret\"" },
                { "key": "model", "value": "llm.requestModel" },
                { "key": "request", "value": "default(extproc.sekisho_request, \"\")" },
                { "key": "measure", "value": format!("\"{measure}\"") },
            ],
        });
        if let Some(cost) = cost {
            d["cost"] = json!(cost);
        }
        d
    };
    let mut descriptors = vec![
        descriptor("input", Some("llm.inputTokens")),
        descriptor("cache_read", Some("llm.cachedInputTokens")),
        descriptor("cache_write", Some("llm.cacheCreationInputTokens")),
        descriptor("output", Some("llm.outputTokens")),
        descriptor("catalog", Some("int(llm.cost.total * 1000000.0 + 0.5)")),
        descriptor("prompt", None),
    ];
    if probes {
        for (key, expression) in PROBES {
            descriptors.push(json!({
                "type": "tokens",
                "entries": [{ "key": key, "value": expression }],
            }));
        }
    }
    let mut add = json!({
        "x-sekisho-env": "request.path.split(\"/\")[2]",
        "x-sekisho-model": "llm.requestModel",
    });
    add["x-sekisho-peer"] = peer()["x-sekisho-peer"].clone();
    json!({
        "extAuthz": {
            "host": AUTHZ,
            "protocol": { "http": {
                "addRequestHeaders": add,
                "metadata": {
                    "key": "response.headers[\"x-sekisho-key\"]",
                    "person": "response.headers[\"x-sekisho-person\"]",
                    "tool": "response.headers[\"x-sekisho-tool\"]",
                },
            } },
            "includeRequestHeaders": include(&["authorization", "origin"]),
            "failureMode": "deny",
        },
        "authorization": { "rules": [{ "require": MODEL_ROUTE_RULE }] },
        "remoteRateLimit": {
            "host": GRPC,
            "domain": "sekisho",
            "failureMode": "failClosed",
            "descriptors": descriptors,
        },
        "extProc": {
            "host": GRPC,
            "failureMode": "failClosed",
            "processingOptions": {
                "requestBodyMode": "none",
                "responseBodyMode": "fullDuplexStreamed",
            },
        },
        "transformations": { "request": {
            "set": {
                "x-sekisho-env": "request.path.split(\"/\")[2]",
                ":path": "request.pathAndQuery.regexReplace(\"^/env/[a-z0-9-]+/(anthropic|openai|gemini)/\", \"/env/\")",
            },
            "remove": ["authorization", "x-api-key", "api-key", "x-goog-api-key",
                       "x-sekisho-model", "x-sekisho-tool"],
            "metadata": { "sekisho_env": "request.path.split(\"/\")[2]" },
        } },
    })
}

fn llm_block(probes: bool) -> Value {
    json!({
        "gateways": "sekisho",
        "pathPrefix": "/env",
        "policies": llm_policies(probes),
        "providers": [{
            "name": "mock",
            "provider": { "custom": {
                "providerOverride": "mock",
                "formats": [{ "type": "completions" }],
            } },
            "params": { "baseUrl": "http://spike-mock:8000/v1", "tokenize": true },
            "defaults": { "auth": { "key": "mock-provider-key" } },
        }],
        "models": [{
            "id": "spike/mock-model",
            "name": "mock-model",
            "provider": { "reference": "mock" },
            "matches": [{ "headers": [{ "name": "x-sekisho-env", "value": { "exact": "spike" } }] }],
            "requestHeaders": { "remove": ["x-sekisho-env"] },
        }],
    })
}

fn mcp_routes() -> Vec<Value> {
    let removed = [
        "authorization",
        "x-api-key",
        "api-key",
        "x-goog-api-key",
        "cookie",
        "proxy-authorization",
        "x-sekisho-env",
        "x-sekisho-person",
        "x-sekisho-key",
        "x-sekisho-model",
        "x-sekisho-tool",
    ];
    let mut add = json!({ "x-sekisho-env": "\"spike\"" });
    add["x-sekisho-peer"] = peer()["x-sekisho-peer"].clone();
    let public = json!({
        "name": "mcp-spike",
        "gateways": "sekisho",
        "matches": [{ "path": { "exact": "/env/spike/mcp" } }],
        "policies": {
            "extAuthz": {
                "host": AUTHZ,
                "protocol": { "http": {
                    "addRequestHeaders": add,
                    "metadata": {
                        "subject": "response.headers[\"x-sekisho-subject\"]",
                        "mcp": "response.headers[\"x-sekisho-mcp\"]",
                        "tools": "default(response.headers[\"x-sekisho-mcp-tools\"], \"\")",
                        "instructions": "default(response.headers[\"x-sekisho-instructions\"], \"\")",
                    },
                } },
                "includeRequestHeaders": include(&[
                    "authorization", "mcp-session-id", "mcp-protocol-version", "origin",
                    "mcp-method", "mcp-name",
                ]),
                "includeRequestBody": { "maxRequestBytes": 32768, "allowPartialMessage": true },
                "failureMode": "deny",
            },
            "extProc": {
                "host": GRPC,
                "failureMode": "failClosed",
                "processingOptions": {
                    "requestBodyMode": "buffered",
                    "responseBodyMode": "fullDuplexStreamed",
                },
            },
            "transformations": { "request": {
                "remove": removed,
                "set": {
                    "x-sekisho-subject": "extauthz.subject",
                    "x-sekisho-mcp": "extauthz.mcp",
                    "x-sekisho-instructions": "extauthz.instructions",
                    "x-sekisho-mcp-tools": "extauthz.tools",
                },
            } },
        },
        "backends": [{
            "host": "127.0.0.1:3001",
            "policies": { "http": { "version": "HTTP/1.1" } },
        }],
    });
    let target = |name: &str, path: &str| {
        json!({
            "name": name,
            "mcp": { "host": format!("http://spike-mock:8000/mcp/{path}") },
            "condition": format!("(\",\" + request.headers[\"x-sekisho-mcp\"] + \",\").contains(\",{name},\")"),
            "policies": { "requestHeaderModifier": { "remove": [
                "x-sekisho-subject", "x-sekisho-mcp", "x-sekisho-instructions", "x-sekisho-mcp-tools",
            ] } },
        })
    };
    let inner = json!({
        "name": "mcp-spike-inner",
        "gateways": "inner",
        "matches": [{ "path": { "exact": "/env/spike/mcp" } }],
        "policies": {
            "timeout": { "backendRequestTimeout": "300s" },
            "mcpAuthorization": { "rules": ["true"] },
        },
        "backends": [{ "mcp": {
            "targets": [target("open", "open"), target("locked", "locked/auth-calls")],
            "prefixMode": "always",
            "failureMode": "failOpen",
            "sseKeepAlive": "1s",
            "statefulMode": "stateful",
        } }],
    });
    vec![public, inner]
}

fn a2a_routes() -> Vec<Value> {
    let metadata = json!({
        "key": "response.headers[\"x-sekisho-key\"]",
        "person": "response.headers[\"x-sekisho-person\"]",
        "caller": "response.headers[\"x-sekisho-caller\"]",
    });
    let authz = |body: bool| {
        let mut authz = json!({
            "host": AUTHZ,
            "protocol": { "http": { "addRequestHeaders": peer(), "metadata": metadata } },
            "includeRequestHeaders": include(&["authorization", "origin"]),
            "failureMode": "deny",
        });
        if body {
            authz["includeRequestBody"] = json!({ "maxRequestBytes": 262144 });
        }
        authz
    };
    let call = json!({
        "name": "a2a.spike.x",
        "gateways": "sekisho",
        "matches": [{ "path": { "exact": "/env/spike/a2a/x" }, "method": "POST" }],
        "policies": {
            "extAuthz": authz(true),
            "authorization": { "rules": [{
                "require": "request.method == 'POST' && has(extauthz.person)",
            }] },
            "extProc": {
                "host": GRPC,
                "failureMode": "failClosed",
                "processingOptions": {
                    "requestBodyMode": "none",
                    "responseBodyMode": "fullDuplexStreamed",
                },
            },
            "a2a": {},
            "transformations": { "request": {
                "remove": ["authorization", "x-api-key", "api-key", "x-goog-api-key", "cookie",
                           "proxy-authorization", "x-sekisho-env", "x-sekisho-person",
                           "x-sekisho-key", "x-sekisho-model", "x-sekisho-tool"],
                "set": { "accept-encoding": "'identity'", "x-sekisho-caller": "extauthz.caller" },
            } },
            "urlRewrite": {
                "authority": { "full": "spike-mock:8000" },
                "path": { "full": "/a2a/x" },
            },
        },
        "backends": [{ "host": "spike-mock:8000" }],
    });
    let card = json!({
        "name": "a2a.spike.x.card",
        "gateways": "sekisho",
        "matches": [{
            "path": { "exact": "/env/spike/a2a/x/.well-known/agent-card.json" },
            "method": "GET",
        }],
        "policies": {
            "extAuthz": authz(false),
            "authorization": { "rules": [{
                "require": "request.method == 'GET' && has(extauthz.person)",
            }] },
            "directResponse": { "status": 200, "body": "{\"name\":\"x\"}" },
            "responseHeaderModifier": { "set": { "content-type": "application/json" } },
        },
    });
    vec![call, card]
}

/// The spike's whole config: the model route, both MCP hops and the A2A
/// routes, with `tracing` (the `frontendPolicies.tracing` block) if any.
fn config(tracing: Option<Value>, probes: bool) -> Value {
    let mut routes = mcp_routes();
    routes.extend(a2a_routes());
    let mut config = json!({
        "config": { "dns": { "maxTtl": "5s" } },
        "gateways": {
            "sekisho": { "port": 3000 },
            "inner": { "port": 3001, "bindAddress": "127.0.0.1" },
        },
        "llm": llm_block(probes),
        "routes": routes,
    });
    if let Some(tracing) = tracing {
        config["frontendPolicies"] = json!({ "tracing": tracing });
    }
    config
}

/// The trace channel as plan 6 means to configure it: the sink over `protocol`,
/// with a key, every request traced (also one the client asked not to be) and
/// the hook's request ID on the span.
fn tracing(protocol: &str) -> Value {
    let host = match protocol {
        "grpc" => "spike-mock:4317",
        _ => "spike-mock:8000",
    };
    json!({
        "host": host,
        "protocol": protocol,
        "path": "/v1/traces",
        "policies": { "backendAuth": { "key": OTLP_KEY } },
        "randomSampling": true,
        "parentNotSampled": true,
        "attributes": {
            "sekisho.request_id": "extproc.sekisho_request",
            // What `extAuthz` answered, to see where that is readable too.
            "sekisho.authz_person": "extauthz.person",
            "sekisho.authz_subject": "extauthz.subject",
        },
    })
}

// ----------------------------------------------------------------- the calls

/// A model call through the spike gateway.
async fn model_call(extra: &[(&str, &str)]) -> StatusCode {
    let mut request = http()
        .post(format!("{GATEWAY}/env/spike/openai/v1/chat/completions"))
        .bearer_auth("sek_spike_secret")
        .json(&json!({ "model": "mock-model", "messages": [{ "role": "user", "content": "hi" }] }));
    for (name, value) in extra {
        request = request.header(*name, *value);
    }
    request.send().await.unwrap().status()
}

/// One MCP session on the spike gateway.
struct Mcp {
    session: Option<String>,
    extra: Vec<(String, String)>,
}

impl Mcp {
    fn new(extra: &[(&str, &str)]) -> Self {
        Self {
            session: None,
            extra: extra
                .iter()
                .map(|(a, b)| ((*a).into(), (*b).into()))
                .collect(),
        }
    }

    async fn post(&mut self, method: &str, params: Value, id: i64) -> (StatusCode, Value) {
        let mut message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        if id > 0 {
            message["id"] = id.into();
        }
        let mut request = http()
            .post(format!("{GATEWAY}/env/spike/mcp"))
            .bearer_auth("sek_spike_secret")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", OLD)
            .header("mcp-method", method)
            .json(&message);
        if let Some(session) = &self.session {
            request = request.header("mcp-session-id", session);
        }
        for (name, value) in &self.extra {
            request = request.header(name, value);
        }
        let response = request.send().await.expect("the gateway answers");
        let status = response.status();
        if let Some(session) = response.headers().get("mcp-session-id") {
            self.session = Some(session.to_str().unwrap().to_owned());
        }
        let body = if id > 0 {
            mcp_answer(response, id).await
        } else {
            Value::Null
        };
        (status, body)
    }

    async fn initialize(&mut self) -> (StatusCode, Value) {
        let params = json!({
            "protocolVersion": OLD, "capabilities": {},
            "clientInfo": { "name": "spike", "version": "1" }
        });
        let answer = self.post("initialize", params, 1).await;
        self.post("notifications/initialized", json!({}), 0).await;
        answer
    }

    async fn call(&mut self, tool: &str, text: &str) -> (StatusCode, Value) {
        let params = json!({ "name": tool, "arguments": { "text": text } });
        self.post("tools/call", params, 2).await
    }
}

async fn a2a_call(text: &str, extra: &[(&str, &str)]) -> (StatusCode, Value) {
    let mut request = http()
        .post(format!("{GATEWAY}/env/spike/a2a/x"))
        .bearer_auth("sek_spike_secret")
        .json(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "SendMessage",
            "params": { "message": { "role": "ROLE_USER", "messageId": "m1",
                "parts": [{ "text": text }] } }
        }));
    for (name, value) in extra {
        request = request.header(*name, *value);
    }
    let response = request.send().await.unwrap();
    let status = response.status();
    let text = response.text().await.unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

async fn a2a_card() -> StatusCode {
    http()
        .get(format!(
            "{GATEWAY}/env/spike/a2a/x/.well-known/agent-card.json"
        ))
        .bearer_auth("sek_spike_secret")
        .send()
        .await
        .unwrap()
        .status()
}

// ---------------------------------------------------------------- helpers

/// The request spans (the first span of a request in this gateway, with no
/// parent in it) of `route`, as the gateway names it: `<namespace>/<route>`.
fn on_route<'a>(spans: &'a [Span], route: &str) -> Vec<&'a Span> {
    spans
        .iter()
        .filter(|s| s.attr("route").and_then(Value::as_str) == Some(route))
        .collect()
}

/// Whether the sink holds a child of `parent`, in its trace, of this kind
/// (`ExtAuthz`, `Llm`, ...).
fn has_child(all: &[Span], parent: &Span, kind: &str) -> bool {
    all.iter().any(|c| {
        c.span["trace_id"] == parent.span["trace_id"]
            && c.span["span_id"] != parent.span["span_id"]
            && c.attr("agentgateway.outbound.subtype")
                .and_then(Value::as_str)
                == Some(kind)
    })
}

/// The request ID the span carries, if it does.
fn request_id(span: &Span) -> Option<&str> {
    span.attr("sekisho.request_id").and_then(Value::as_str)
}

fn status_of(span: &Span) -> Option<u64> {
    span.attr("http.response.status_code")
        .and_then(Value::as_u64)
}

fn trace_of(traceparent: &str) -> &str {
    traceparent.split('-').nth(1).unwrap_or_default()
}

const MODEL_ROUTE: &str = "internal/llm:request";
const MCP_PUBLIC: &str = "default/mcp-spike";
const MCP_INNER: &str = "default/mcp-spike-inner";
const A2A_CALL: &str = "default/a2a.spike.x";
const A2A_CARD: &str = "default/a2a.spike.x.card";

// -------------------------------------------------------------------- Q1

/// Question 1: is `extproc.sekisho_request` set on each route, readable in
/// span attributes and in rate-limit descriptors, and the same on both MCP
/// hops? The stand-in guard gives every request it sees an ID, as Sekisho's
/// stream hook does on the model route (and as tasks 7 and 16 make it do on
/// the others).
///
/// What differs from the plan: the ID exists only where `extProc` runs. The
/// inner MCP route has no `extProc` (D309), so its span has no ID, and nor has
/// the card route. The two MCP hops are one trace instead: the inner request's
/// span is a child of the public hop's backend span, so a join is by trace ID.
#[tokio::test]
#[ignore = "needs the e2e image and agentgateway; see the module docs"]
async fn spike_request_ids() {
    let spike = Spike::start().await;
    spike
        .apply("ids", &config(Some(tracing("grpc")), true))
        .await;
    script("ext-authz", hook_answer()).await;
    script("ext-proc", guard_gives_ids()).await;
    spike.forget().await;

    assert_eq!(model_call(&[]).await, StatusCode::OK);
    // The call at the request's end is made after the client has its answer.
    let rls = seen_when("rls", |r| r.len() >= 2).await;

    let mut mcp = Mcp::new(&[]);
    assert_eq!(mcp.initialize().await.0, StatusCode::OK);
    assert_eq!(mcp.post("tools/list", json!({}), 2).await.0, StatusCode::OK);
    assert_eq!(mcp.call("open_echo", "hello").await.0, StatusCode::OK);
    // The server refuses a `tools/call` (401, D262).
    assert_eq!(
        mcp.call("locked_echo", "hello").await.0,
        StatusCode::UNAUTHORIZED
    );

    assert_eq!(a2a_call("done:hi", &[]).await.0, StatusCode::OK);
    assert_eq!(a2a_card().await, StatusCode::OK);
    let guard = seen_when("extProc", |g| {
        g.iter().any(|r| {
            r["phase"] == "responseHeaders"
                && r["path"] == "/env/spike/mcp"
                && r["headers"][":status"] == "401"
        })
    })
    .await;

    // 1 model, 5 MCP (initialize, initialized, list, two calls), 1 A2A call,
    // 1 card.
    let found = spans_when(|s| {
        on_route(s, MODEL_ROUTE).len() == 1
            && on_route(s, MCP_PUBLIC).len() == 5
            && on_route(s, MCP_INNER).len() == 5
            && on_route(s, A2A_CALL).len() == 1
            && on_route(s, A2A_CARD).len() == 1
    })
    .await;
    show(&found);

    // The model route: in the span and in every charge descriptor (the ones
    // that name the environment) of both calls to the rate-limit service, the
    // one at the request's start and the one at its end. The probe
    // descriptors, of one entry each, don't carry it.
    let model = on_route(&found, MODEL_ROUTE);
    assert_eq!(model.len(), 1, "one request span per request");
    let id = request_id(model[0]).expect("the model route's span has the ID");
    assert!(id.starts_with("req-"), "{id}");
    assert_eq!(
        rls.len(),
        2,
        "the rate-limit service is called at the start and at the end"
    );
    for call in &rls {
        let mut charges = 0;
        for descriptor in call["descriptors"].as_array().unwrap() {
            let entries = descriptor["entries"].as_array().unwrap();
            if entries.iter().any(|e| e["key"] == "env") {
                charges += 1;
                let carried: Vec<&Value> = entries
                    .iter()
                    .filter(|e| e["key"] == "request")
                    .map(|e| &e["value"])
                    .collect();
                assert_eq!(carried, [&json!(id)], "{descriptor}");
            }
        }
        assert!(charges >= 1, "{call}");
    }

    // The public MCP hop: an ID on each of the five requests. The stand-in
    // guard numbers each guard stream, so five distinct IDs show that each
    // request had a stream of its own, not that the gateway makes IDs.
    let public = on_route(&found, MCP_PUBLIC);
    let mut ids: Vec<&str> = public
        .iter()
        .map(|s| request_id(s).expect("the public hop's span has the ID"))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 5, "{ids:?}");

    // The inner hop has no `extProc`, so no ID (this differs from a plan that
    // takes it from either hop), but it is in the public hop's trace, as a
    // child of the public hop's backend span.
    let inner = on_route(&found, MCP_INNER);
    for span in &inner {
        assert_eq!(request_id(span), None, "the inner route has no guard");
        let hop = public
            .iter()
            .find(|p| p.span["trace_id"] == span.span["trace_id"])
            .expect("the same trace ID on both hops");
        let backend = found
            .iter()
            .find(|c| c.span["span_id"] == span.span["parent_span_id"])
            .expect("the inner span's parent is in the sink");
        assert_eq!(backend.span["trace_id"], hop.span["trace_id"]);
        assert_eq!(backend.span["parent_span_id"], hop.span["span_id"]);
        assert_eq!(
            backend.attr("agentgateway.outbound.subtype"),
            Some(&json!("Http"))
        );
    }

    // Which hop sees the server's real status: the server's 401 is the inner
    // request's status, and the public hop (the only one with a guard) sees it
    // too, in the response headers its `ext_proc` is sent.
    let refused: Vec<&&Span> = public
        .iter()
        .filter(|s| status_of(s) == Some(401))
        .collect();
    assert_eq!(refused.len(), 1);
    assert_eq!(
        inner.iter().filter(|s| status_of(s) == Some(401)).count(),
        1
    );
    assert!(
        guard.iter().any(|r| r["phase"] == "responseHeaders"
            && r["path"] == "/env/spike/mcp"
            && r["headers"][":status"] == "401"),
        "the public hop's guard is sent the server's 401"
    );

    // The A2A call route has it, the card route (no `extProc`) has none.
    let call = on_route(&found, A2A_CALL);
    assert!(request_id(call[0]).is_some());
    assert_eq!(request_id(on_route(&found, A2A_CARD)[0]), None);

    // What `extAuthz` answered is a span attribute wherever `extAuthz` ran,
    // the card route and the public MCP hop included, and nowhere else: the
    // inner hop is a request of its own that `extAuthz` never saw. So an ID
    // that `extAuthz` made (as metadata) would reach the card route's span,
    // which the guard's can't.
    fn person(span: &Span) -> Option<&str> {
        span.attr("sekisho.authz_person").and_then(Value::as_str)
    }
    for route in [MODEL_ROUTE, A2A_CALL, A2A_CARD] {
        for span in on_route(&found, route) {
            assert_eq!(person(span), Some("person-1"), "{route}");
        }
    }
    // The MCP hop's hook answers a subject, not a person.
    for span in on_route(&found, MCP_PUBLIC) {
        assert_eq!(
            span.attr("sekisho.authz_subject").and_then(Value::as_str),
            Some("subject-1")
        );
    }
    for span in &inner {
        assert_eq!(person(span), None);
    }
}

// -------------------------------------------------------------------- Q2

/// What a coding tool sends, and a forged address.
const CLIENT: [(&str, &str); 7] = [
    ("user-agent", "spike-agent/1.0"),
    ("x-sekisho-tool", "claude-code"),
    ("x-claude-code-session-id", "sess-123"),
    ("session-id", "sid-9"),
    ("x-forwarded-for", "203.0.113.9"),
    (
        "traceparent",
        "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01",
    ),
    ("x-sekisho-peer", "forged"),
];

fn last_by_path(records: &[Value], path: &str) -> Value {
    records
        .iter()
        .rev()
        .find(|r| r["path"] == path)
        .cloned()
        .unwrap_or(Value::Null)
}

/// The one-entry probe descriptors of a call to the rate-limit service: key
/// to value, for the ones the gateway built.
fn probes_of(call: &Value) -> Vec<(String, String)> {
    call["descriptors"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["entries"].as_array().unwrap().len() == 1)
        .map(|d| {
            (
                d["entries"][0]["key"].as_str().unwrap().to_owned(),
                d["entries"][0]["value"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

async fn upstream_headers(url: String) -> Value {
    let all: Vec<Value> = http().get(url).send().await.unwrap().json().await.unwrap();
    all.last().map_or(Value::Null, |r| r["headers"].clone())
}

/// Question 2: which headers the hook is shown, and what a descriptor entry
/// can be built from.
///
/// What differs from the plan: `x-sekisho-peer` from `addRequestHeaders` is
/// sent to the hook only and replaces the client's copy there, but the
/// client's copy is still on the request that goes on (to `ext_proc`, to the
/// provider, MCP server or agent, and into descriptors), so the transformation
/// must remove it. A descriptor built from an absent header is left out
/// silently (D228); `default(<expression>, "")` and `"name" in
/// request.headers ? ... : ...` both give a value instead. `x-sekisho-tool`,
/// which the transformation removes, is absent in descriptors too, so a charge
/// reads the tool from the hook's answer (`extauthz.tool`).
#[tokio::test]
#[ignore = "needs the e2e image and agentgateway; see the module docs"]
async fn spike_hook_headers() {
    let spike = Spike::start().await;
    spike.apply("headers", &config(None, true)).await;
    script("ext-authz", hook_answer()).await;
    script("ext-proc", guard_gives_ids()).await;
    spike.forget().await;

    // Every header, on each kind of route.
    assert_eq!(model_call(&CLIENT).await, StatusCode::OK);
    let mut mcp = Mcp::new(&CLIENT);
    mcp.initialize().await;
    assert_eq!(mcp.call("open_echo", "hello").await.0, StatusCode::OK);
    assert_eq!(a2a_call("done:hi", &CLIENT).await.0, StatusCode::OK);

    let authz = seen("authz").await;
    for path in [
        "/env/spike/openai/v1/chat/completions",
        "/env/spike/mcp",
        "/env/spike/a2a/x",
    ] {
        let shown = &last_by_path(&authz, path)["headers"];
        for (name, sent) in CLIENT {
            match name {
                // Overwritten by the gateway's own, for the hook only.
                "x-sekisho-peer" => {
                    let peer = shown[name].as_str().expect("the hook is shown the peer");
                    assert!(peer.parse::<std::net::IpAddr>().is_ok(), "{path}: {peer}");
                }
                // The client's trace and a span of the gateway's.
                "traceparent" => assert_eq!(
                    trace_of(shown[name].as_str().unwrap()),
                    trace_of(sent),
                    "{path}"
                ),
                _ => assert_eq!(shown[name], sent, "{path}: {name}"),
            }
        }
        // The hook is shown no header it didn't ask for.
        assert!(shown.get("cookie").is_none());
    }

    // The client's copy of the peer header goes on to the upstream: the
    // transformation has to remove it (tasks 4 and 6).
    let model = upstream_headers(format!("{MOCK}/_requests")).await;
    let mcp_up = upstream_headers(format!("{MOCK}/mcp-requests/open")).await;
    let a2a_up = upstream_headers(format!("{MOCK}/a2a-requests/x")).await;
    for (what, headers) in [("model", &model), ("mcp", &mcp_up), ("a2a", &a2a_up)] {
        assert_eq!(headers["x-sekisho-peer"], "forged", "{what}");
        // The tool header is removed on every route, as it is today.
        assert!(headers.get("x-sekisho-tool").is_none(), "{what}");
    }

    // And to the stream guard, in the request-headers phase of each route.
    let guard = seen("extProc").await;
    for path in [
        "/env/spike/openai/v1/chat/completions",
        "/env/spike/mcp",
        "/env/spike/a2a/x",
    ] {
        let phase = guard
            .iter()
            .rev()
            .find(|r| r["phase"] == "requestHeaders" && r["path"] == path)
            .unwrap_or_else(|| panic!("the guard saw no request on {path}"));
        assert_eq!(phase["headers"]["x-sekisho-peer"], "forged", "{path}");
    }

    // Descriptors on the request's first call to the rate-limit service
    // (made at the request's start, before the client has any answer).
    let rls = seen("rls").await;
    let probes = probes_of(&rls[0]);
    let value = |key: &str| {
        probes
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(value("p_ua"), Some("spike-agent/1.0"));
    assert_eq!(value("p_session"), Some("sess-123"));
    assert_eq!(value("p_sid"), Some("sid-9"));
    assert_eq!(value("p_xff"), Some("203.0.113.9"));
    assert_eq!(
        trace_of(value("p_traceparent").unwrap()),
        trace_of(CLIENT[5].1)
    );
    assert_eq!(value("p_xff_or_source"), Some("203.0.113.9"));
    // The address of the connection, no port.
    assert!(
        value("p_source")
            .unwrap()
            .parse::<std::net::IpAddr>()
            .is_ok()
    );
    // From the hook's answer, not from the header the transformation removed.
    assert_eq!(value("p_authz_tool"), Some("claude-code"));
    assert_eq!(value("p_authz_tool_default"), Some("claude-code"));
    assert_eq!(
        value("p_tool_header"),
        None,
        "removed before descriptors are built"
    );
    // The client's forged copy is what a descriptor sees of the peer header.
    assert_eq!(value("p_peer_header"), Some("forged"));
    // An entry that can't be evaluated leaves its descriptor out (D228); a
    // default doesn't.
    assert_eq!(value("p_absent"), None);
    assert_eq!(value("p_authz_absent"), None);
    assert_eq!(value("p_absent_default"), Some(""));
    assert_eq!(value("p_absent_unknown"), Some("unknown"));
    assert_eq!(value("p_absent_in"), Some(""));
    assert_eq!(value("p_authz_absent_default"), Some(""));

    // A client that sends none of them: the hook is shown none, and the
    // defaults still give values.
    spike.forget().await;
    assert_eq!(model_call(&[]).await, StatusCode::OK);
    let authz = seen("authz").await;
    let shown = &last_by_path(&authz, "/env/spike/openai/v1/chat/completions")["headers"];
    for name in [
        "user-agent",
        "x-sekisho-tool",
        "x-claude-code-session-id",
        "session-id",
        "x-forwarded-for",
    ] {
        assert!(shown.get(name).is_none(), "{name}");
    }
    let probes = probes_of(&seen("rls").await[0]);
    let value = |key: &str| {
        probes
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(value("p_ua"), None);
    assert_eq!(value("p_session"), None);
    assert_eq!(value("p_xff"), None);
    assert_eq!(value("p_xff_or_source"), value("p_source"));
    assert_eq!(value("p_absent_default"), Some(""));
}

// -------------------------------------------------------------------- Q3

const SAMPLED: &str = "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01";
const UNSAMPLED: &str = "00-1bf7651916cd43dd8448eb211c80319d-c7ad6b7169203331-00";

/// Question 3: the trace channel, over gRPC and over HTTP, with the key set
/// in `policies.backendAuth`, every request sampled, also one the client
/// asked not to be traced, and the ID on the span.
///
/// What it shows: `backendAuth.key` reaches the channel as `authorization:
/// Bearer <key>` on both protocols. Each request has one request span (parent
/// the client's own span, when it sent a `traceparent`), carrying the ID, with
/// the child spans that end before it (`ExtAuthz`, the call out) flushed beside
/// it; the ones that end after it (`ExtProc`, the rate-limit call at the end)
/// are mostly missing. The hooks are sent the request's trace ID, with a
/// span ID of their own and the sampled flag set, whatever the client sent.
#[tokio::test]
#[ignore = "needs the e2e image and agentgateway; see the module docs"]
async fn spike_trace_channel() {
    let spike = Spike::start().await;
    script("ext-authz", hook_answer()).await;
    script("ext-proc", guard_gives_ids()).await;
    for protocol in ["grpc", "http"] {
        spike
            .apply(protocol, &config(Some(tracing(protocol)), false))
            .await;
        spike.forget().await;
        for extra in [
            vec![],
            vec![("traceparent", SAMPLED)],
            vec![("traceparent", UNSAMPLED)],
        ] {
            assert_eq!(model_call(&extra).await, StatusCode::OK);
        }
        let mut mcp = Mcp::new(&[]);
        mcp.initialize().await;
        assert_eq!(mcp.call("open_echo", "hello").await.0, StatusCode::OK);

        // Wait for the request spans and for the children that end before
        // them: they can go out in a later batch than their request's span.
        let found = spans_when(|s| {
            on_route(s, MODEL_ROUTE).len() == 3
                && on_route(s, MCP_PUBLIC).len() == 3
                && on_route(s, MCP_INNER).len() == 3
                && on_route(s, MODEL_ROUTE)
                    .iter()
                    .all(|r| ["ExtAuthz", "Llm"].iter().all(|k| has_child(s, r, k)))
        })
        .await;
        println!("== {protocol}");
        show(&found);

        // The key, on every export, over either protocol.
        assert!(!found.is_empty());
        let transports: Vec<&str> = found.iter().map(|s| s.transport.as_str()).collect();
        assert!(transports.iter().all(|t| *t == protocol), "{transports:?}");
        for span in &found {
            assert_eq!(
                span.export_headers["authorization"],
                format!("Bearer {OTLP_KEY}"),
                "{protocol}"
            );
            // Uncompressed: the exporter sets no encoding by default.
            for name in ["content-encoding", "grpc-encoding"] {
                assert!(
                    span.export_headers.get(name).is_none(),
                    "{protocol}: {name}"
                );
            }
        }

        // One request span for each request, with the ID, also when the
        // client asked for no tracing.
        let model = on_route(&found, MODEL_ROUTE);
        assert_eq!(model.len(), 3, "{protocol}");
        for span in &model {
            assert!(request_id(span).is_some(), "{protocol}");
        }
        // With no `traceparent` the gateway starts a trace of its own.
        let own: Vec<&&Span> = model
            .iter()
            .filter(|s| {
                s.span["trace_id"] != trace_of(SAMPLED) && s.span["trace_id"] != trace_of(UNSAMPLED)
            })
            .collect();
        assert_eq!(own.len(), 1, "{protocol}");
        assert_eq!(own[0].span["parent_span_id"], "");
        let by_trace = |traceparent: &str| {
            model
                .iter()
                .find(|s| s.span["trace_id"] == trace_of(traceparent))
                .unwrap_or_else(|| panic!("no span in the trace of {traceparent}"))
        };
        // The client's span is the parent.
        assert_eq!(by_trace(SAMPLED).span["parent_span_id"], "b7ad6b7169203331");
        assert_eq!(
            by_trace(UNSAMPLED).span["parent_span_id"],
            "c7ad6b7169203331"
        );

        // The hooks are sent the span's trace, as a sampled one.
        let authz = seen("authz").await;
        let models: Vec<&Value> = authz
            .iter()
            .filter(|r| r["path"] == "/env/spike/openai/v1/chat/completions")
            .collect();
        assert_eq!(models.len(), 3);
        // Matched to the spans by trace ID, not by position: the exporter
        // doesn't promise request order. The three requests have three
        // traces, so each span has exactly one record of each hook.
        let span_traces: Vec<&str> = model
            .iter()
            .map(|s| s.span["trace_id"].as_str().unwrap())
            .collect();
        let mut sent_traces: Vec<&str> = Vec::new();
        for record in &models {
            let sent = record["headers"]["traceparent"].as_str().unwrap();
            assert!(
                span_traces.contains(&trace_of(sent)),
                "{sent} is in none of the request spans' traces"
            );
            assert!(sent.ends_with("-01"), "{sent}");
            sent_traces.push(trace_of(sent));
        }
        sent_traces.sort_unstable();
        sent_traces.dedup();
        assert_eq!(sent_traces.len(), 3, "{protocol}: one trace per request");
        let guard = seen("extProc").await;
        let guard_requests: Vec<&Value> = guard
            .iter()
            .filter(|r| {
                r["phase"] == "requestHeaders"
                    && r["path"] == "/env/spike/openai/v1/chat/completions"
            })
            .collect();
        assert_eq!(guard_requests.len(), 3, "{protocol}");
        for record in guard_requests {
            let sent = record["headers"]["traceparent"].as_str().unwrap();
            assert!(
                sent_traces.contains(&trace_of(sent)),
                "{sent}: the guard is sent a trace the hook wasn't"
            );
        }

        // The children are flushed beside each request span.
        for span in &model {
            let children: Vec<&Span> = found
                .iter()
                .filter(|c| {
                    c.span["trace_id"] == span.span["trace_id"]
                        && c.span["span_id"] != span.span["span_id"]
                })
                .collect();
            let kinds: Vec<&str> = children
                .iter()
                .filter_map(|c| {
                    c.attr("agentgateway.outbound.subtype")
                        .and_then(Value::as_str)
                })
                .collect();
            // Only the children that end before the request's span does are
            // sure to be there (the hook's check, the call to the provider).
            // The stream guard's span and the rate-limit call at the end of
            // the request end after it and are exported only some of the
            // time: no task may count on them (one run exported the guard's
            // span for one request in six).
            for kind in ["ExtAuthz", "Llm"] {
                assert!(kinds.contains(&kind), "{protocol}: {kinds:?}");
            }
        }

        // MCP: the public hop's request span has the ID, and the inner hop is
        // in its trace.
        for span in on_route(&found, MCP_PUBLIC) {
            assert!(request_id(span).is_some());
            assert!(
                on_route(&found, MCP_INNER)
                    .iter()
                    .any(|i| i.span["trace_id"] == span.span["trace_id"])
            );
        }
    }
}
