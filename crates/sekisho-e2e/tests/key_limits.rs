//! A key narrower than its environment (D337, D338) through agentgateway:
//! the models, servers, agents and tools a key may reach, what the gateway
//! hides from it, and what never reaches a server.

use std::time::{Duration, Instant};

use reqwest::StatusCode;
use sekisho_e2e::*;
use serde_json::{Value, json};

const OLD: &str = "2025-11-25";
/// The mock servers as agentgateway and Sekisho reach them.
const UPSTREAM: &str = "mock-model:8000";
/// The most the gateway's `x-sekisho-mcp-tools` header may hold.
const CAP: usize = 64 * 1024;

// --- A minimal MCP client ---

struct Reply {
    status: StatusCode,
    body: Value,
}

impl Reply {
    fn code(&self) -> Option<i64> {
        self.body["error"]["code"].as_i64()
    }
}

/// One session on `env`'s endpoint.
struct Mcp {
    env: String,
    token: String,
    session: Option<String>,
    /// Sent with every request.
    extra: Vec<(&'static str, String)>,
}

impl Mcp {
    fn new(env: &str, token: &str) -> Self {
        Self {
            env: env.into(),
            token: token.into(),
            session: None,
            extra: Vec::new(),
        }
    }

    async fn post(&self, method: &str, params: Value, id: i64) -> Reply {
        let mut message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        if id > 0 {
            message["id"] = id.into();
        }
        let mut request = http()
            .post(format!("{GATEWAY}/env/{}/mcp", self.env))
            .bearer_auth(&self.token)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", OLD)
            .header("mcp-method", method)
            .json(&message);
        if let Some(session) = &self.session {
            request = request.header("mcp-session-id", session);
        }
        for (name, value) in &self.extra {
            request = request.header(*name, value);
        }
        let response = request.send().await.expect("the gateway answers");
        let status = response.status();
        let session = response
            .headers()
            .get("mcp-session-id")
            .map(|v| v.to_str().unwrap().to_owned());
        let body = if id > 0 {
            mcp_answer(response, id).await
        } else {
            Value::Null
        };
        if method == "initialize" {
            // Kept by the caller.
            return Reply {
                status,
                body: json!({ "session": session, "answer": body }),
            };
        }
        Reply { status, body }
    }

    async fn initialize(&mut self) -> Result<(), String> {
        self.session = None;
        let params = json!({
            "protocolVersion": OLD, "capabilities": {},
            "clientInfo": { "name": "e2e", "version": "1" }
        });
        let reply = self.post("initialize", params, 1).await;
        if reply.status != StatusCode::OK || reply.body["answer"]["result"].is_null() {
            return Err(format!("{} {}", reply.status, reply.body));
        }
        self.session = reply.body["session"].as_str().map(str::to_owned);
        self.post("notifications/initialized", json!({}), 0).await;
        Ok(())
    }

    async fn request(&self, method: &str, params: Value) -> Reply {
        self.post(method, params, 2).await
    }

    /// The names `tools/list` gives, sorted.
    async fn tools(&self) -> Vec<String> {
        let reply = self.request("tools/list", json!({})).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        names(&reply.body["result"]["tools"])
    }

