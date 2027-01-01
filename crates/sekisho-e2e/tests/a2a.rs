//! Each environment's A2A agents through agentgateway: the calls and cards
//! of the agents it lists, what reaches an agent, and whose tasks are whose.

use std::time::{Duration, Instant};

use reqwest::StatusCode;
use sekisho_core::caller_token;
use sekisho_core::session_token::PublicKey;
use sekisho_e2e::*;
use serde_json::{Value, json};
use uuid::Uuid;

const VALUE: &str = "agent-secret-for-e2e-1234";

// --- Cards, agents and environments ---

fn v03_card(url: &str) -> Value {
    json!({
        "name": "Agent", "description": "An agent.", "version": "1.0.0",
        "protocolVersion": "0.3.0", "url": url, "preferredTransport": "JSONRPC",
        "capabilities": {"streaming": true}, "skills": []
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Version {
    V10,
    V03,
}

/// One agent in a world: its mock's name, where the mock is, and its entry.
#[derive(Clone)]
struct Agent {
    name: String,
    url: String,
    version: Version,
}

impl Agent {
    fn method(&self, v10: &'static str, v03: &'static str) -> &'static str {
        match self.version {
            Version::V10 => v10,
            Version::V03 => v03,
        }
    }

    fn send(&self) -> &'static str {
        self.method("SendMessage", "message/send")
    }

    fn stream(&self) -> &'static str {
        self.method("SendStreamingMessage", "message/stream")
    }

    fn get(&self) -> &'static str {
        self.method("GetTask", "tasks/get")
    }
}

/// A catalog source with agents (`name`, version, `caller_identity`), and an
/// environment that lists them all.
struct World {
    source: String,
    env: String,
    agents: Vec<Agent>,
}

