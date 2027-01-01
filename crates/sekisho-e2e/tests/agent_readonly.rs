//! Agents start read-only (D339, D340, D346) through agentgateway: an agent's
//! key lists only the tools a server says are read-only, a destructive call
//! never reaches the server, an approved tool works for the definition the
//! owner saw, and a person's key in the same environment sees every tool.
//!
//! The server is the mock's `annotated` mode (`echo` and `whoami` read-only;
//! `count` unannotated; `wipe` read-only and destructive; `save` not
//! read-only). The server is probed every 5 s here (`e2e/docker-compose.yml`).

use std::time::{Duration, Instant};

use reqwest::StatusCode;
use sekisho_e2e::*;
use serde_json::{Value, json};
use uuid::Uuid;

const OLD: &str = "2025-11-25";
/// The mock servers as agentgateway and Sekisho reach them.
const UPSTREAM: &str = "mock-model:8000";
/// A probe, the change reaching the hooks, and a session: well within this.
const WAIT: Duration = Duration::from_secs(75);

// --- A minimal MCP client ---

struct Mcp {
    env: String,
    token: String,
    session: Option<String>,
}

impl Mcp {
    fn new(env: &str, token: &str) -> Self {
        Self {
            env: env.into(),
            token: token.into(),
            session: None,
        }
    }

    async fn post(
        &self,
        method: &str,
        params: Value,
        id: i64,
    ) -> (StatusCode, Value, Option<String>) {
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
        (status, body, session)
    }

    async fn initialize(&mut self) -> Result<(), String> {
        self.session = None;
        let params = json!({
            "protocolVersion": OLD, "capabilities": {},
            "clientInfo": { "name": "e2e", "version": "1" }
        });
        let (status, body, session) = self.post("initialize", params, 1).await;
        if status != StatusCode::OK || body["result"].is_null() {
            return Err(format!("{status} {body}"));
        }
        self.session = session;
        self.post("notifications/initialized", json!({}), 0).await;
        Ok(())
    }