    async fn call(&self, tool: &str) -> Reply {
        self.request("tools/call", json!({ "name": tool, "arguments": {} }))
            .await
    }
}

fn names(list: &Value) -> Vec<String> {
    let mut names: Vec<String> = list
        .as_array()
        .map(|l| {
            l.iter()
                .map(|t| t["name"].as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// A session once `tools/list` gives exactly `tools` (a change takes a
/// moment to reach the gateway).
async fn session_with(env: &str, token: &str, tools: &[&str]) -> Mcp {
    session_with_extra(env, token, tools, Vec::new()).await
}

async fn session_with_extra(
    env: &str,
    token: &str,
    tools: &[&str],
    extra: Vec<(&'static str, String)>,
) -> Mcp {
    let start = Instant::now();
    let mut mcp = Mcp::new(env, token);
    mcp.extra = extra;
    loop {
        let seen = match mcp.initialize().await {
            Ok(()) => {
                let reply = mcp.request("tools/list", json!({})).await;
                let seen = names(&reply.body["result"]["tools"]);
                if reply.status == StatusCode::OK && seen == tools {
                    return mcp;
                }
                format!("{} {seen:?}", reply.status)
            }
            Err(e) => e,
        };
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "{env} never had {tools:?}: {seen}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

// --- Servers, environments and keys ---

/// A server entry in Sekisho's format, at the mock's `path`.
fn item(name: &str, path: &str) -> String {
    format!(
        "- apiVersion: sekisho/v1alpha1\n  kind: MCPServer\n  name: {name}\n  \
         remote:\n    url: http://{UPSTREAM}/mcp/{path}\n  sign_in: none\n"
    )
}

/// A catalog source holding `items`: its name.
async fn source(items: &[String]) -> String {
    seed().await;
    let name = unique("kl");
    git_commit(&name, &[("servers.yaml", &items.concat())]).await;
    let report = add_source(&name, "catalog", &name).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    name
}

async fn environment(servers: Value) -> String {
    let env = unique("kl");
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/environments/{env}"),
        Some(json!({ "access_groups": [GROUP], "mcp_servers": servers })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    env
}

/// A key of the admin's for `env` with `limits`: the answer.
async fn limited_key(env: &str, limits: Value) -> (StatusCode, Value) {
    let mut body = json!({ "environment": env, "name": unique("key"), "expires_at": in_a_month() });
    // `Null` is a key with no limits at all.
    if !limits.is_null() {
        body["limits"] = limits;
    }
    admin("POST", "/api/v1/me/keys", Some(body)).await
}

async fn token_of(env: &str, limits: Value) -> String {
    let (s, body) = limited_key(env, limits).await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    body["token"].as_str().unwrap().to_owned()
}

/// Every request that reached the mock server at `path`, as text.
async fn upstream(path: &str) -> (Vec<Value>, String) {
    let log: Vec<Value> = http()
        .get(format!("{MOCK}/mcp-requests/{path}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let text = Value::Array(log.clone()).to_string();
    (log, text)
}

// --- Tests ---

#[tokio::test]
#[ignore]
async fn a_limited_key_sees_only_its_tools_and_a_hidden_one_never_reaches_the_server() {
    let (a, b) = (unique("alpha"), unique("beta"));
    let source = source(&[item("alpha", &a), item("beta", &b)]).await;
    let env = environment(json!([format!("alpha@{source}"), format!("beta@{source}")])).await;
    let everyone = token_of(&env, Value::Null).await;
    let narrow = token_of(
        &env,
        json!({ "tools": { format!("mcp-servers/{source}/alpha"): ["echo"] } }),
    )
    .await;

    // The control: a key with no limits has every tool of both servers.
    let all = session_with_ready(&env, &everyone).await;
    assert_eq!(all.tools().await.len(), 12);

    let mcp = session_with(
        &env,
        &narrow,
        &[
            "alpha_echo",
            "beta_ask",
            "beta_count",
            "beta_echo",
            "beta_slow",
            "beta_task",
            "beta_whoami",
        ],
    )
    .await;
    // A hidden tool, named directly, is refused as an unknown tool (-32602)
    // and never asked of the server.
    for tool in ["alpha_whoami", "alpha_count", "alpha_slow", "alpha_ask"] {
        let reply = mcp.call(tool).await;
        assert_eq!(
            reply.code(),
            Some(-32602),
            "{tool}: {} {}",
            reply.status,
            reply.body
        );
    }
    let allowed = mcp.call("alpha_echo").await;
    assert!(allowed.body["result"].is_object(), "{}", allowed.body);
    let (_, text) = upstream(&a).await;
    for hidden in ["whoami", "count", "slow", "ask"] {
        assert!(
            !text.contains(&format!("\\\"name\\\":\\\"{hidden}\\\"")),
            "a refused call to {hidden} reached the server: {text}"
        );
    }
    assert!(text.contains("\\\"name\\\":\\\"echo\\\""), "{text}");
}

/// A session of a key with no limits, once both servers are served.
async fn session_with_ready(env: &str, token: &str) -> Mcp {
    let start = Instant::now();
    let mut mcp = Mcp::new(env, token);
    loop {
        if mcp.initialize().await.is_ok() && mcp.tools().await.len() == 12 {
            return mcp;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "{env}: not ready"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test]
#[ignore]
async fn a_key_limited_to_some_servers_reaches_only_those() {
    let (a, b) = (unique("alpha"), unique("beta"));
    let source = source(&[item("alpha", &a), item("beta", &b)]).await;
    let env = environment(json!([format!("alpha@{source}"), format!("beta@{source}")])).await;
    let only_beta = token_of(
        &env,
        json!({ "entries": [format!("mcp-servers/{source}/beta")] }),
    )
    .await;
    let mcp = session_with(
        &env,
        &only_beta,
        &[
            "beta_ask",
            "beta_count",
            "beta_echo",
            "beta_slow",
            "beta_task",
            "beta_whoami",
        ],
    )
    .await;
    let reply = mcp.call("alpha_echo").await;
    // Another server's tool is not routed at all (-32603), where a tool of a
    // listed server that the key left out is an unknown tool (-32602).
    assert!(
        matches!(reply.code(), Some(-32602 | -32603)),
        "{}",
        reply.body
    );
    assert!(
        upstream(&a)
            .await
            .0
            .iter()
            .all(|r| !r.to_string().contains("tools/call"))
    );

    // An empty list reaches nothing: never "all".
    let nothing = token_of(&env, json!({ "entries": [] })).await;
    session_with(&env, &nothing, &[]).await;
}

#[tokio::test]
#[ignore]
async fn a_header_the_client_sends_is_stripped_and_never_reaches_a_server() {
    let (a, b) = (unique("alpha"), unique("beta"));
    let source = source(&[item("alpha", &a), item("beta", &b)]).await;
    let env = environment(json!([format!("alpha@{source}"), format!("beta@{source}")])).await;
    let narrow = token_of(
        &env,
        json!({ "tools": { format!("mcp-servers/{source}/alpha"): ["echo"] } }),
    )
    .await;
    // Claiming every tool, or naming one, widens nothing.
    for claim in [",*,", ",alpha/*,beta/*,", ",alpha/whoami,", ""] {
        let mcp = session_with_extra(
            &env,
            &narrow,
            &[
                "alpha_echo",
                "beta_ask",
                "beta_count",
                "beta_echo",
                "beta_slow",
                "beta_task",
                "beta_whoami",
            ],
            vec![("x-sekisho-mcp-tools", claim.to_owned())],
        )
        .await;
        assert_eq!(
            mcp.call("alpha_whoami").await.code(),
            Some(-32602),
            "claimed {claim:?}"
        );
        // The server's own whoami shows every header it was sent.
        let seen = mcp.call("beta_whoami").await;
        let headers = seen.body["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            !headers.contains("x-sekisho"),
            "a header of Sekisho's reached a server: {headers}"
        );
    }
    for path in [&a, &b] {
        let (log, _) = upstream(path).await;
        for request in log {
            let headers = request["headers"].as_object().cloned().unwrap_or_default();
            assert!(
                headers.keys().all(|k| !k.starts_with("x-sekisho")),
                "{request}"
            );
        }
    }
}

#[tokio::test]
#[ignore]
async fn prompts_resources_and_tasks_of_a_tool_limited_server_are_refused() {
    let (a, b) = (unique("alpha"), unique("beta"));
    let source = source(&[item("alpha", &a), item("beta", &b)]).await;
    let env = environment(json!([format!("alpha@{source}"), format!("beta@{source}")])).await;
    let narrow = token_of(
        &env,
        json!({ "tools": { format!("mcp-servers/{source}/alpha"): ["echo"] } }),
    )
    .await;
    // The same person's key with no limits: what the server really serves.
    let open = token_of(&env, Value::Null).await;
    let everything = [
        "alpha_ask",
        "alpha_count",
        "alpha_echo",
        "alpha_slow",
        "alpha_task",
        "alpha_whoami",
        "beta_ask",
        "beta_count",
        "beta_echo",
        "beta_slow",
        "beta_task",
        "beta_whoami",
    ];
    let all = session_with(&env, &open, &everything).await;
    let mcp = session_with(
        &env,
        &narrow,
        &[
            "alpha_echo",
            "beta_ask",
            "beta_count",
            "beta_echo",
            "beta_slow",
            "beta_task",
            "beta_whoami",
        ],
    )
    .await;

    // The unlimited key sees both servers' prompts and resources.
    let prompts = all.request("prompts/list", json!({})).await;
    assert_eq!(
        names(&prompts.body["result"]["prompts"]),
        ["alpha_greet", "beta_greet"],
        "{}",
        prompts.body
    );
    let resources = all.request("resources/list", json!({})).await;
    let uris: Vec<String> = resources.body["result"]["resources"]
        .as_array()
        .unwrap_or_else(|| panic!("{}", resources.body))
        .iter()
        .map(|r| r["uri"].as_str().unwrap().to_owned())
        .collect();
    let of = |server: &str| {
        uris.iter()
            .find(|u| u.starts_with(&format!("{server}+")))
            .unwrap_or_else(|| panic!("no {server} resource in {uris:?}"))
            .clone()
    };
    let (alpha_uri, beta_uri) = (of("alpha"), of("beta"));

    // The control: beta has no tool list, so its prompts and resources show
    // to the limited key, and it can read them.
    let listed = mcp.request("prompts/list", json!({})).await;
    assert_eq!(
        names(&listed.body["result"]["prompts"]),
        ["beta_greet"],
        "{}",
        listed.body
    );
    let listed = mcp.request("resources/list", json!({})).await;
    let kept: Vec<&str> = listed.body["result"]["resources"]
        .as_array()
        .unwrap_or_else(|| panic!("{}", listed.body))
        .iter()
        .map(|r| r["uri"].as_str().unwrap())
        .collect();
    assert_eq!(kept, [beta_uri.as_str()], "{}", listed.body);
    let read = mcp
        .request("resources/read", json!({ "uri": beta_uri }))
        .await;
    assert!(read.body["result"]["contents"].is_array(), "{}", read.body);

    // What alpha serves the unlimited key: a prompt and a resource.
    let greeting = all
        .request("prompts/get", json!({ "name": "alpha_greet" }))
        .await;
    assert!(greeting.body["result"].is_object(), "{}", greeting.body);
    let read = all
        .request("resources/read", json!({ "uri": alpha_uri }))
        .await;
    assert!(
        read.body["result"]["contents"].is_array(),
        "the unlimited key reads alpha's resource: {}",
        read.body
    );
    // A subscription, whatever the server makes of it: the unlimited key's
    // reaches alpha, which the count below sets apart from the limited
    // key's.
    all.request("resources/subscribe", json!({ "uri": alpha_uri }))
        .await;
    let subscribed = count(&upstream(&a).await.0, "resources/subscribe");

    // Alpha's tools are listed for the limited key, so only its tools are
    // served: its prompt, its resource and a subscription are refused.
    let hidden = mcp
        .request("prompts/get", json!({ "name": "alpha_greet" }))
        .await;
    assert!(hidden.body["error"].is_object(), "{}", hidden.body);
    assert!(hidden.body["result"].is_null(), "{}", hidden.body);
    let read = mcp
        .request("resources/read", json!({ "uri": alpha_uri }))
        .await;
    assert!(read.body["error"].is_object(), "{}", read.body);
    assert!(read.body["result"].is_null(), "{}", read.body);
    let subscribe = mcp
        .request("resources/subscribe", json!({ "uri": alpha_uri }))
        .await;
    assert!(subscribe.body["error"].is_object(), "{}", subscribe.body);
    // A task of alpha's. The mock makes a task only for a client of the
    // 2026-07-28 protocol, which the gateway doesn't pass on to a server in
    // a session, so no task id of alpha's exists to try here: this is a
    // made-up id, refused before the gateway looks for a server, and that
    // a task of a tool-limited server needs the server's `<target>/*,` is
    // held by the render test of the rule (`render_mcp`), not by this one.
    let task = mcp.request("tasks/get", json!({ "taskId": "t-1" })).await;
    assert!(task.body["error"].is_object(), "{}", task.body);

    // Exactly the unlimited key's requests reached alpha: one of each.
    // (A list call fans out to every server and the answer is cut down to
    // what the key may see, so a list reaches alpha; what asks for one
    // prompt, resource or task of it never does for the limited key.)
    let (log, text) = upstream(&a).await;
    assert_eq!(count(&log, "prompts/get"), 1, "{text}");
    assert_eq!(count(&log, "resources/read"), 1, "{text}");
    assert_eq!(count(&log, "resources/subscribe"), subscribed, "{text}");
    assert_eq!(count(&log, "tasks/"), 0, "{text}");
}

/// How many requests in a mock server's `log` have a method that starts with
/// `method`.
fn count(log: &[Value], method: &str) -> usize {
    log.iter()
        .filter(|entry| {
            entry["body"]
                .as_str()
                .and_then(|body| serde_json::from_str::<Value>(body).ok())
                .is_some_and(|body| {
                    body["method"]
                        .as_str()
                        .is_some_and(|m| m.starts_with(method))
                })
        })
        .count()
}

#[tokio::test]
#[ignore]
async fn a_key_limited_to_one_model_is_refused_another_in_its_environment() {
    seed().await;
    ensure(
        "/api/v1/models",
        json!({ "name": MODEL_B, "provider": "mock", "input_price": "3", "output_price": "15" }),
    )
    .await;
    let env = unique("kl");
    put_env_models(&env, &[MODEL, MODEL_B]).await;
    let narrow = token_of(&env, json!({ "models": [MODEL] })).await;
    let free = token_of(&env, Value::Null).await;
    wait_route(&env, &narrow).await;
    wait_route(&env, &free).await;
    let ask = |token: String, model: &'static str| {
        let env = env.clone();
        async move {
            let r = chat_request(
                &http(),
                &format!("/env/{env}/openai"),
                Some(&token),
                model,
                1,
                0,
                false,
            )
            .send()
            .await
            .unwrap();
            let status = r.status();
            (status, r.text().await.unwrap())
        }
    };
    assert_eq!(ask(narrow.clone(), MODEL).await.0, StatusCode::OK);
    let (status, body) = ask(narrow.clone(), MODEL_B).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body.contains("model_not_found"), "{body}");
    // A key with no limit still reaches both.
    assert_eq!(ask(free, MODEL_B).await.0, StatusCode::OK);
}

// --- A2A agents ---

async fn agent_world(names: &[&str]) -> (String, String) {
    seed().await;
    let source = unique("kl-a2a");
    let mut files: Vec<(String, String)> = Vec::new();
    for name in names {
        let url = format!("{MOCK_INTERNAL}/a2a/{source}-{name}");
        set_card(&format!("{source}-{name}"), agent_card(&url)).await;
        files.push((
            format!("{name}.yaml"),
            format!(
                "apiVersion: sekisho/v1alpha1\nkind: A2AAgent\nname: {name}\n\
                 description: The {name} agent.\nurl: {url}\n"
            ),
        ));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    git_commit(&source, &files).await;
    let report = add_source(&source, "catalog", &source).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    let env = unique("kl-a2a");
    let listed: Vec<String> = names.iter().map(|n| format!("{n}@{source}")).collect();
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/environments/{env}"),
        Some(json!({ "access_groups": [GROUP], "a2a_agents": listed })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    (source, env)
}

#[tokio::test]
#[ignore]
async fn a_key_limited_to_one_agent_cannot_reach_another_on_the_route_or_the_card() {
    let (source, env) = agent_world(&["weather", "stray"]).await;
    let narrow = token_of(
        &env,
        json!({ "entries": [format!("a2a-agents/{source}/weather")] }),
    )
    .await;
    let free = token_of(&env, Value::Null).await;
    let route = |agent: &str| format!("{GATEWAY}/env/{env}/a2a/{agent}");
    let card = |agent: &str, token: &str| {
        let url = format!("{}/.well-known/agent-card.json", route(agent));
        let token = token.to_owned();
        async move {
            http()
                .get(url)
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .status()
        }
    };
    // Both agents are served to a key with no limit, once the gateway has
    // them.
    let start = Instant::now();
    loop {
        if card("weather", &free).await == StatusCode::OK
            && card("stray", &free).await == StatusCode::OK
        {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "no cards");
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    assert_eq!(card("weather", &narrow).await, StatusCode::OK);
    assert_eq!(card("stray", &narrow).await, StatusCode::NOT_FOUND);
    let send = |agent: &str, token: &str| {
        let url = route(agent);
        let token = token.to_owned();
        async move {
            http()
                .post(url)
                .bearer_auth(token)
                .json(&json!({
                    "jsonrpc": "2.0", "id": 1, "method": "SendMessage",
                    "params": { "message": {
                        "messageId": "m1", "role": "ROLE_USER", "parts": [{ "text": "hi" }]
                    } }
                }))
                .send()
                .await
                .unwrap()
                .status()
        }
    };
    assert_eq!(send("weather", &narrow).await, StatusCode::OK);
    assert_eq!(send("stray", &narrow).await, StatusCode::NOT_FOUND);
    let received: Vec<Value> = http()
        .get(format!("{MOCK}/a2a-requests/{source}-stray"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        received.iter().all(|r| !r["method"].is_string()),
        "a call reached the agent: {received:?}"
    );
}

// --- The header's size ---

/// `count` tool names of 100 characters each, safe in a header.
fn long_names(count: usize) -> Vec<String> {
    (0..count)
        .map(|i| format!("{i:05}{}", "x".repeat(95)))
        .collect()
}

#[tokio::test]
#[ignore]
async fn a_60_kib_header_works_and_one_past_64_kib_is_refused() {
    let (a, b, g) = (unique("alpha"), unique("beta"), unique("gamma"));
    let source = source(&[item("alpha", &a), item("beta", &b), item("gamma", &g)]).await;
    let env = environment(json!([format!("alpha@{source}"), format!("beta@{source}")])).await;
    let entry = format!("mcp-servers/{source}/alpha");

    // The header is `,alpha/<name>,` per tool: `alpha/` and a comma add 7.
    let per = "alpha/".len() + 100 + 1;
    let fits = 60 * 1024 / per;
    let mut tools = long_names(fits);
    tools.push("echo".to_owned());
    let size: usize = tools
        .iter()
        .map(|n| "alpha/".len() + n.len() + 1)
        .sum::<usize>()
        + 1;
    // The beta server adds `beta/*,`.
    let size = size + "beta/*,".len();
    assert!(size > 59 * 1024 && size < CAP, "{size}");
    let big = token_of(&env, json!({ "tools": { entry.clone(): tools } })).await;
    // The gateway carries the whole header to the inner route: the one tool
    // the key may call is served, so nothing was cut or refused.
    let mcp = session_with_extra(
        &env,
        &big,
        &[
            "alpha_echo",
            "beta_ask",
            "beta_count",
            "beta_echo",
            "beta_slow",
            "beta_task",
            "beta_whoami",
        ],
        Vec::new(),
    )
    .await;
    let called = mcp.call("alpha_echo").await;
    assert!(called.body["result"].is_object(), "{}", called.body);
    assert_eq!(
        mcp.call("alpha_whoami").await.code(),
        Some(-32602),
        "a tool the key did not list"
    );

    // The same list from a client that speaks HTTP/2 to the gateway (prior
    // knowledge, no TLS), with curl: the inner hop doesn't cap it at the
    // 16 KiB an HTTP/2 header list would allow. Skipped, with a note, where
    // curl has no HTTP/2.
    match curl_h2_tools_list(&env, &big, mcp.session.as_deref().unwrap()) {
        Some((version, listed)) => {
            println!("the client's request went over HTTP/{version}; tools: {listed:?}");
            assert_eq!(version, "2");
            assert!(listed.contains(&"alpha_echo".to_owned()), "{listed:?}");
            assert!(!listed.contains(&"alpha_whoami".to_owned()), "{listed:?}");
        }
        None => println!("curl has no HTTP/2 here: the HTTP/2 client was not tried"),
    }

    // Past the cap a key is refused at creation, naming `limits.tools`.
    let too_many = CAP / per + 2;
    let (status, body) = limited_key(
        &env,
        json!({ "tools": { entry.clone(): long_names(too_many) } }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("limits.tools"), "{body}");

    // An edit of the environment that would take a key past the cap is
    // refused too, never cut: this key's header is 4 bytes under the cap
    // with `alpha` and `beta`, and `gamma` would add `gamma/*,`.
    let mut near = long_names((CAP - 12) / per);
    let used: usize = near
        .iter()
        .map(|n| "alpha/".len() + n.len() + 1)
        .sum::<usize>()
        + 1
        + "beta/*,".len();
    let room = CAP - 4 - used;
    assert!(
        room > "alpha/".len() + 1 && room - "alpha/".len() - 1 <= 128,
        "{room}"
    );
    near.push("f".repeat(room - "alpha/".len() - 1));
    token_of(&env, json!({ "tools": { entry.clone(): near } })).await;
    let (s, edit) = admin(
        "PUT",
        &format!("/api/v1/environments/{env}"),
        Some(json!({
            "access_groups": [GROUP],
            "mcp_servers": [
                format!("alpha@{source}"), format!("beta@{source}"), format!("gamma@{source}")
            ]
        })),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{edit}");
    let text = edit.to_string();
    assert!(
        text.contains("mcp_servers")
            && text.contains("64 KiB")
            && text.contains(&format!("1 key of {env}")),
        "{edit}"
    );
    // The environment still lists two servers.
    let (s, now) = admin("GET", &format!("/api/v1/environments/{env}"), None).await;
    assert_eq!(s, StatusCode::OK, "{now}");
    assert!(!now.to_string().contains("gamma"), "{now}");
}

/// `tools/list` sent with curl over HTTP/2 without TLS: the HTTP version
/// curl reports and the tool names answered; `None` when this curl has no
/// HTTP/2.
fn curl_h2_tools_list(env: &str, token: &str, session: &str) -> Option<(String, Vec<String>)> {
    use std::process::Command;
    let version = Command::new("curl").arg("--version").output().ok()?;
    if !String::from_utf8_lossy(&version.stdout).contains("HTTP2") {
        return None;
    }
    let out = Command::new("curl")
        .args([
            "-sS",
            "--http2-prior-knowledge",
            "-w",
            "\nHTTPVERSION:%{http_version}\nHTTPCODE:%{http_code}\n",
            "-H",
            &format!("authorization: Bearer {token}"),
            "-H",
            "accept: application/json, text/event-stream",
            "-H",
            &format!("mcp-protocol-version: {OLD}"),
            "-H",
            "mcp-method: tools/list",
            "-H",
            &format!("mcp-session-id: {session}"),
            "-H",
            "content-type: application/json",
            "-d",
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/list","params":{}}"#,
            &format!("{GATEWAY}/env/{env}/mcp"),
        ])
        .output()
        .expect("curl runs");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let version = text
        .lines()
        .find_map(|l| l.strip_prefix("HTTPVERSION:"))
        .unwrap_or_default()
        .to_owned();
    let body = text
        .lines()
        .find_map(|l| l.strip_prefix("data:"))
        .unwrap_or_else(|| text.lines().next().unwrap_or_default());
    let answer: Value = serde_json::from_str(body.trim()).unwrap_or(Value::Null);
    assert!(
        answer["result"].is_object(),
        "curl over HTTP/{version} got {text} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some((version, names(&answer["result"]["tools"])))
}