async fn world(specs: &[(&str, Version, bool)]) -> World {
    seed().await;
    let source = unique("a2a");
    let mut files: Vec<(String, String)> = Vec::new();
    let mut agents = Vec::new();
    for (name, version, caller_identity) in specs {
        let mock = unique(name);
        let url = format!("{MOCK_INTERNAL}/a2a/{mock}");
        set_card(
            &mock,
            match version {
                Version::V10 => agent_card(&url),
                Version::V03 => v03_card(&url),
            },
        )
        .await;
        files.push((
            format!("{name}.yaml"),
            format!(
                "apiVersion: sekisho/v1alpha1\nkind: A2AAgent\nname: {name}\n\
                 description: The {name} agent.\nurl: {url}\ncaller_identity: {caller_identity}\n"
            ),
        ));
        agents.push(Agent {
            name: (*name).to_owned(),
            url,
            version: *version,
        });
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    git_commit(&source, &files).await;
    let report = add_source(&source, "catalog", &source).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    let env = unique("a2a");
    let listed: Vec<String> = specs
        .iter()
        .map(|(n, _, _)| format!("{n}@{source}"))
        .collect();
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/environments/{env}"),
        Some(json!({ "access_groups": [GROUP], "a2a_agents": listed })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    World {
        source,
        env,
        agents,
    }
}

impl World {
    fn target(&self, agent: &Agent) -> String {
        format!("{GATEWAY}/env/{}/a2a/{}", self.env, agent.name)
    }

    /// The mock's name for the agent: the last segment of its URL.
    fn mock(&self, agent: &Agent) -> String {
        agent.url.rsplit('/').next().unwrap().to_owned()
    }

    /// Waits until the gateway serves the agent's card to `token`.
    async fn ready(&self, agent: &Agent, token: &str) {
        let start = Instant::now();
        loop {
            let status = self.card(agent, token).await.0;
            if status == StatusCode::OK {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "{} never had a card: {status}",
                agent.name
            );
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }

    async fn card(&self, agent: &Agent, token: &str) -> (StatusCode, Value) {
        let response = http()
            .get(format!(
                "{}/.well-known/agent-card.json",
                self.target(agent)
            ))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn post(&self, agent: &Agent, token: &str, body: &Value) -> (StatusCode, Value) {
        let response = self.raw(agent, token, body.to_string()).await;
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn raw(&self, agent: &Agent, token: &str, body: String) -> reqwest::Response {
        http()
            .post(self.target(agent))
            .bearer_auth(token)
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap()
    }

    /// What reached the agent's mock.
    async fn received(&self, agent: &Agent) -> Vec<Value> {
        http()
            .get(format!("{MOCK}/a2a-requests/{}", self.mock(agent)))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    /// A stream from `agent` that never ends by itself, its first event read.
    async fn endless(&self, agent: &Agent, token: &str) -> reqwest::Response {
        let body = rpc(agent.stream(), text("forever")).to_string();
        let mut stream = self.raw(agent, token, body).await;
        assert_eq!(stream.status(), StatusCode::OK);
        assert!(stream.chunk().await.unwrap().is_some(), "no first event");
        stream
    }

    /// `stream` ends within 2.5 s of `cut`, and the agent is told to stop:
    /// `hung_up` streams of its own, this one among them.
    async fn ends(
        &self,
        agent: &Agent,
        mut stream: reqwest::Response,
        cut: Instant,
        hung_up: usize,
        what: &str,
    ) {
        loop {
            match tokio::time::timeout(Duration::from_secs(8), stream.chunk()).await {
                Ok(Ok(Some(_))) => continue,
                Ok(_) => break,
                Err(_) => panic!("{what}: the stream was still open after 8 s"),
            }
        }
        let ended = cut.elapsed();
        println!("{what} ended an A2A stream after {ended:?}");
        assert!(ended <= Duration::from_millis(2500), "{what}: {ended:?}");
        let start = Instant::now();
        while self
            .received(agent)
            .await
            .iter()
            .filter(|e| e["stream_closed"].is_u64())
            .count()
            < hung_up
        {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{what}: the agent never saw the hang-up"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Calls only: the log also holds streams that were hung up.
    async fn calls(&self, agent: &Agent) -> Vec<Value> {
        let mut all = self.received(agent).await;
        all.retain(|e| e["method"].is_string());
        all
    }
}

fn rpc(method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })
}

fn text(text: &str) -> Value {
    json!({ "message": { "messageId": "m1", "role": "ROLE_USER", "parts": [{ "text": text }] } })
}

/// The events of a stream's body.
fn events(body: &str) -> Vec<Value> {
    body.lines()
        .filter_map(|l| l.strip_prefix("data:"))
        .filter_map(|l| serde_json::from_str(l.trim()).ok())
        .collect()
}

// --- People ---

struct Person {
    id: Uuid,
    api: String,
}

async fn person() -> Person {
    let email = format!("{}@example.com", unique("a2a-person"));
    let (id, password) = invite(&admin_token().await, &email, &[GROUP]).await;
    let api = sign_in(&email, &password).await.access;
    Person { id, api }
}

impl Person {
    /// A key's ID and token for `env`.
    async fn key(&self, env: &str) -> (String, String) {
        let body = json!({ "environment": env, "name": unique("key"), "expires_at": in_a_month() });
        let (s, body) = by(&self.api, "POST", "/api/v1/me/keys", Some(body)).await;
        assert_eq!(s, StatusCode::CREATED, "{body}");
        (
            body["id"].as_str().unwrap().to_owned(),
            body["token"].as_str().unwrap().to_owned(),
        )
    }
}

fn header<'a>(entry: &'a Value, name: &str) -> Option<&'a str> {
    entry["headers"][name].as_str()
}

// --- Tests ---

#[tokio::test]
#[ignore]
async fn a_call_and_a_stream_work_on_each_version_and_nothing_of_sekishos_reaches_the_agent() {
    let w = world(&[
        ("modern", Version::V10, false),
        ("legacy", Version::V03, false),
    ])
    .await;
    let ana = person().await;
    let (_, key) = ana.key(&w.env).await;
    for agent in &w.agents {
        w.ready(agent, &key).await;
        // Claude Code behind a proxy, with copies of what only the gateway
        // may say (plan 6): the agent gets none, and the hook is shown the
        // address the proxy's line names.
        let version = unique("9.8");
        let mut request = http()
            .post(w.target(agent))
            .bearer_auth(&key)
            .header("x-sekisho-tool", "claude-code")
            .header(
                "user-agent",
                format!("claude-cli/{version} (external, cli)"),
            )
            .json(&rpc(agent.send(), text("hi")));
        for (name, value) in FORGED_CONTEXT {
            request = request.header(name, value);
        }
        let response = request.send().await.unwrap();
        let s = response.status();
        let sent: Value = response.json().await.unwrap_or(Value::Null);
        assert_eq!(s, StatusCode::OK, "{sent}");
        hook_saw_claude_code(&version, "a2a").await;
        let task = match agent.version {
            Version::V10 => sent["result"]["task"].clone(),
            Version::V03 => sent["result"].clone(),
        };
        let id = task["id"].as_str().unwrap_or_else(|| panic!("{sent}"));
        let (_, got) = w
            .post(agent, &key, &rpc(agent.get(), json!({ "id": id })))
            .await;
        assert_eq!(got["result"]["id"], id, "{got}");

        let response = w
            .raw(
                agent,
                &key,
                rpc(agent.stream(), text("stream:2")).to_string(),
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let streamed = events(&response.text().await.unwrap());
        assert_eq!(streamed.len(), 3, "{streamed:?}");

        // The agent got the calls, as the agent's own host and path, and
        // none of the caller's credentials or Sekisho's headers.
        let calls = w.calls(agent).await;
        assert_eq!(calls.len(), 3, "{calls:?}");
        for call in &calls {
            assert_eq!(call["path"], format!("/a2a/{}", w.mock(agent)));
            assert_eq!(header(call, "host"), Some("mock-model:8000"), "{call}");
            for name in [
                "authorization",
                "cookie",
                "x-sekisho-caller",
                "x-sekisho-key",
            ] {
                assert_eq!(header(call, name), None, "{name} reached the agent: {call}");
            }
            assert!(
                call["headers"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .all(|k| !k.starts_with("x-sekisho-")),
                "{call}"
            );
        }
        // The card says where to call: Sekisho.
        let (s, card) = w.card(agent, &key).await;
        assert_eq!(s, StatusCode::OK);
        assert!(card.to_string().contains(&w.target(agent)), "{card}");
        assert!(!card.to_string().contains(&agent.url), "{card}");
    }
}

#[tokio::test]
#[ignore]
async fn an_agent_told_who_calls_gets_a_token_that_verifies_and_one_that_isnt_gets_none() {
    let w = world(&[("told", Version::V10, true), ("blind", Version::V10, false)]).await;
    let ana = person().await;
    let (key_id, key) = ana.key(&w.env).await;
    let (told, blind) = (&w.agents[0], &w.agents[1]);
    w.ready(told, &key).await;
    w.ready(blind, &key).await;
    // A caller can't claim to be someone else.
    for agent in [told, blind] {
        let forged = http()
            .post(w.target(agent))
            .bearer_auth(&key)
            .header("x-sekisho-caller", "forged")
            // The guard can't read a compressed answer: the agent is asked
            // for none, whatever the caller asked.
            .header("accept-encoding", "gzip, br")
            .json(&rpc("SendMessage", text("hi")))
            .send()
            .await
            .unwrap();
        assert_eq!(forged.status(), StatusCode::OK);
    }
    let (told_calls, blind_calls) = (w.calls(told).await, w.calls(blind).await);
    for call in told_calls.iter().chain(&blind_calls) {
        assert_eq!(header(call, "accept-encoding"), Some("identity"), "{call}");
    }
    assert_eq!(header(&blind_calls[0], "x-sekisho-caller"), None);
    let token = header(&told_calls[0], "x-sekisho-caller").expect("a caller token");
    assert_ne!(token, "forged");

    // Checked as an agent would: Sekisho's keys, the agent's own URL.
    let jwks: Value = http()
        .get(format!("{ADMIN}/oauth/jwks"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let keys: Vec<PublicKey> = jwks["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| PublicKey::from_jwk(k).expect("a JWK Sekisho signs with"))
        .collect();
    let now = time::OffsetDateTime::now_utc();
    let claims = caller_token::verify(
        token,
        |kid| keys.iter().find(|k| k.kid == kid).cloned(),
        ADMIN,
        &told.url,
        now,
    )
    .unwrap_or_else(|e| panic!("the token doesn't verify: {e:?}"));
    assert_eq!(claims.sub, ana.id.to_string());
    assert_eq!(claims.env, w.env);
    assert_eq!(claims.key.as_deref(), Some(key_id.as_str()));
    // Not for another agent.
    assert!(
        caller_token::verify(
            token,
            |kid| keys.iter().find(|k| k.kid == kid).cloned(),
            ADMIN,
            &blind.url,
            now
        )
        .is_err()
    );
    // A person's own session works too, and has no key.
    let session_call = http()
        .post(w.target(told))
        .bearer_auth(&ana.api)
        .json(&rpc("SendMessage", text("hi")))
        .send()
        .await
        .unwrap();
    assert_eq!(session_call.status(), StatusCode::OK);
    let calls = w.calls(told).await;
    let session_token = header(calls.last().unwrap(), "x-sekisho-caller").unwrap();
    let claims = caller_token::unverified_claims(session_token).unwrap();
    assert_eq!(claims["sub"], ana.id.to_string());
    assert!(claims.get("key").is_none_or(Value::is_null), "{claims}");
}

/// The record of an agent call, and its end: whether the call came by the
/// agent's route or as an MCP tool, it is one record, with an end that has
/// its request ID (D372). None of what was said is in either.
#[tokio::test]
#[ignore]
async fn an_agent_call_by_route_and_by_tool_is_one_record_each() {
    let w = world(&[("asked", Version::V10, false)]).await;
    let ana = person().await;
    let (key_id, key) = ana.key(&w.env).await;
    let agent = &w.agents[0];
    w.ready(agent, &key).await;
    let marker = unique("said-to-the-agent").replace('-', "");

    // By its route, with an ID of the client's own.
    let forged = "f".repeat(32);
    let response = http()
        .post(w.target(agent))
        .bearer_auth(&key)
        .header("x-sekisho-request", &forged)
        .json(&rpc("SendMessage", text(&format!("done:{marker}"))))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let answer = response.text().await.unwrap();
    assert!(answer.contains(&marker), "{answer}");
    let by_route = wait_tool_calls(&w.env, 1).await;
    assert_eq!(by_route.len(), 1, "{by_route:#?}");

    // And as a tool: a record of the tool call too, which the agent's names.
    let tools = Tools::start(&w.env, &key).await;
    tools
        .listed(&["sekisho_agent_result", "sekisho_ask_asked"])
        .await;
    let (error, said) = tools
        .call(
            "sekisho_ask_asked",
            json!({ "message": format!("done:{marker}") }),
        )
        .await;
    assert!(!error && said.contains(&marker), "{said}");
    wait_tool_calls(&w.env, 3).await;
    let ends = wait_audit_events(&w.env, "agent.call_ended", 2).await;
    // A second record of either would have come by now.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let rows = wait_tool_calls(&w.env, 3).await;
    assert_eq!(rows.len(), 3, "{rows:#?}");
    assert_eq!(ends.len(), 2, "{ends:#?}");

    let agents: Vec<&Value> = rows.iter().filter(|r| r["kind"] == "agent").collect();
    let tool = rows
        .iter()
        .find(|r| r["kind"] == "mcp")
        .expect("the tool call");
    assert_eq!(agents.len(), 2, "{rows:#?}");
    // The tool asks for a stream, as the agent's card offers one.
    for (row, method) in agents.iter().zip(["SendMessage", "SendStreamingMessage"]) {
        assert_eq!(row["a2a_method"], method, "{row}");
        assert_eq!(row["target_name"], "asked", "{row}");
        assert_eq!(row["credential_id"], key_id, "{row}");
        assert_eq!(row["outcome"], "unknown", "the record of a request: {row}");
        let id = row["request_id"].as_str().expect("a request ID");
        assert_eq!(id.len(), 32, "{row}");
        assert_ne!(id, forged);
        let end: Vec<_> = ends.iter().filter(|e| e["request_id"] == id).collect();
        assert_eq!(end.len(), 1, "{ends:#?}");
        assert_eq!(end[0]["outcome"], "success", "{end:?}");
        assert_eq!(end[0]["details"]["status"], 200, "{end:?}");
    }
    assert_eq!(agents[0]["request_id"], by_route[0]["request_id"]);
    assert_eq!(agents[0]["parent_request_id"], Value::Null);
    assert_eq!(agents[1]["parent_request_id"], tool["request_id"]);
    assert!(tool["request_id"].is_string(), "{tool}");
    assert_eq!(tool["mcp_tool"], "ask_asked");
    assert_eq!(tool["outcome"], "success", "{tool}");
    // The client is the tool call's, on both.
    for row in [tool, agents[1]] {
        assert_eq!(row["user_agent"], CLIENT, "{row}");
        assert_eq!(row["trace_id"], TRACE, "{row}");
    }

    // The agent was sent no ID, and nothing kept what was said.
    for call in w.calls(agent).await {
        assert_eq!(header(&call, "x-sekisho-request"), None, "{call}");
    }
    assert_nowhere_in_the_database(&marker, &w.env);
}

/// The gateway logs an error for each `extauthz` value it can't work out, so
/// a route asks only for what its hook answers.
#[tokio::test]
#[ignore]
async fn a_card_fetch_leaves_no_record_and_no_gateway_error() {
    let failed = || {
        compose_output(&["logs", "--no-color", "agentgateway"])
            .lines()
            .filter(|line| line.contains("failed to evaluate"))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let before = failed().len();
    let w = world(&[("carded", Version::V10, false)]).await;
    let ana = person().await;
    let (_, key) = ana.key(&w.env).await;
    let agent = &w.agents[0];
    w.ready(agent, &key).await;
    let (s, card) = w.card(agent, &key).await;
    assert_eq!(s, StatusCode::OK, "{card}");
    // A call to an agent that isn't told who calls: the hook answers no
    // caller, and the client's own goes no further.
    let response = http()
        .post(w.target(agent))
        .bearer_auth(&key)
        .header("x-sekisho-caller", "forged")
        .json(&rpc("SendMessage", text("hi")))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response.bytes().await.unwrap();
    let ends = wait_audit_events(&w.env, "agent.call_ended", 1).await;
    assert_eq!(ends.len(), 1, "{ends:#?}");

    let rows = wait_tool_calls(&w.env, 1).await;
    assert_eq!(rows.len(), 1, "only the call is recorded: {rows:#?}");
    let received = w.received(agent).await;
    let calls = w.calls(agent).await;
    assert_eq!(calls.len(), 1, "{received:#?}");
    assert_eq!(header(&calls[0], "x-sekisho-caller"), None);
    let errors = failed();
    assert_eq!(errors.len(), before, "{:#?}", errors.last());
}

#[tokio::test]
#[ignore]
async fn an_admins_credential_replaces_the_callers_and_goes_when_removed() {
    let w = world(&[("guarded", Version::V10, false)]).await;
    let agent = &w.agents[0];
    let ana = person().await;
    let (_, key) = ana.key(&w.env).await;
    w.ready(agent, &key).await;
    let path = format!("/api/v1/catalog/a2a-agents/{}/guarded/credential", w.source);
    let (s, body) = admin(
        "PUT",
        &path,
        Some(json!({ "header": "Authorization", "value": format!("Bearer {VALUE}") })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains(VALUE));

    // Until the gateway has the credential, the agent gets none.
    let start = Instant::now();
    loop {
        let (s, _) = w.post(agent, &key, &rpc("SendMessage", text("hi"))).await;
        assert_eq!(s, StatusCode::OK);
        let last = w.calls(agent).await.pop().unwrap();
        match header(&last, "authorization") {
            None => {}
            Some(got) => {
                // The admin's, never the caller's own key.
                assert_eq!(got, format!("Bearer {VALUE}"), "{last}");
                break;
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the credential never reached the gateway"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    let (s, _) = admin("DELETE", &path, None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let start = Instant::now();
    loop {
        w.post(agent, &key, &rpc("SendMessage", text("hi"))).await;
        let last = w.calls(agent).await.pop().unwrap();
        if header(&last, "authorization").is_none() {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the credential stayed after it was removed"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

#[tokio::test]
#[ignore]
async fn every_refusal_leaves_the_agent_untouched() {
    let w = world(&[
        ("closed", Version::V10, false),
        ("old", Version::V03, false),
    ])
    .await;
    let (closed, old) = (&w.agents[0], &w.agents[1]);
    let ana = person().await;
    let (_, key) = ana.key(&w.env).await;
    w.ready(closed, &key).await;
    w.ready(old, &key).await;

    let refusals: Vec<(&str, String, &str)> = vec![
        ("not_json", "not json".into(), "not_json"),
        ("batch", json!([rpc("GetTask", json!({"id": "t"}))]).to_string(), "batch"),
        (
            "duplicate",
            r#"{"jsonrpc":"2.0","id":1,"method":"GetTask","method":"GetTask","params":{"id":"t"}}"#
                .into(),
            "duplicate_key",
        ),
        (
            "method",
            rpc("CreateTaskPushNotificationConfig", json!({})).to_string(),
            "method_not_allowed",
        ),
        (
            "push",
            rpc(
                "SendMessage",
                json!({ "message": { "parts": [] },
                        "configuration": { "taskPushNotificationConfig": { "url": "https://x" } } }),
            )
            .to_string(),
            "push_notifications",
        ),
        ("list", rpc("ListTasks", json!({})).to_string(), "list_tasks"),
        (
            "version",
            rpc("message/send", text("hi")).to_string(),
            "method_not_allowed",
        ),
    ];
    for (what, body, reason) in refusals {
        let response = w.raw(closed, &key, body).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{what}");
        let answer: Value = response.json().await.unwrap();
        assert_eq!(answer["error"], "a2a_refused", "{what}: {answer}");
        assert_eq!(answer["reason"], reason, "{what}: {answer}");
    }
    // The other version's methods on the old agent.
    let response = w
        .raw(old, &key, rpc("SendMessage", text("hi")).to_string())
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // Too large to read, and a caller nobody knows.
    let large = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"SendMessage","params":{{"message":{{"parts":[{{"text":"{}"}}]}}}}}}"#,
        "x".repeat(3 * 1024 * 1024)
    );
    assert_eq!(
        w.raw(closed, &key, large).await.status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    let nobody = w
        .raw(
            closed,
            "sek_nope_nope",
            rpc("GetTask", json!({"id": "t"})).to_string(),
        )
        .await;
    assert_eq!(nobody.status(), StatusCode::UNAUTHORIZED);
    // An MCP endpoint's token is not an A2A caller.
    let mcp_only = {
        let email = format!("{}@example.com", unique("a2a-mcp"));
        let (_, password) = invite(&admin_token().await, &email, &[GROUP]).await;
        tool_sign_in(&email, &password, &format!("{GATEWAY}/env/{}/mcp", w.env))
            .await
            .access
    };
    let refused = w
        .raw(
            closed,
            &mcp_only,
            rpc("GetTask", json!({"id": "t"})).to_string(),
        )
        .await;
    assert!(
        refused.status() == StatusCode::UNAUTHORIZED || refused.status() == StatusCode::FORBIDDEN,
        "{}",
        refused.status()
    );
    // An agent the environment doesn't list is the same 404 as one that
    // doesn't exist.
    let url = format!("{GATEWAY}/env/{}/a2a/nobody", w.env);
    let missing = http()
        .post(url)
        .bearer_auth(&key)
        .json(&rpc("GetTask", json!({})))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    assert!(
        w.calls(closed).await.is_empty(),
        "{:?}",
        w.calls(closed).await
    );
    assert!(w.calls(old).await.is_empty());
}

/// A client may follow a redirect, past the gateway, with its message.
#[tokio::test]
#[ignore]
async fn an_agents_redirect_is_not_passed_on() {
    let w = world(&[("moved", Version::V10, false)]).await;
    let agent = &w.agents[0];
    let ana = person().await;
    let (_, key) = ana.key(&w.env).await;
    w.ready(agent, &key).await;
    for method in [agent.send(), agent.stream()] {
        let body = rpc(method, text("moved:")).to_string();
        let response = w.raw(agent, &key, body).await;
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY, "{method}");
        assert!(response.headers().get("location").is_none(), "{method}");
    }
    assert_eq!(w.calls(agent).await.len(), 2);
}

#[tokio::test]
#[ignore]
async fn a_stream_is_cut_within_two_seconds_of_a_revocation() {
    let w = world(&[("endless", Version::V10, false)]).await;
    let agent = &w.agents[0];
    let ana = person().await;
    let (key_id, key) = ana.key(&w.env).await;
    w.ready(agent, &key).await;
    let stream = w.endless(agent, &key).await;
    let cut = Instant::now();
    let (s, body) = by(
        &ana.api,
        "POST",
        &format!("/api/v1/me/keys/{key_id}/revoke"),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    w.ends(agent, stream, cut, 1, "a revoked key").await;
}

#[tokio::test]
#[ignore]
async fn an_agents_stream_ends_when_the_persons_sign_in_ends_or_they_are_disabled() {
    let w = world(&[("endless", Version::V10, false)]).await;
    let agent = &w.agents[0];
    let admin_id = {
        let (_, me) = admin("GET", "/api/v1/me", None).await;
        me["id"].as_str().unwrap().to_owned()
    };

    // The person signs out.
    let email = format!("{}@example.com", unique("a2a-person"));
    let (_, password) = invite(&admin_token().await, &email, &[GROUP]).await;
    let tokens = sign_in(&email, &password).await;
    w.ready(agent, &tokens.access).await;
    let stream = w.endless(agent, &tokens.access).await;
    let cut = Instant::now();
    revoke(&tokens).await;
    w.ends(agent, stream, cut, 1, "a sign-out").await;

    // The person is offboarded, which disables them.
    let ben = person().await;
    let (_, key) = ben.key(&w.env).await;
    w.ready(agent, &key).await;
    let stream = w.endless(agent, &key).await;
    let cut = Instant::now();
    let (s, body) = admin(
        "POST",
        &format!("/api/v1/users/{}/offboard", ben.id),
        Some(json!({ "new_owner": admin_id })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    w.ends(agent, stream, cut, 2, "a disabled person").await;
}

#[tokio::test]
#[ignore]
async fn a_quarantined_agent_is_gone_from_an_open_mcp_session_within_five_seconds() {
    let w = world(&[
        ("risky", Version::V10, false),
        ("steady", Version::V10, false),
    ])
    .await;
    let agent = &w.agents[0];
    let ana = person().await;
    let (_, key) = ana.key(&w.env).await;
    let tools = Tools::start(&w.env, &key).await;
    tools
        .listed(&[
            "sekisho_agent_result",
            "sekisho_ask_risky",
            "sekisho_ask_steady",
        ])
        .await;
    let ask = || tools.call("sekisho_ask_risky", json!({ "message": "say:hello" }));
    let (error, said) = ask().await;
    assert!(!error && said.contains("hello"), "{said}");

    let path = format!("/api/v1/catalog/a2a-agents/{}/risky/quarantine", w.source);
    let (s, body) = admin("POST", &path, Some(json!({ "reason": "Leaks data." }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let since = Instant::now();
    loop {
        if ask().await.0 {
            break;
        }
        assert!(
            since.elapsed() < Duration::from_secs(5),
            "the open session still asks the agent after 5 s"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    println!(
        "quarantine reached the open session after {:?}",
        since.elapsed()
    );
    let before = w.calls(agent).await.len();
    let (error, said) = ask().await;
    assert!(error, "{said}");
    assert_eq!(w.calls(agent).await.len(), before, "the agent heard it");

    // A new session lists the other agent only.
    let now = Tools::start(&w.env, &key).await;
    now.listed(&["sekisho_agent_result", "sekisho_ask_steady"])
        .await;
    assert!(
        since.elapsed() < Duration::from_secs(5),
        "{:?}",
        since.elapsed()
    );
    let (s, body) = admin("DELETE", &path, None).await;
    assert_eq!(s, StatusCode::OK, "{body}");
}

#[tokio::test]
#[ignore]
async fn a_quarantined_agents_card_and_route_go_within_five_seconds() {
    let w = world(&[("risky", Version::V10, false)]).await;
    let agent = &w.agents[0];
    let ana = person().await;
    let (_, key) = ana.key(&w.env).await;
    w.ready(agent, &key).await;
    let (s, _) = w.post(agent, &key, &rpc("SendMessage", text("hi"))).await;
    assert_eq!(s, StatusCode::OK);

    let path = format!("/api/v1/catalog/a2a-agents/{}/risky/quarantine", w.source);
    let (s, body) = admin("POST", &path, Some(json!({ "reason": "Leaks data." }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let since = Instant::now();
    loop {
        let card = w.card(agent, &key).await.0;
        let call = w.post(agent, &key, &rpc("SendMessage", text("hi"))).await.0;
        if card == StatusCode::NOT_FOUND && call == StatusCode::NOT_FOUND {
            break;
        }
        assert!(
            since.elapsed() < Duration::from_secs(5),
            "still there after 5 s: card {card}, call {call}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    println!("quarantine took {:?}", since.elapsed());
    let (s, body) = admin("DELETE", &path, None).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    w.ready(agent, &key).await;

    // agentgateway has no route for it, yet the hooks are asked, and record
    // why the call was refused.
    let row = wait_audit_row(&w.env, "server_quarantined", "a2a").await;
    assert_eq!(row["event"], "access.refused", "{row}");
}

#[tokio::test]
#[ignore]
async fn a_served_card_still_works_when_the_agent_is_down() {
    seed().await;
    let source = unique("a2a-down");
    let mock = unique("down");
    // Nothing listens at the agent's address; its card is at the mock's.
    let url = "http://mock-model:9/a2a/down";
    set_card(&mock, agent_card(url)).await;
    let catalog = format!(
        "apiVersion: sekisho/v1alpha1\nkind: A2AAgent\nname: down\ndescription: Down.\n\
         url: {url}\ncard_url: {MOCK_INTERNAL}/a2a/{mock}/.well-known/agent-card.json\n"
    );
    git_commit(&source, &[("agents.yaml", &catalog)]).await;
    let report = add_source(&source, "catalog", &source).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    let env = unique("a2a");
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/environments/{env}"),
        Some(json!({ "access_groups": [GROUP], "a2a_agents": [format!("down@{source}")] })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let ana = person().await;
    let (_, key) = ana.key(&env).await;
    let w = World {
        source,
        env,
        agents: vec![Agent {
            name: "down".into(),
            url: url.into(),
            version: Version::V10,
        }],
    };
    w.ready(&w.agents[0], &key).await;
    let (s, card) = w.card(&w.agents[0], &key).await;
    assert_eq!(s, StatusCode::OK);
    assert!(card.to_string().contains(&w.target(&w.agents[0])), "{card}");
    // The call itself fails where the agent is, not as a Sekisho error.
    let (s, _) = w
        .post(&w.agents[0], &key, &rpc("SendMessage", text("hi")))
        .await;
    assert!(s.is_server_error(), "{s}");
}

#[tokio::test]
#[ignore]
async fn ben_cannot_use_anas_task_or_context_even_from_a_streams_first_event() {
    let w = world(&[
        ("shared", Version::V10, false),
        ("sharedold", Version::V03, true),
    ])
    .await;
    let (ana, ben) = (person().await, person().await);
    let ((_, ana_key), (_, ben_key)) = (ana.key(&w.env).await, ben.key(&w.env).await);
    for agent in &w.agents {
        w.ready(agent, &ana_key).await;
        // Ana's stream: its first event names her task and context.
        let response = w
            .raw(
                agent,
                &ana_key,
                rpc(agent.stream(), text("stream:1")).to_string(),
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let first = events(&response.text().await.unwrap()).remove(0);
        let task = match agent.version {
            Version::V10 => first["result"]["task"].clone(),
            Version::V03 => first["result"].clone(),
        };
        let (id, context) = (
            task["id"].as_str().unwrap(),
            task["contextId"].as_str().unwrap(),
        );
        let before = w.calls(agent).await.len();

        let ids = |task: Option<&str>, context: Option<&str>| {
            let mut message = text("hi");
            if let Some(task) = task {
                message["message"]["taskId"] = json!(task);
            }
            if let Some(context) = context {
                message["message"]["contextId"] = json!(context);
            }
            rpc(agent.send(), message)
        };
        let attempts = [
            rpc(agent.get(), json!({ "id": id })),
            rpc(
                agent.method("CancelTask", "tasks/cancel"),
                json!({ "id": id }),
            ),
            rpc(
                agent.method("SubscribeToTask", "tasks/resubscribe"),
                json!({ "id": id }),
            ),
            ids(Some(id), None),
            ids(None, Some(context)),
            rpc(agent.get(), json!({ "id": "a-task-nobody-made" })),
        ];
        for attempt in &attempts {
            let (s, answer) = w.post(agent, &ben_key, attempt).await;
            assert_eq!(s, StatusCode::NOT_FOUND, "{attempt}: {answer}");
            assert_eq!(answer["error"]["code"], -32001, "{answer}");
            assert_eq!(answer["id"], 1, "{answer}");
        }
        // Nothing of Ben's reached the agent, and Ana still has her task.
        assert_eq!(w.calls(agent).await.len(), before);
        let (s, mine) = w
            .post(agent, &ana_key, &rpc(agent.get(), json!({ "id": id })))
            .await;
        assert_eq!(s, StatusCode::OK, "{mine}");
        assert_eq!(mine["result"]["id"], id);
    }
}

// --- The agents as tools of Sekisho's own MCP server ---

const PROTOCOL: &str = "2025-11-25";
/// What the client says it is, and the trace its calls are part of.
const CLIENT: &str = "e2e-client/1";
const TRACE: &str = "4bf92f3577b34da6a3ce929d0e0e4736";

/// A session on `env`'s MCP endpoint with a key, calling Sekisho's tools.
struct Tools {
    env: String,
    key: String,
    session: Option<String>,
}

/// The answer to request `id` in a JSON body or an event stream.
async fn mcp_answer(mut response: reqwest::Response, id: i64) -> Value {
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
        for message in events(&seen) {
            if message["id"] == id {
                return message;
            }
        }
    }
    Value::String(seen)
}

impl Tools {
    async fn start(env: &str, key: &str) -> Self {
        let mut tools = Self {
            env: env.to_owned(),
            key: key.to_owned(),
            session: None,
        };
        let params = json!({
            "protocolVersion": PROTOCOL, "capabilities": {},
            "clientInfo": { "name": "e2e", "version": "1" }
        });
        // A new key and a config change take a moment to reach the hooks.
        let start = Instant::now();
        loop {
            let (status, session, body) = tools.post("initialize", params.clone(), 1).await;
            if status == StatusCode::OK {
                tools.session = session;
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "never started: {status} {body}"
            );
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        tools.post("notifications/initialized", json!({}), 0).await;
        tools
    }

    async fn post(
        &self,
        method: &str,
        params: Value,
        id: i64,
    ) -> (StatusCode, Option<String>, Value) {
        let mut message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        if id > 0 {
            message["id"] = id.into();
        }
        let mut request = http()
            .post(format!("{GATEWAY}/env/{}/mcp", self.env))
            .bearer_auth(&self.key)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", PROTOCOL)
            .header("mcp-method", method)
            .header("user-agent", CLIENT)
            .header("traceparent", format!("00-{TRACE}-00f067aa0ba902b7-01"))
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
        (status, session, body)
    }

    /// The tool names, sorted, once the gateway serves `expected` of them.
    async fn listed(&self, expected: &[&str]) -> Vec<String> {
        let start = Instant::now();
        loop {
            let (status, _, body) = self.post("tools/list", json!({}), 2).await;
            let mut names: Vec<String> = body["result"]["tools"]
                .as_array()
                .map(|l| {
                    l.iter()
                        .map(|t| t["name"].as_str().unwrap().to_owned())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            if status == StatusCode::OK && names == expected {
                return names;
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "never listed {expected:?}: {status} {names:?} {body}"
            );
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }

    /// A tool's result: whether it is an error, and what it says.
    async fn call(&self, tool: &str, arguments: Value) -> (bool, String) {
        let params = json!({ "name": tool, "arguments": arguments });
        let (status, _, body) = self.post("tools/call", params, 3).await;
        let result = &body["result"];
        // An answer is one or more blocks of text.
        let said: Vec<&str> = result["content"]
            .as_array()
            .map(|blocks| blocks.iter().filter_map(|b| b["text"].as_str()).collect())
            .unwrap_or_default();
        if status == StatusCode::OK && !said.is_empty() {
            (result["isError"] == true, said.join("\n"))
        } else {
            (true, format!("{status} {body}"))
        }
    }
}

/// The conversation ID a tool's answer names.
fn conversation_in(said: &str) -> String {
    said.lines()
        .find_map(|l| l.strip_prefix("conversation_id: "))
        .unwrap_or_else(|| panic!("no conversation id: {said}"))
        .trim()
        .to_owned()
}

#[tokio::test]
#[ignore]
async fn agents_are_asked_continued_and_fetched_as_tools_on_each_version() {
    let w = world(&[
        ("modern", Version::V10, false),
        ("legacy", Version::V03, false),
    ])
    .await;
    let ana = person().await;
    let (_, key) = ana.key(&w.env).await;
    let tools = Tools::start(&w.env, &key).await;
    // A key has the agents and `agent_result`, and never `connect`.
    tools
        .listed(&[
            "sekisho_agent_result",
            "sekisho_ask_legacy",
            "sekisho_ask_modern",
        ])
        .await;
    // Only Sekisho's own server is here, and it has no prompts or resources:
    // the gateway, which advertises them, answers with empty lists.
    for (method, list) in [
        ("prompts/list", "prompts"),
        ("resources/list", "resources"),
        ("resources/templates/list", "resourceTemplates"),
    ] {
        let (status, _, body) = tools.post(method, json!({}), 3).await;
        assert_eq!(status, StatusCode::OK, "{method}: {body}");
        assert_eq!(body["result"][list], json!([]), "{method}: {body}");
    }
    let (_, _, body) = tools.post("tools/list", json!({}), 2).await;
    let description = body["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "sekisho_ask_modern")
        .unwrap()["description"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(description.starts_with("Agent: "), "{description}");
    // The card's words, not the entry's.
    assert!(description.contains("An agent."), "{description}");

    for agent in &w.agents {
        let ask = format!("sekisho_ask_{}", agent.name);
        // An answer that is a message has no conversation.
        let (error, said) = tools.call(&ask, json!({ "message": "say:hello" })).await;
        assert!(!error && said.contains("hello"), "{said}");

        // An agent that wants more: a conversation to continue.
        let (error, said) = tools
            .call(&ask, json!({ "message": "needs:which file?" }))
            .await;
        assert!(!error, "{said}");
        assert!(said.contains("which file?"), "{said}");
        let conversation = conversation_in(&said);
        assert!(Uuid::parse_str(&conversation).is_ok(), "{conversation}");
        // The agent's own IDs never reach the model.
        assert!(!said.contains("task-") && !said.contains("ctx-"), "{said}");

        let (error, said) = tools
            .call(
                &ask,
                json!({ "message": "done:thanks", "conversation_id": conversation }),
            )
            .await;
        assert!(!error && said.contains("thanks"), "{said}");

        // The result is fetched by the conversation, as often as wanted.
        for _ in 0..2 {
            let (error, said) = tools
                .call(
                    "sekisho_agent_result",
                    json!({ "conversation_id": conversation }),
                )
                .await;
            assert!(!error && said.contains("thanks"), "{said}");
        }

        // The continued message went to the agent's task, not a new one.
        let calls = w.calls(agent).await;
        let continued = calls
            .iter()
            .filter(|c| {
                c["body"]
                    .as_str()
                    .is_some_and(|b| b.contains("done:thanks"))
            })
            .count();
        assert_eq!(continued, 1, "{calls:?}");
        let body = calls
            .iter()
            .find(|c| {
                c["body"]
                    .as_str()
                    .is_some_and(|b| b.contains("done:thanks"))
            })
            .unwrap()["body"]
            .as_str()
            .unwrap();
        assert!(body.contains("task-"), "continues the agent's task: {body}");
    }

    // Another person's key finds nothing of Ana's, and the words for a
    // conversation nobody made are the same.
    let ben = person().await;
    let (_, ben_key) = ben.key(&w.env).await;
    let theirs = Tools::start(&w.env, &ben_key).await;
    let (error, said) = tools
        .call("sekisho_ask_modern", json!({ "message": "needs:again?" }))
        .await;
    assert!(!error, "{said}");
    let conversation = conversation_in(&said);
    let (foreign_error, foreign) = theirs
        .call(
            "sekisho_agent_result",
            json!({ "conversation_id": conversation }),
        )
        .await;
    let (unknown_error, unknown) = theirs
        .call(
            "sekisho_agent_result",
            json!({ "conversation_id": Uuid::new_v4().to_string() }),
        )
        .await;
    assert!(foreign_error && unknown_error);
    assert_eq!(foreign, unknown);
}

#[tokio::test]
#[ignore]
async fn an_agent_gets_a_caller_token_from_a_tool_only_when_its_entry_says_so() {
    let w = world(&[("told", Version::V10, true), ("blind", Version::V10, false)]).await;
    let ana = person().await;
    let (key_id, key) = ana.key(&w.env).await;
    let tools = Tools::start(&w.env, &key).await;
    tools
        .listed(&[
            "sekisho_agent_result",
            "sekisho_ask_blind",
            "sekisho_ask_told",
        ])
        .await;
    for name in ["told", "blind"] {
        let (error, said) = tools
            .call(
                &format!("sekisho_ask_{name}"),
                json!({ "message": "done:ok" }),
            )
            .await;
        assert!(!error, "{said}");
    }
    let (told, blind) = (&w.agents[0], &w.agents[1]);
    let (told_calls, blind_calls) = (w.calls(told).await, w.calls(blind).await);
    assert_eq!(header(&blind_calls[0], "x-sekisho-caller"), None);
    // The model's own credentials and Sekisho's headers don't go either way.
    for call in told_calls.iter().chain(&blind_calls) {
        assert_eq!(header(call, "authorization"), None, "{call}");
    }
    let token = header(&told_calls[0], "x-sekisho-caller").expect("a caller token");
    let claims = caller_token::unverified_claims(token).unwrap();
    assert_eq!(claims["sub"], ana.id.to_string());
    assert_eq!(claims["env"], w.env);
    assert_eq!(claims["key"], key_id);
}

#[tokio::test]
#[ignore]
async fn a_request_the_a2a_route_refuses_is_refused_by_the_tool_and_never_sent() {
    let w = world(&[("closed", Version::V10, false)]).await;
    let ana = person().await;
    let (_, key) = ana.key(&w.env).await;
    let tools = Tools::start(&w.env, &key).await;
    tools
        .listed(&["sekisho_agent_result", "sekisho_ask_closed"])
        .await;
    let agent = &w.agents[0];
    let before = w.calls(agent).await.len();
    let huge = "x".repeat(sekisho_hooks::a2a::MAX_BODY + 1);
    let (error, said) = tools
        .call("sekisho_ask_closed", json!({ "message": huge }))
        .await;
    assert!(error, "{said}");
    assert_eq!(w.calls(agent).await.len(), before, "nothing was sent");
}

// --- Long agent calls as MCP tasks (task 15) ---

const NEW: &str = "2026-07-28";

/// A client of the 2026-07-28 protocol, which declares the tasks extension
/// on each request when `tasks` is set. It has no session.
struct Later {
    env: String,
    key: String,
    tasks: bool,
}

impl Later {
    async fn post(&self, method: &str, mut params: Value, id: i64) -> (StatusCode, Value) {
        let extensions = if self.tasks {
            json!({ "io.modelcontextprotocol/tasks": {} })
        } else {
            json!({})
        };
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": NEW,
            "io.modelcontextprotocol/clientInfo": { "name": "e2e", "version": "1" },
            "io.modelcontextprotocol/clientCapabilities": { "extensions": extensions },
        });
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let mut request = http()
            .post(format!("{GATEWAY}/env/{}/mcp", self.env))
            .bearer_auth(&self.key)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", NEW)
            .header("mcp-method", method)
            .json(&message);
        if let Some(name) = params["name"].as_str().or(params["taskId"].as_str()) {
            request = request.header("mcp-name", name);
        }
        let response = request.send().await.expect("the gateway answers");
        let status = response.status();
        (status, mcp_answer(response, id).await)
    }

    /// `tools/call` of `tool` with `message`, retried while the key or the
    /// environment is new to the gateway.
    async fn ask(&self, tool: &str, message: &str) -> Value {
        let params = json!({ "name": tool, "arguments": { "message": message } });
        let start = Instant::now();
        loop {
            let (status, body) = self.post("tools/call", params.clone(), 1).await;
            if status == StatusCode::OK && body["result"].is_object() {
                return body["result"].clone();
            }
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "never answered: {status} {body}"
            );
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    async fn get(&self, task: &str) -> Value {
        let (status, body) = self.post("tasks/get", json!({ "taskId": task }), 2).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }
}

/// An environment of `w`'s agents beside an MCP server that needs no
/// sign-in, so the endpoint fans out to more than Sekisho's own server.
async fn beside_another_server(w: &World) {
    let name = unique("beside");
    let item = format!(
        "- apiVersion: sekisho/v1alpha1\n  kind: MCPServer\n  name: beside\n  \
         remote:\n    url: {MOCK_INTERNAL}/mcp/open\n  sign_in: none\n"
    );
    git_commit(&name, &[("servers.yaml", &item)]).await;
    let report = add_source(&name, "catalog", &name).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    let listed: Vec<String> = w
        .agents
        .iter()
        .map(|a| format!("{}@{}", a.name, w.source))
        .collect();
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/environments/{}", w.env),
        Some(json!({
            "access_groups": [GROUP], "a2a_agents": listed,
            "mcp_servers": [format!("beside@{name}")]
        })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
}

#[tokio::test]
#[ignore]
async fn a_long_agent_call_is_a_task_for_a_client_that_declares_tasks_and_finishes() {
    let w = world(&[("slow", Version::V10, false)]).await;
    beside_another_server(&w).await;
    let ana = person().await;
    let (_, key) = ana.key(&w.env).await;
    let client = Later {
        env: w.env.clone(),
        key,
        tasks: true,
    };

    // The agent works for 13 s: the call is a task from the 10th.
    let started = Instant::now();
    let result = client
        .ask("sekisho_ask_slow", "later:13000:done:all done")
        .await;
    assert_eq!(result["resultType"], "task", "{result}");
    assert!(started.elapsed() >= Duration::from_secs(9), "{result}");
    let id = result["taskId"].as_str().unwrap().to_owned();
    // The gateway names the task for the server it came from (D107).
    let conversation = id
        .strip_prefix("sekisho+")
        .unwrap_or_else(|| panic!("{id}"));
    assert!(Uuid::parse_str(conversation).is_ok(), "{id}");
    assert_eq!(result["pollIntervalMs"], 5000, "{result}");
    assert!(result["ttlMs"].as_u64().unwrap() > 29 * 24 * 3600 * 1000);

    let said: String;
    let poll = Instant::now();
    loop {
        let done = client.get(&id).await;
        let task = &done["result"];
        match task["status"].as_str() {
            Some("working") => {}
            Some("completed") => {
                said = task["result"]["content"][0]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                break;
            }
            other => panic!("unexpected state {other:?}: {done}"),
        }
        assert!(poll.elapsed() < Duration::from_secs(30), "never finished");
        tokio::time::sleep(Duration::from_millis(1000)).await;
    }
    assert!(said.contains("all done"), "{said}");

    // A client that doesn't declare tasks is never given one.
    let plain = Later {
        tasks: false,
        env: w.env.clone(),
        key: client.key.clone(),
    };
    let result = plain
        .ask("sekisho_ask_slow", "later:12000:done:waited")
        .await;
    assert_ne!(result["resultType"], "task", "{result}");
    assert!(result.to_string().contains("waited"), "{result}");
}

#[tokio::test]
#[ignore]
async fn a_task_is_cancelled_with_the_agent_and_belongs_to_one_person() {
    let w = world(&[("slow", Version::V10, false)]).await;
    beside_another_server(&w).await;
    let ana = person().await;
    let (_, key) = ana.key(&w.env).await;
    let client = Later {
        env: w.env.clone(),
        key,
        tasks: true,
    };
    let result = client
        .ask("sekisho_ask_slow", "later:120000:done:never")
        .await;
    assert_eq!(result["resultType"], "task", "{result}");
    let id = result["taskId"].as_str().unwrap().to_owned();
    assert_eq!(client.get(&id).await["result"]["status"], "working");

    // Nothing to answer, so an update is refused.
    let (status, body) = client
        .post(
            "tasks/update",
            json!({ "taskId": id, "inputResponses": {} }),
            3,
        )
        .await;
    assert!(
        body["error"].is_object() || status != StatusCode::OK,
        "{status} {body}"
    );

    // Another person finds nothing of it.
    let ben = person().await;
    let (_, ben_key) = ben.key(&w.env).await;
    let theirs = Later {
        env: w.env.clone(),
        key: ben_key,
        tasks: true,
    };
    let mut seen = Value::Null;
    for _ in 0..60 {
        let (_, body) = theirs.post("tasks/get", json!({ "taskId": id }), 4).await;
        if body["error"].is_object() {
            seen = body;
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(
        seen["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("no such task")),
        "{seen}"
    );

    let (status, body) = client
        .post("tasks/cancel", json!({ "taskId": id }), 5)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["error"].is_null(), "{body}");
    assert_eq!(client.get(&id).await["result"]["status"], "cancelled");

    // The agent was told.
    let calls = w.calls(&w.agents[0]).await;
    assert!(
        calls.iter().any(|c| c["method"] == "CancelTask"
            || c["body"].as_str().is_some_and(|b| b.contains("CancelTask"))),
        "{calls:?}"
    );
}

// --- No oracle ---

/// Gives `w`'s environment an MCP server that needs no sign-in, so that its
/// endpoint exists, and a model: the name the mock knows the server by.
async fn add_mcp_and_model(w: &World) -> String {
    let (servers, open) = (unique("servers"), unique("open"));
    git_commit(
        &servers,
        &[(
            "servers.yaml",
            &format!(
                "- apiVersion: sekisho/v1alpha1\n  kind: MCPServer\n  name: open\n  remote:\n    \
                 url: {MOCK_INTERNAL}/mcp/{open}\n  sign_in: none\n"
            ),
        )],
    )
    .await;
    let report = add_source(&servers, "catalog", &servers).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/environments/{}", w.env),
        Some(json!({
            "access_groups": [GROUP],
            "models": [MODEL],
            "mcp_servers": [format!("open@{servers}")],
            "a2a_agents": w.agents.iter().map(|a| format!("{}@{}", a.name, w.source)).collect::<Vec<_>>()
        })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    open
}

/// What the gateway answered: the status, the headers and the body, with the
/// environment's name made a placeholder, as an answer may name the address
/// that was asked about.
#[derive(Debug, PartialEq)]
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

/// One request to `url` and what came back, with how long it took.
async fn ask(
    method: &str,
    url: &str,
    env: &str,
    credential: Option<&str>,
    origin: Option<&str>,
) -> (Answer, Duration) {
    let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
    let post = method == reqwest::Method::POST;
    let mut request = http().request(method, url);
    if post {
        request = request
            .header("content-type", "application/json")
            .body(rpc("ping", json!({})).to_string());
    }
    if let Some(token) = credential {
        request = request.bearer_auth(token);
    }
    if let Some(origin) = origin {
        request = request.header("origin", origin);
    }
    let start = Instant::now();
    let response = request.send().await.expect("the gateway answers");
    let status = response.status().as_u16();
    let mut headers: Vec<(String, String)> = response
        .headers()
        .iter()
        .filter(|(name, _)| !["date", "content-length", "x-request-id"].contains(&name.as_str()))
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                String::from_utf8_lossy(value.as_bytes()).replace(env, "<env>"),
            )
        })
        .collect();
    headers.sort();
    let body = response
        .text()
        .await
        .unwrap_or_default()
        .replace(env, "<env>");
    let took = start.elapsed();
    (
        Answer {
            status,
            headers,
            body,
        },
        took,
    )
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

/// Risks 10 and 11, D282: asking about an environment that doesn't exist gets
/// the answer an environment you may not use gets, over each method on the
/// endpoint, its metadata, an agent and its card, with each kind of
/// credential that isn't allowed there, and with a foreign `Origin`. The
/// time it takes shows no difference either.
#[tokio::test]
#[ignore]
async fn an_environment_that_does_not_exist_answers_as_one_you_may_not_use() {
    let known = world(&[("agent", Version::V10, false)]).await;
    let other = world(&[("other", Version::V10, false)]).await;

    // The known environment has an MCP server, so its endpoint exists.
    add_mcp_and_model(&known).await;

    // Credentials that are valid, but not for the known environment.
    let ana = person().await;
    let (_, known_key) = ana.key(&known.env).await;
    let (_, other_key) = ana.key(&other.env).await;
    let email = format!("{}@example.com", unique("oracle-tool"));
    let (_, password) = invite(&admin_token().await, &email, &[GROUP]).await;
    let other_tool = tool_sign_in(
        &email,
        &password,
        &format!("{GATEWAY}/env/{}/mcp", other.env),
    )
    .await
    .access;
    let outsider = format!("{}@example.com", unique("oracle-outsider"));
    let (_, outsider_password) = invite(&admin_token().await, &outsider, &[]).await;
    let outsider_token = sign_in(&outsider, &outsider_password).await.access;
    known.ready(&known.agents[0], &known_key).await;
    let start = Instant::now();
    while ask(
        "POST",
        &format!("{GATEWAY}/env/{}/mcp", known.env),
        &known.env,
        Some(&known_key),
        None,
    )
    .await
    .0
    .status
        == 404
    {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the endpoint never came"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    let nowhere = unique("nowhere");
    let credentials: [(&str, Option<&str>); 5] = [
        ("no credential", None),
        ("a made-up token", Some("sek_nope_nope")),
        ("another environment's key", Some(&other_key)),
        ("another environment's tool token", Some(&other_tool)),
        (
            "a Sekisho token of someone with no access",
            Some(&outsider_token),
        ),
    ];
    let targets = [
        ("the endpoint", "/env/{env}/mcp"),
        (
            "its metadata",
            "/.well-known/oauth-protected-resource/env/{env}/mcp",
        ),
        ("an agent", "/env/{env}/a2a/agent"),
        (
            "its card",
            "/env/{env}/a2a/agent/.well-known/agent-card.json",
        ),
    ];
    let mut different = Vec::new();
    let mut answers = 0;
    for (target, path) in targets {
        for method in ["GET", "POST", "DELETE", "OPTIONS"] {
            for (who, credential) in credentials {
                for origin in [None, Some("https://elsewhere.example")] {
                    let (here, _) = ask(
                        method,
                        &format!("{GATEWAY}{}", path.replace("{env}", &known.env)),
                        &known.env,
                        credential,
                        origin,
                    )
                    .await;
                    let (there, _) = ask(
                        method,
                        &format!("{GATEWAY}{}", path.replace("{env}", &nowhere)),
                        &nowhere,
                        credential,
                        origin,
                    )
                    .await;
                    answers += 1;
                    if here != there {
                        different.push(format!(
                            "{method} {target} with {who}{}:\n  known:   {here:?}\n  unknown: {there:?}",
                            if origin.is_some() { " and a foreign Origin" } else { "" }
                        ));
                    }
                }
            }
        }
    }
    println!(
        "{answers} pairs of answers compared, {} differ",
        different.len()
    );
    assert!(
        different.is_empty(),
        "the answer tells an environment that exists from one that doesn't:\n{}",
        different.join("\n")
    );

    // How long it takes: 50 requests each, taking turns, with a credential
    // that gets as far as Sekisho's check.
    for (target, path) in targets {
        let (mut here, mut there) = (Vec::new(), Vec::new());
        for _ in 0..50 {
            let (_, t) = ask(
                "GET",
                &format!("{GATEWAY}{}", path.replace("{env}", &known.env)),
                &known.env,
                Some(&other_key),
                None,
            )
            .await;
            here.push(t);
            let (_, t) = ask(
                "GET",
                &format!("{GATEWAY}{}", path.replace("{env}", &nowhere)),
                &nowhere,
                Some(&other_key),
                None,
            )
            .await;
            there.push(t);
        }
        let (a, b) = (median(here), median(there));
        println!(
            "{target}: median {a:?} for the environment that exists, {b:?} for the one that doesn't"
        );
        let (low, high) = (a.min(b), a.max(b));
        assert!(
            high - low <= Duration::from_millis(3).max(low.mul_f64(0.3)),
            "{target}: a clear difference in time, {a:?} against {b:?}"
        );
    }
}

// --- A token for one MCP endpoint ---

/// A request on an MCP endpoint: the status, the session it names, the body.
async fn mcp_request(
    env: &str,
    token: &str,
    session: Option<&str>,
    method: &str,
    params: Value,
    id: i64,
) -> (StatusCode, Option<String>, String) {
    let mut message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
    if id > 0 {
        message["id"] = id.into();
    }
    let mut request = http()
        .post(format!("{GATEWAY}/env/{env}/mcp"))
        .bearer_auth(token)
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-11-25")
        .header("mcp-method", method)
        .json(&message);
    if let Some(session) = session {
        request = request.header("mcp-session-id", session);
    }
    let response = request.send().await.expect("the gateway answers");
    let status = response.status();
    let session = response
        .headers()
        .get("mcp-session-id")
        .map(|v| v.to_str().unwrap().to_owned());
    (status, session, response.text().await.unwrap_or_default())
}

/// What a client does first on `env`'s endpoint with `token`: `initialize`,
/// then `tools/list`. The status of the first answer that wasn't a success.
async fn use_endpoint(env: &str, token: &str) -> Result<String, StatusCode> {
    let init = json!({
        "protocolVersion": "2025-11-25", "capabilities": {},
        "clientInfo": { "name": "e2e", "version": "1" }
    });
    let (status, session, _) = mcp_request(env, token, None, "initialize", init, 1).await;
    let (StatusCode::OK, Some(session)) = (status, session) else {
        return Err(status);
    };
    mcp_request(
        env,
        token,
        Some(&session),
        "notifications/initialized",
        json!({}),
        0,
    )
    .await;
    let (status, _, body) =
        mcp_request(env, token, Some(&session), "tools/list", json!({}), 2).await;
    if status == StatusCode::OK {
        Ok(body)
    } else {
        Err(status)
    }
}

/// The CLI's token shown to the token exchange for `resource`'s endpoint.
async fn exchange(subject: &str, resource: &str) -> reqwest::Response {
    http()
        .post(format!("{ADMIN}/oauth/token"))
        .form(&[
            (
                "grant_type",
                "urn:ietf:params:oauth:grant-type:token-exchange",
            ),
            ("client_id", "sekisho-cli"),
            ("subject_token", subject),
            (
                "subject_token_type",
                "urn:ietf:params:oauth:token-type:access_token",
            ),
            (
                "requested_token_type",
                "urn:ietf:params:oauth:token-type:access_token",
            ),
            ("resource", resource),
        ])
        .send()
        .await
        .unwrap()
}

async fn mock_server_requests(name: &str) -> Vec<Value> {
    http()
        .get(format!("{MOCK}/mcp-requests/{name}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// Risk 1, and the MCP authorization rules: the token a coding tool gets for
/// an endpoint, and the one the CLI's token is exchanged for, work at that
/// endpoint and nowhere else, so a leaked one can't use Sekisho's API, a
/// model, an agent or another environment. The CLI's own token is refused on
/// the endpoint.
#[tokio::test]
#[ignore]
async fn a_leaked_mcp_token_opens_only_its_own_endpoint() {
    let (here, there) = (
        world(&[("agent", Version::V10, false)]).await,
        world(&[("other", Version::V10, false)]).await,
    );
    let (open_here, open_there) = (
        add_mcp_and_model(&here).await,
        add_mcp_and_model(&there).await,
    );
    let email = format!("{}@example.com", unique("leak"));
    let (_, password) = invite(&admin_token().await, &email, &[GROUP]).await;
    let cli = sign_in(&email, &password).await.access;
    let resource = |env: &str| format!("{GATEWAY}/env/{env}/mcp");
    let tool = tool_sign_in(&email, &password, &resource(&here.env))
        .await
        .access;
    let swapped = exchange(&cli, &resource(&here.env)).await;
    assert_eq!(swapped.status(), StatusCode::OK);
    let swapped: Value = swapped.json().await.unwrap();
    let exchanged = swapped["access_token"].as_str().unwrap().to_owned();

    // A key that works everywhere its environment does, to see each route is up.
    let (s, key) = by(
        &cli,
        "POST",
        "/api/v1/me/keys",
        Some(json!({ "environment": here.env, "name": unique("key"), "expires_at": in_a_month() })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{key}");
    let key = key["token"].as_str().unwrap().to_owned();
    let agent = &here.agents[0];
    here.ready(agent, &key).await;
    let start = Instant::now();
    let tools = loop {
        match use_endpoint(&here.env, &tool).await {
            Ok(tools) => break tools,
            Err(status) => assert!(
                start.elapsed() < Duration::from_secs(30),
                "the endpoint never came: {status}"
            ),
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    assert!(tools.contains("open_"), "{tools}");
    assert_eq!(chat(&here.env, &key, 1).await.0, StatusCode::OK);

    for (what, token) in [
        ("a coding tool's token", &tool),
        ("the CLI's token, exchanged", &exchanged),
    ] {
        let tools = use_endpoint(&here.env, token)
            .await
            .unwrap_or_else(|s| panic!("{what} doesn't work on its own endpoint: {s}"));
        assert!(tools.contains("open_"), "{what}: {tools}");

        // Another environment, one this person may use.
        assert_eq!(
            use_endpoint(&there.env, token).await.unwrap_err(),
            StatusCode::UNAUTHORIZED,
            "{what} on another environment's endpoint"
        );
        // Sekisho's API.
        let (s, body) = by(token, "GET", "/api/v1/me", None).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{what} on the API: {body}");
        // A model, in its own environment and another.
        for env in [&here.env, &there.env] {
            let (s, body) = chat(env, token, 1).await;
            assert_eq!(s, StatusCode::UNAUTHORIZED, "{what} on a model: {body}");
        }
        // An agent and its card.
        for (env, w) in [(&here.env, &here), (&there.env, &there)] {
            let agent = &w.agents[0];
            assert_eq!(w.card(agent, token).await.0, StatusCode::UNAUTHORIZED);
            let (s, body) = w
                .post(agent, token, &rpc("GetTask", json!({"id": "t"})))
                .await;
            assert_eq!(
                s,
                StatusCode::UNAUTHORIZED,
                "{what} on {env}'s agent: {body}"
            );
        }
        // As the token to be exchanged.
        let again = exchange(token, &resource(&there.env)).await;
        assert_eq!(again.status(), StatusCode::BAD_REQUEST, "{what} exchanged");
    }

    // The CLI's own token is not one for an endpoint.
    assert_eq!(
        use_endpoint(&here.env, &cli).await.unwrap_err(),
        StatusCode::UNAUTHORIZED
    );

    // A person who may not use an environment is refused an exchange for it as
    // for one that doesn't exist.
    let outsider = format!("{}@example.com", unique("leak-outsider"));
    let (_, outsider_password) = invite(&admin_token().await, &outsider, &[]).await;
    let outsider_cli = sign_in(&outsider, &outsider_password).await.access;
    let (a, b) = (
        exchange(&outsider_cli, &resource(&here.env)).await,
        exchange(&outsider_cli, &resource(&unique("nowhere"))).await,
    );
    let (sa, sb) = (a.status(), b.status());
    assert_eq!((sa, sb), (StatusCode::BAD_REQUEST, StatusCode::BAD_REQUEST));
    assert_eq!(a.text().await.unwrap(), b.text().await.unwrap());

    // Nothing of it reached an agent, and no server saw a Sekisho token.
    assert!(here.calls(agent).await.is_empty());
    assert!(there.calls(&there.agents[0]).await.is_empty());
    for server in [&open_here, &open_there] {
        for request in mock_server_requests(server).await {
            assert!(
                request["headers"]["authorization"].is_null(),
                "{server} was sent a token: {request}"
            );
        }
    }
    // Sekisho asks a server that needs no sign-in for its tool list itself (D339),
    // with no credential; nothing of the leaked tokens made a call to it.
    for request in mock_server_requests(&open_there).await {
        let body = request["body"].as_str().unwrap_or_default();
        assert!(
            body.is_empty()
                || body.contains("initialize")
                || body.contains("server/discover")
                || body.contains("tools/list")
                || body.contains("initialized"),
            "another environment's server was reached by more than the probe: {request}"
        );
    }
}

// --- When Sekisho's hooks can't be reached ---

/// D293: an agent and its card stay closed when the operator lets the model
/// routes' hooks fail open and Sekisho can't be reached, and the agent hears
/// nothing.
#[tokio::test]
#[ignore]
async fn an_agent_stays_closed_when_the_hooks_may_fail_open() {
    let w = world(&[("closed", Version::V10, false)]).await;
    let agent = &w.agents[0];
    let (_, key) = person().await.key(&w.env).await;
    w.ready(agent, &key).await;

    let _restore = RestoreSekisho;
    assert!(recreate_sekisho("authz,extproc"), "recreating sekisho");

    // The setting took effect on the model routes and not on A2A.
    let config = config_where_models("extProc", "failOpen").await;
    config_where_models("extAuthz", "allow").await;
    for (hook, closed) in [("extAuthz", "deny"), ("extProc", "failClosed")] {
        let modes = failure_modes(&config, hook);
        let a2a: Vec<_> = modes
            .iter()
            .filter(|(name, _)| name.starts_with("a2a."))
            .collect();
        assert!(!a2a.is_empty(), "no A2A route has {hook}");
        for (name, mode) in a2a {
            assert_eq!(mode, closed, "{name}'s {hook}");
        }
    }

    // With Sekisho there, the agent answers, and the card is served.
    w.ready(agent, &key).await;
    let (status, answer) = w
        .post(agent, &key, &rpc(agent.send(), text("while it is up")))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    // With Sekisho gone, nothing is let through, and the agent is not called.
    let before = w.received(agent).await.len();
    assert!(stop_sekisho(), "stopping sekisho");
    tokio::time::sleep(Duration::from_secs(1)).await;
    let (card, _) = w.card(agent, &key).await;
    assert!(
        card.is_client_error() || card.is_server_error(),
        "the card was served: {card}"
    );
    let (call, answer) = w
        .post(agent, &key, &rpc(agent.send(), text("while it is down")))
        .await;
    assert!(
        call.is_client_error() || call.is_server_error(),
        "the call was let through: {call} {answer}"
    );
    let (stream, _) = w
        .post(
            agent,
            &key,
            &rpc(agent.stream(), text("a stream while it is down")),
        )
        .await;
    assert!(
        stream.is_client_error() || stream.is_server_error(),
        "the stream was let through: {stream}"
    );
    assert_eq!(
        w.received(agent).await.len(),
        before,
        "a request reached the agent"
    );

    // Back as the stack had it: closed everywhere, and working.
    assert!(recreate_sekisho(""), "restoring sekisho");
    config_where_models("extProc", "failClosed").await;
    config_where_models("extAuthz", "deny").await;
    w.ready(agent, &key).await;
}