    /// The names `tools/list` gives, sorted.
    async fn tools(&self) -> Result<Vec<String>, String> {
        let (status, body, _) = self.post("tools/list", json!({}), 2).await;
        if status != StatusCode::OK {
            return Err(format!("{status} {body}"));
        }
        let mut names: Vec<String> = body["result"]["tools"]
            .as_array()
            .map(|l| {
                l.iter()
                    .map(|t| t["name"].as_str().unwrap().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        Ok(names)
    }

    async fn call(&self, tool: &str) -> (StatusCode, Value) {
        let (status, body, _) = self
            .post("tools/call", json!({ "name": tool, "arguments": {} }), 2)
            .await;
        (status, body)
    }
}

/// A session once `tools/list` gives exactly `tools` (probes and grants
/// reach the gateway after a moment).
async fn session_with(env: &str, token: &str, tools: &[&str]) -> Mcp {
    let start = Instant::now();
    loop {
        let mut mcp = Mcp::new(env, token);
        let seen = match mcp.initialize().await {
            Ok(()) => match mcp.tools().await {
                Ok(seen) if seen == tools => return mcp,
                Ok(seen) => format!("{seen:?}"),
                Err(e) => e,
            },
            Err(e) => e,
        };
        assert!(start.elapsed() < WAIT, "{env} never had {tools:?}: {seen}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Refused as a tool that isn't listed (-32602), as the gateway answers a
/// tool the key may not reach.
fn refused(reply: &(StatusCode, Value)) -> bool {
    reply.1["error"]["code"].as_i64() == Some(-32602)
}

// --- The world ---

struct World {
    source: String,
    /// The mock's name for the server, and so the log's.
    mock: String,
    env: String,
    agent: String,
    /// The agent's key, and the admin's own (a person's) in the same
    /// environment.
    agent_key: String,
    person_key: String,
}

async fn world() -> World {
    seed().await;
    let source = unique("ro");
    let mock = unique("srv");
    git_commit(
        &source,
        &[(
            "servers.yaml",
            &format!(
                "- apiVersion: sekisho/v1alpha1\n  kind: MCPServer\n  name: alpha\n  \
                 remote:\n    url: http://{UPSTREAM}/mcp/{mock}/annotated\n  sign_in: none\n"
            ),
        )],
    )
    .await;
    let report = add_source(&source, "catalog", &source).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    let env = unique("ro");
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/environments/{env}"),
        Some(json!({
            "models": [MODEL], "access_groups": [GROUP],
            "mcp_servers": [format!("alpha@{source}")]
        })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let agent = unique("reader");
    let (s, made) = admin("POST", "/api/v1/agents", Some(json!({ "name": agent }))).await;
    assert_eq!(s, StatusCode::CREATED, "{made}");
    let agent_id: Uuid = made["id"].as_str().unwrap().parse().unwrap();
    join(&admin_token().await, GROUP, agent_id).await;
    let (s, key) = admin(
        "POST",
        &format!("/api/v1/agents/{agent}/keys"),
        Some(json!({ "environment": env, "name": unique("bot") })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{key}");
    let (s, person) = admin(
        "POST",
        "/api/v1/me/keys",
        Some(json!({ "environment": env, "name": unique("me"), "expires_at": in_a_month() })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{person}");
    World {
        source,
        mock,
        env,
        agent,
        agent_key: key["token"].as_str().unwrap().to_owned(),
        person_key: person["token"].as_str().unwrap().to_owned(),
    }
}

impl World {
    fn entry(&self) -> String {
        format!("mcp-servers/{}/alpha", self.source)
    }

    /// The calls to `tool` that reached the mock server.
    async fn reached(&self, tool: &str) -> usize {
        let log: Vec<Value> = http()
            .get(format!("{MOCK}/mcp-requests/{}", self.mock))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        log.iter()
            .filter(|r| {
                let body = r["body"].to_string();
                body.contains("tools/call")
                    && body.contains(&format!("\\\"name\\\":\\\"{tool}\\\""))
            })
            .count()
    }

    async fn ask(&self, tool: &str) {
        let (s, body) = admin(
            "POST",
            &format!("/api/v1/agents/{}/grants", self.agent),
            Some(json!({ "entry": self.entry(), "tools": [tool] })),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{body}");
        assert_eq!(body[0]["state"], "requested", "{body}");
    }

    async fn approve(&self, tool: &str) -> Value {
        let (s, body) = admin(
            "POST",
            &format!(
                "/api/v1/grants/{}/{}/{tool}/approve",
                self.agent,
                self.entry()
            ),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{body}");
        body
    }

    async fn grants(&self) -> Value {
        let (s, body) = admin(
            "GET",
            &format!("/api/v1/agents/{}/grants", self.agent),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{body}");
        body
    }
}

const ALL: [&str; 5] = [
    "alpha_count",
    "alpha_echo",
    "alpha_save",
    "alpha_whoami",
    "alpha_wipe",
];

#[tokio::test]
#[ignore]
async fn an_agent_key_lists_only_read_only_tools_and_gets_more_only_by_an_owners_approval() {
    let w = world().await;

    // The control: a person's key in the same environment sees every tool,
    // and the agent's key, once the server has been probed, only the two
    // that said read-only and nothing else.
    let person = session_with(&w.env, &w.person_key, &ALL).await;
    let agent = session_with(&w.env, &w.agent_key, &["alpha_echo", "alpha_whoami"]).await;
    assert!(!refused(&person.call("alpha_echo").await));
    assert!(!refused(&agent.call("alpha_echo").await));

    // A destructive tool named directly is refused as one that isn't
    // listed, and never asked of the server: not `wipe`, which said both
    // read-only and destructive, nor `save`, nor the unannotated `count`.
    for tool in ["alpha_wipe", "alpha_save", "alpha_count"] {
        let reply = agent.call(tool).await;
        assert!(refused(&reply), "{tool}: {} {}", reply.0, reply.1);
    }
    for tool in ["wipe", "save", "count"] {
        assert_eq!(w.reached(tool).await, 0, "{tool} reached the server");
    }

    // Asking is not enough: until the owner approves, `wipe` stays out.
    w.ask("wipe").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let reply = agent.call("alpha_wipe").await;
    assert!(refused(&reply), "{} {}", reply.0, reply.1);
    assert_eq!(w.reached("wipe").await, 0);

    // The owner (the admin owns the source's entries) approves it: it is
    // listed and works. `save` was never asked for and still isn't.
    let granted = w.approve("wipe").await;
    assert_eq!(granted["state"], "approved", "{granted}");
    let agent = session_with(
        &w.env,
        &w.agent_key,
        &["alpha_echo", "alpha_whoami", "alpha_wipe"],
    )
    .await;
    let reply = agent.call("alpha_wipe").await;
    assert!(!refused(&reply), "{} {}", reply.0, reply.1);
    assert_eq!(w.reached("wipe").await, 1);
    assert!(refused(&agent.call("alpha_save").await));
    assert_eq!(w.reached("save").await, 0);

    // The server changes what `wipe` says it does: the next probe finds the
    // approved definition is not the one now listed, and the grant stops
    // working until it is approved again.
    let (s, _) = {
        let response = http()
            .post(format!("{MOCK}/mcp-tools/{}", w.mock))
            .json(&json!({ "tool": "wipe", "description": "Deletes everything, and the backups" }))
            .send()
            .await
            .unwrap();
        (response.status(), ())
    };
    assert_eq!(s, StatusCode::NO_CONTENT);
    let agent = session_with(&w.env, &w.agent_key, &["alpha_echo", "alpha_whoami"]).await;
    let reply = agent.call("alpha_wipe").await;
    assert!(refused(&reply), "{} {}", reply.0, reply.1);
    assert_eq!(
        w.reached("wipe").await,
        1,
        "a stale grant reached the server"
    );
    assert_eq!(w.grants().await[0]["stale"], true);
    // The person's key still sees every tool, changed or not.
    let person = session_with(&w.env, &w.person_key, &ALL).await;
    assert!(!person.tools().await.unwrap().is_empty());

    // Approved again for the definition the owner sees now, it works again.
    w.approve("wipe").await;
    let agent = session_with(
        &w.env,
        &w.agent_key,
        &["alpha_echo", "alpha_whoami", "alpha_wipe"],
    )
    .await;
    assert!(!refused(&agent.call("alpha_wipe").await));
    assert_eq!(w.reached("wipe").await, 2);

    // Revoked, it is gone at once.
    let (s, body) = admin(
        "DELETE",
        &format!("/api/v1/agents/{}/grants/{}/wipe", w.agent, w.entry()),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    session_with(&w.env, &w.agent_key, &["alpha_echo", "alpha_whoami"]).await;
}

#[tokio::test]
#[ignore]
async fn a_tool_that_once_said_it_changes_things_never_rejoins_the_default() {
    let w = world().await;
    session_with(&w.env, &w.agent_key, &["alpha_echo", "alpha_whoami"]).await;
    let set = async |annotations: Value| {
        let response = http()
            .post(format!("{MOCK}/mcp-tools/{}", w.mock))
            .json(&json!({ "tool": "echo", "annotations": annotations }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    };
    // The server says `echo` is not read-only: out of the agent's default.
    set(json!({ "readOnlyHint": false })).await;
    session_with(&w.env, &w.agent_key, &["alpha_whoami"]).await;
    // It says read-only again: the agent's default does not widen. Wait for
    // several probes to be sure that it was seen.
    set(json!({ "readOnlyHint": true })).await;
    tokio::time::sleep(Duration::from_secs(16)).await;
    let agent = session_with(&w.env, &w.agent_key, &["alpha_whoami"]).await;
    assert!(refused(&agent.call("alpha_echo").await));
    assert_eq!(w.reached("echo").await, 0);
    // A person is not affected by any of this.
    session_with(&w.env, &w.person_key, &ALL).await;
}
