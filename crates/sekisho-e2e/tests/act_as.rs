//! Acting as an agent (D342) through agentgateway: a person who holds Run
//! on an agent exchanges their CLI session for a delegated token (the
//! request `sekisho token --as` and `sekisho run --as` make), works as the
//! agent for up to an hour without a key, and loses it the moment the
//! person loses Run or the session ends. Ignored by default; run with the
//! stack up:
//!   cargo test -p sekisho-e2e --test act_as -- --ignored --test-threads=1
//!
//! The MCP server is the mock's `annotated` mode (`echo` and `whoami`
//! read-only; `wipe` read-only and destructive), probed every 5 s.

use std::time::Duration;

use reqwest::StatusCode;
use sekisho_e2e::*;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};
use uuid::Uuid;

const OLD: &str = "2025-11-25";
const UPSTREAM: &str = "mock-model:8000";
/// A probe, the change reaching the hooks, and a session: well within this.
const WAIT: Duration = Duration::from_secs(75);

const GRANT: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
const ACCESS_TOKEN: &str = "urn:ietf:params:oauth:token-type:access_token";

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

/// A session once `tools/list` gives exactly `tools` (the probe reaches the
/// gateway after a moment).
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
        sleep(Duration::from_millis(500)).await;
    }
}

/// A tool that isn't listed (-32602), as the gateway answers one the
/// caller may not reach.
fn refused(reply: &(StatusCode, Value)) -> bool {
    reply.1["error"]["code"].as_i64() == Some(-32602)
}

// --- The world ---

struct World {
    mock: String,
    env: String,
    agent: String,
    agent_id: Uuid,
    /// The group that holds Run on the agent, and the person in it.
    runners: String,
    person: Uuid,
    tokens: Tokens,
}

async fn world() -> World {
    seed().await;
    let admin_access = admin_token().await;
    let source = unique("act");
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
    let env = unique("act");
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

    let agent = unique("actor");
    let (s, made) = admin("POST", "/api/v1/agents", Some(json!({ "name": agent }))).await;
    assert_eq!(s, StatusCode::CREATED, "{made}");
    let agent_id: Uuid = made["id"].as_str().unwrap().parse().unwrap();
    join(&admin_access, GROUP, agent_id).await;

    // A person in the environment's group who is in a group that holds Run
    // on the agent, and nothing else.
    let address = format!("{}@example.com", unique("ada"));
    let (person, password) = invite(&admin_access, &address, &[GROUP]).await;
    let runners = unique("runners");
    join(&admin_access, &runners, person).await;
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/agents/{agent}/access/run"),
        Some(json!({ "group": runners })),
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    let tokens = sign_in(&address, &password).await;
    World {
        mock,
        env,
        agent,
        agent_id,
        runners,
        person,
        tokens,
    }
}

impl World {
    /// What `sekisho token --as <agent> --env <env>` asks Sekisho (RFC 8693):
    /// the answer's status and body.
    async fn exchange(&self, agent: &str) -> (StatusCode, Value) {
        let response = http()
            .post(format!("{ADMIN}/oauth/token"))
            .form(&[
                ("grant_type", GRANT),
                ("client_id", CLI),
                ("subject_token", self.tokens.access.as_str()),
                ("subject_token_type", ACCESS_TOKEN),
                ("agent", agent),
                ("environment", self.env.as_str()),
            ])
            .send()
            .await
            .unwrap();
        let status = response.status();
        (status, response.json().await.unwrap())
    }

    async fn delegated(&self) -> String {
        let (s, body) = self.exchange(&self.agent).await;
        assert_eq!(s, StatusCode::OK, "{body}");
        assert_eq!(body["issued_token_type"], ACCESS_TOKEN, "{body}");
        let lasts = body["expires_in"].as_i64().unwrap();
        assert!((3000..=3600).contains(&lasts), "{body}");
        body["access_token"].as_str().unwrap().to_owned()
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
}

/// Calls until `env` answers `token` with `status`, within 5 s: changes the
/// hooks learn of from a notification.
async fn until(env: &str, token: &str, status: StatusCode) -> Value {
    let start = Instant::now();
    loop {
        let (now, body) = chat(env, token, 1).await;
        if now == status {
            return body;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{env} still answers {now}: {body}"
        );
        sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
#[ignore]
async fn a_run_holder_works_as_the_agent_and_loses_it_with_run_or_the_session() {
    let w = world().await;

    // The exchange gives a token only to a Run holder; an agent that isn't
    // there is one refusal, which is the same as any other.
    let (s, unknown) = w.exchange("no-such-agent").await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{unknown}");
    assert_eq!(unknown["error"], "invalid_target", "{unknown}");
    let token = w.delegated().await;

    // The token is no key to Sekisho's API, nor to the person's other
    // places: only the model and MCP routes take it.
    let (s, _) = by(&token, "GET", "/api/v1/me", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // A model call as the agent: it works, and the spend is the agent's.
    wait_route(&w.env, &token).await;
    let agent_budget = {
        let (s, b) = admin(
            "POST",
            "/api/v1/budgets",
            Some(json!({
                "name": unique("agent"), "scope": "person", "person": w.agent_id,
                "limit": "100", "window": "month"
            })),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED, "{b}");
        b["id"].as_str().unwrap().to_owned()
    };
    let person_budget = {
        let (s, b) = admin(
            "POST",
            "/api/v1/budgets",
            Some(json!({
                "name": unique("person"), "scope": "person", "person": w.person,
                "limit": "100", "window": "month"
            })),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED, "{b}");
        b["id"].as_str().unwrap().to_owned()
    };
    let (s, body) = chat(&w.env, &token, 1).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert!(charged(&agent_budget).await > 0);
    assert_eq!(micro_usd(&spent(&person_budget).await), 0);
    // The record names both.
    let calls = wait_model_calls(&w.env, 1).await;
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert_eq!(calls[0]["actor_kind"], "agent");
    assert_eq!(calls[0]["actor_id"], json!(w.agent_id));
    assert_eq!(calls[0]["actor_name"], json!(w.agent));
    assert_eq!(calls[0]["on_behalf_of_id"], json!(w.person));
    assert_eq!(calls[0]["key_id"], Value::Null);

    // MCP: the agent's read-only default applies, whatever the person may
    // do. `echo` works; `wipe` is refused and never reaches the server.
    let mcp = session_with(&w.env, &token, &["alpha_echo", "alpha_whoami"]).await;
    assert!(!refused(&mcp.call("alpha_echo").await));
    assert!(refused(&mcp.call("alpha_wipe").await));
    assert_eq!(w.reached("wipe").await, 0);

    // The person loses Run (leaves the group that held it): the next call
    // fails within 5 s, on every route.
    let admin_access = admin_token().await;
    leave(&admin_access, &w.runners, w.person).await;
    until(&w.env, &token, StatusCode::FORBIDDEN).await;
    let (s, _, _) = Mcp::new(&w.env, &token)
        .post(
            "initialize",
            json!({
                "protocolVersion": OLD, "capabilities": {},
                "clientInfo": { "name": "e2e", "version": "1" }
            }),
            1,
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, refused_now) = w.exchange(&w.agent).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{refused_now}");
    assert_eq!(
        refused_now, unknown,
        "refused like an agent that isn't there"
    );

    // Run back: the same token works again, the person never signed out.
    join(&admin_access, &w.runners, w.person).await;
    until(&w.env, &token, StatusCode::OK).await;

    // Logged out: the session ends and the next call fails within 5 s.
    revoke(&w.tokens).await;
    until(&w.env, &token, StatusCode::UNAUTHORIZED).await;
    let (s, _) = w.exchange(&w.agent).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}
