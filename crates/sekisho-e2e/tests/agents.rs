//! Who may call an agent that is another's address (D341), and what the
//! agent is told about who calls: through agentgateway, the A2A route and
//! Sekisho's own MCP server.

use std::time::{Duration, Instant};

use reqwest::StatusCode;
use sekisho_core::caller_token;
use sekisho_core::session_token::PublicKey;
use sekisho_e2e::*;
use serde_json::{Value, json};
use uuid::Uuid;

const PROTOCOL: &str = "2025-11-25";

fn rpc(text: &str) -> Value {
    json!({
        "jsonrpc": "2.0", "id": 1, "method": "SendMessage",
        "params": { "message": { "messageId": "m1", "role": "ROLE_USER", "parts": [{ "text": text }] } }
    })
}

/// A catalog source with the A2A agents `echo` (which doesn't ask for the
/// caller token itself) and `plain` (which does), and an environment that
/// lists both and the mock model.
struct World {
    source: String,
    env: String,
    /// The mock's name for each agent, and its URL.
    echo: (String, String),
    plain: (String, String),
}

async fn world() -> World {
    seed().await;
    let source = unique("calls");
    let mut files = Vec::new();
    let mut made = Vec::new();
    for (name, told) in [("echo", false), ("plain", true)] {
        let mock = unique(name);
        let url = format!("{MOCK_INTERNAL}/a2a/{mock}");
        set_card(&mock, agent_card(&url)).await;
        files.push((
            format!("{name}.yaml"),
            format!(
                "apiVersion: sekisho/v1alpha1\nkind: A2AAgent\nname: {name}\n\
                 description: The {name} agent.\nurl: {url}\ncaller_identity: {told}\n"
            ),
        ));
        made.push((mock, url));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    git_commit(&source, &files).await;
    let report = add_source(&source, "catalog", &source).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    let env = unique("calls");
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/environments/{env}"),
        Some(json!({
            "models": [MODEL], "access_groups": [GROUP],
            "a2a_agents": [format!("echo@{source}"), format!("plain@{source}")]
        })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let plain = made.pop().unwrap();
    let echo = made.pop().unwrap();
    World {
        source,
        env,
        echo,
        plain,
    }
}

impl World {
    fn route(&self, agent: &str) -> String {
        format!("{GATEWAY}/env/{}/a2a/{agent}", self.env)
    }

    async fn post(&self, agent: &str, token: &str) -> (StatusCode, Value, String) {
        let response = http()
            .post(self.route(agent))
            .bearer_auth(token)
            .header("content-type", "application/json")
            .body(rpc("hello").to_string())
            .send()
            .await
            .unwrap();
        let status = response.status();
        let content_type = response
            .headers()
            .get("content-type")
            .map(|v| v.to_str().unwrap().to_owned())
            .unwrap_or_default();
        let text = response.text().await.unwrap();
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::Null),
            content_type,
        )
    }

    async fn card(&self, agent: &str, token: &str) -> (StatusCode, String) {
        let response = http()
            .get(format!("{}/.well-known/agent-card.json", self.route(agent)))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        (response.status(), response.text().await.unwrap())
    }

    /// What reached the agent's mock, calls only.
    async fn calls(&self, mock: &str) -> Vec<Value> {
        let mut all: Vec<Value> = http()
            .get(format!("{MOCK}/a2a-requests/{mock}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        all.retain(|e| e["method"].is_string());
        all
    }
}

struct Person {
    id: Uuid,
    api: String,
}

async fn person(prefix: &str) -> Person {
    let email = format!("{}@example.com", unique(prefix));
    let (id, password) = invite(&admin_token().await, &email, &[GROUP]).await;
    let api = sign_in(&email, &password).await.access;
    Person { id, api }
}

impl Person {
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

/// Sekisho's MCP endpoint for one environment, called with one token.
struct Tools {
    env: String,
    key: String,
    session: Option<String>,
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
    async fn listed(&self, expected: &[&str]) {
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
                return;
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

async fn keys_of_sekisho() -> Vec<PublicKey> {
    let jwks: Value = http()
        .get(format!("{ADMIN}/oauth/jwks"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    jwks["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| PublicKey::from_jwk(k).expect("a JWK Sekisho signs with"))
        .collect()
}

/// Waits until `check` is true, up to 30 s.
async fn until<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let start = Instant::now();
    while !check().await {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "never happened: {what}"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

#[tokio::test]
#[ignore]
async fn only_those_who_hold_call_can_call_an_agent_that_is_anothers_address() {
    let w = world().await;
    let admin_api = admin_token().await;
    let ana = person("calls-ana").await;
    let ben = person("calls-ben").await;
    let (_, ana_key) = ana.key(&w.env).await;
    let (ben_key_id, ben_key) = ben.key(&w.env).await;

    // A Sekisho agent whose address is `echo`, in the group every test
    // environment admits, and a key of its own.
    let name = unique("forecaster");
    let (s, made) = admin("POST", "/api/v1/agents", Some(json!({ "name": name }))).await;
    assert_eq!(s, StatusCode::CREATED, "{made}");
    let agent_id: Uuid = made["id"].as_str().unwrap().parse().unwrap();
    join(&admin_api, GROUP, agent_id).await;
    let (s, linked) = admin(
        "PATCH",
        &format!("/api/v1/agents/{name}"),
        Some(json!({ "entry": format!("a2a-agents/{}/echo", w.source) })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{linked}");
    let (s, bot_key) = admin(
        "POST",
        &format!("/api/v1/agents/{name}/keys"),
        Some(json!({ "environment": w.env, "name": unique("bot") })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{bot_key}");
    let bot_key_id = bot_key["id"].as_str().unwrap().to_owned();
    let bot = bot_key["token"].as_str().unwrap().to_owned();

    // The agent nobody's address needs no Call, and is the control: what a
    // caller without Call gets for `echo` must be what it gets for an agent
    // that isn't there.
    until("the route lists plain", || async {
        w.post("plain", &ana_key).await.0 == StatusCode::OK
    })
    .await;
    for (who, token) in [("ana", &ana_key), ("ben", &ben_key), ("the agent", &bot)] {
        let (status, body, content_type) = w.post("echo", token).await;
        let (nobody_status, nobody_body, nobody_type) = w.post("nobody", token).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{who}: {body}");
        assert_eq!(status, nobody_status, "{who}");
        assert_eq!(body, nobody_body, "{who}");
        assert_eq!(content_type, nobody_type, "{who}");
        let (status, card) = w.card("echo", token).await;
        let (nobody_status, nobody_card) = w.card("nobody", token).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{who}: {card}");
        assert_eq!((status, card), (nobody_status, nobody_card), "{who}");
    }
    assert!(w.calls(&w.echo.0).await.is_empty(), "nothing reached echo");
    // An agent's key starts read-only (D339): it calls no A2A agent, not even
    // one nobody's address, until the entry's owner approves `*` for it. Until
    // then it gets the answer for an agent that isn't there, and no ask tool.
    let before = w.calls(&w.plain.0).await.len();
    let (status, body, content_type) = w.post("plain", &bot).await;
    let (nobody_status, nobody_body, nobody_type) = w.post("nobody", &bot).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(
        (status, body, content_type),
        (nobody_status, nobody_body, nobody_type)
    );
    assert_eq!(
        w.calls(&w.plain.0).await.len(),
        before,
        "nothing reached plain"
    );
    Tools::start(&w.env, &bot).await.listed(&[]).await;
    let entry = format!("a2a-agents/{}/plain", w.source);
    let (s, asked) = admin(
        "POST",
        &format!("/api/v1/agents/{name}/grants"),
        Some(json!({ "entry": entry, "tools": ["*"] })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{asked}");
    assert_eq!(w.post("plain", &bot).await.0, StatusCode::NOT_FOUND);
    let (s, approved) = admin(
        "POST",
        &format!("/api/v1/grants/{name}/{entry}/*/approve"),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{approved}");
    // The agent nobody's address is called by an agent's key, and told that
    // the caller is an agent: its kind, and the agent's own ID.
    until("the agent calls plain with the token", || async {
        w.post("plain", &bot).await.0 == StatusCode::OK
            && w.calls(&w.plain.0)
                .await
                .last()
                .is_some_and(|c| c["headers"]["x-sekisho-caller"].is_string())
    })
    .await;
    let last = w.calls(&w.plain.0).await.pop().unwrap();
    let token = last["headers"]["x-sekisho-caller"].as_str().unwrap();
    let jwks = keys_of_sekisho().await;
    let claims = caller_token::verify(
        token,
        |kid| jwks.iter().find(|k| k.kid == kid).cloned(),
        ADMIN,
        &w.plain.1,
        time::OffsetDateTime::now_utc(),
    )
    .unwrap_or_else(|e| panic!("the token doesn't verify: {e:?}"));
    assert_eq!(claims.kind, caller_token::CallerKind::Agent);
    assert_eq!(claims.sub, agent_id.to_string());
    assert_eq!(claims.key.as_deref(), Some(bot_key_id.as_str()));
    assert!(claims.act.is_none());

    // No `ask_echo` tool either, and the same answer as for an agent that
    // isn't there.
    let ana_tools = Tools::start(&w.env, &ana_key).await;
    ana_tools
        .listed(&["sekisho_agent_result", "sekisho_ask_plain"])
        .await;
    let hidden = ana_tools
        .call("sekisho_ask_echo", json!({ "message": "say:hi" }))
        .await;
    let unknown = ana_tools
        .call("sekisho_ask_nobody", json!({ "message": "say:hi" }))
        .await;
    assert_eq!(hidden.0, unknown.0);
    assert_eq!(
        hidden.1.replace("echo", "nobody"),
        unknown.1.replace("echo", "nobody")
    );

    // Call to Ana alone. An agent in a group that holds it still can't.
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/agents/{name}/access/call"),
        Some(json!({ "user": ana.id })),
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/agents/{name}/access/call"),
        Some(json!({ "group": GROUP })),
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    // With the group, Ben holds Call too and the agent still doesn't.
    // The hooks open the route as soon as they see the grant. The agent was
    // linked a moment ago and the gateway's config hasn't changed since, so
    // the first call let through must carry the token without any wait.
    until("Ana's route to echo opens", || async {
        w.post("echo", &ana_key).await.0 == StatusCode::OK
    })
    .await;
    let first = w.calls(&w.echo.0).await;
    assert!(
        first
            .last()
            .is_some_and(|c| c["headers"]["x-sekisho-caller"].is_string()),
        "the first call after the link has no caller token: {first:?}"
    );
    let before = first.len();
    let (status, sent, _) = w.post("echo", &ben_key).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let (status, refused, _) = w.post("echo", &bot).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
    let (status, _) = w.card("echo", &bot).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let bot_tools = Tools::start(&w.env, &bot).await;
    bot_tools
        .listed(&["sekisho_agent_result", "sekisho_ask_plain"])
        .await;

    // The tool works for those who hold Call.
    ana_tools
        .listed(&[
            "sekisho_agent_result",
            "sekisho_ask_echo",
            "sekisho_ask_plain",
        ])
        .await;
    let (failed, said) = ana_tools
        .call("sekisho_ask_echo", json!({ "message": "say:hi" }))
        .await;
    assert!(!failed, "{said}");

    // The agent was told who called: the token is Sekisho's, for echo's
    // URL, and names the caller and its kind.
    let all = w.calls(&w.echo.0).await;
    let calls = all[before - 1..].to_vec();
    assert!(calls.len() >= 3, "{calls:?}");
    let jwks = keys_of_sekisho().await;
    let now = time::OffsetDateTime::now_utc();
    let mut seen = Vec::new();
    for call in &calls {
        let token = call["headers"]["x-sekisho-caller"]
            .as_str()
            .expect("a linked agent is always sent the caller token");
        let claims = caller_token::verify(
            token,
            |kid| jwks.iter().find(|k| k.kid == kid).cloned(),
            ADMIN,
            &w.echo.1,
            now,
        )
        .unwrap_or_else(|e| panic!("the token doesn't verify: {e:?}"));
        assert_eq!(claims.kind, caller_token::CallerKind::Person);
        assert_eq!(claims.env, w.env);
        let raw = caller_token::unverified_claims(token).unwrap();
        assert_eq!(raw["kind"], "person", "{raw}");
        for absent in ["email", "name", "groups"] {
            assert!(raw.get(absent).is_none(), "{absent} in {raw}");
        }
        seen.push(claims.sub);
    }
    assert!(seen.contains(&ana.id.to_string()), "{seen:?}");
    assert!(seen.contains(&ben.id.to_string()), "{seen:?}");
    // The one Ben's key made names his key.
    let by_ben = calls
        .iter()
        .find(|c| {
            let token = c["headers"]["x-sekisho-caller"].as_str().unwrap();
            caller_token::unverified_claims(token).unwrap()["sub"] == ben.id.to_string()
        })
        .unwrap();
    let raw =
        caller_token::unverified_claims(by_ben["headers"]["x-sekisho-caller"].as_str().unwrap())
            .unwrap();
    assert_eq!(raw["key"], ben_key_id);

    // Take Call away: the route closes again.
    for subject in [json!({ "user": ana.id }), json!({ "group": GROUP })] {
        let (s, body) = admin(
            "DELETE",
            &format!("/api/v1/agents/{name}/access/call"),
            Some(subject),
        )
        .await;
        assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    }
    until("Ana's route to echo closes", || async {
        w.post("echo", &ana_key).await.0 == StatusCode::NOT_FOUND
    })
    .await;
    assert_eq!(w.post("echo", &ben_key).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
#[ignore]
async fn a_linked_agents_own_key_is_charged_to_the_agent_and_a_persons_key_to_the_person() {
    let w = world().await;
    let admin_api = admin_token().await;
    let ana = person("calls-spend").await;
    let (_, ana_key) = ana.key(&w.env).await;
    let name = unique("spender");
    let (s, made) = admin("POST", "/api/v1/agents", Some(json!({ "name": name }))).await;
    assert_eq!(s, StatusCode::CREATED, "{made}");
    let agent_id: Uuid = made["id"].as_str().unwrap().parse().unwrap();
    join(&admin_api, GROUP, agent_id).await;
    let (s, linked) = admin(
        "PATCH",
        &format!("/api/v1/agents/{name}"),
        Some(json!({ "entry": format!("a2a-agents/{}/echo", w.source) })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{linked}");
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/agents/{name}/access/call"),
        Some(json!({ "user": ana.id })),
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    let (s, bot_key) = admin(
        "POST",
        &format!("/api/v1/agents/{name}/keys"),
        Some(json!({ "environment": w.env, "name": unique("bot") })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{bot_key}");
    let bot = bot_key["token"].as_str().unwrap().to_owned();
    // A budget on the agent and one on Ana, each its own.
    let (s, agent_budget) = admin(
        "POST",
        &format!("/api/v1/agents/{name}/budgets"),
        Some(json!({ "name": unique("agent"), "limit": "100", "window": "month" })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{agent_budget}");
    let agent_budget = agent_budget["id"].as_str().unwrap().to_owned();
    let (s, ana_budget) = admin(
        "POST",
        "/api/v1/budgets",
        Some(json!({
            "name": unique("ana"), "scope": "person", "person": ana.id,
            "limit": "100", "window": "month"
        })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{ana_budget}");
    let ana_budget = ana_budget["id"].as_str().unwrap().to_owned();
    wait_route(&w.env, &ana_key).await;
    wait_route(&w.env, &bot).await;

    // Spend follows the key that makes a model call. The A2A route is never
    // charged, and the mock `echo` agent makes no model call of its own, so
    // this proves attribution by key: the agent's key, the person's key.
    assert_eq!(micro_usd(&spent(&ana_budget).await), 0);
    assert_eq!(micro_usd(&spent(&agent_budget).await), 0);
    // The agent's own model call is the agent's.
    let (status, body) = chat(&w.env, &bot, 3).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let agent_spend = charged(&agent_budget).await;
    assert!(agent_spend > 0);
    assert_eq!(micro_usd(&spent(&ana_budget).await), 0, "Ana paid nothing");
    // Ana's own is Ana's.
    let (status, body) = chat(&w.env, &ana_key, 3).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ana_spend = charged(&ana_budget).await;
    assert!(ana_spend > 0);
    assert_eq!(
        micro_usd(&spent(&agent_budget).await),
        agent_spend,
        "the agent paid nothing for Ana's call"
    );
}
