//! Acceptance for plan 5b (agents and narrower keys) through agentgateway:
//! only the rows that no earlier task's end-to-end test proves. Each test
//! names its design section and decision; the others are named in the
//! comments, with the test that proves them.
//!
//! - 9.1 / D327: tokens are ES384 and `jwks_publishes_an_ec_p384_key`
//!   (people.rs) checks the JWKS. Here: forged tokens never pass the gateway
//!   or the API. A token signed with EdDSA before the switch keeps working
//!   (`a_session_started_before_the_switch_keeps_working`, sekisho-auth): a
//!   fresh stack has no EdDSA key, so it can't be shown through the gateway.
//! - D331: `the_gateway_offers_the_hybrid_key_exchange_first` (hosts.rs).
//! - 9.14 / D300: `only_those_who_hold_call_can_call_an_agent_that_is_anothers_address`
//!   and `a_linked_agents_own_key_is_charged_to_the_agent_and_a_persons_key_to_the_person`
//!   (agents.rs).
//! - D306, D339, D340: `an_agent_key_lists_only_read_only_tools_and_gets_more_only_by_an_owners_approval`
//!   and `a_tool_that_once_said_it_changes_things_never_rejoins_the_default`
//!   (agent_readonly.rs).
//! - D342: `a_run_holder_works_as_the_agent_and_loses_it_with_run_or_the_session`
//!   (act_as.rs); here the other paths.
//!
//! Ignored by default; run with the stack up:
//!   cargo test -p sekisho-e2e --test agents_acceptance -- --ignored --test-threads=1

use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::StatusCode;
use sekisho_core::session_token::{PublicKey, SessionClaims, SigningAlgorithm, SigningKey, issue};
use sekisho_e2e::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const OLD: &str = "2025-11-25";
/// The mock servers as agentgateway and Sekisho reach them.
const UPSTREAM: &str = "mock-model:8000";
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
        let body = if id > 0 && status == StatusCode::OK {
            mcp_answer(response, id).await
        } else if id > 0 {
            response.json().await.unwrap_or(Value::Null)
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

/// A session once `tools/list` gives exactly `tools` (probes, grants and
/// config changes reach the gateway after a moment).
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
        assert!(
            start.elapsed() < Duration::from_secs(75),
            "{env} never had {tools:?}: {seen}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Refused as a tool that isn't listed (-32602).
fn unknown_tool(reply: &(StatusCode, Value)) -> bool {
    reply.1["error"]["code"].as_i64() == Some(-32602)
}

/// Not routed at all, or unknown: what a tool of a server outside the key's
/// reach gets (-32603 or -32602).
fn unreachable_tool(reply: &(StatusCode, Value)) -> bool {
    matches!(reply.1["error"]["code"].as_i64(), Some(-32602 | -32603))
}

// --- People, servers and calls ---

struct Person {
    id: Uuid,
    tokens: Tokens,
}

async fn person(prefix: &str, groups: &[&str]) -> Person {
    let email = format!("{}@example.com", unique(prefix));
    let (id, password) = invite(&admin_token().await, &email, groups).await;
    let tokens = sign_in(&email, &password).await;
    Person { id, tokens }
}

/// A server entry in Sekisho's format, at the mock's `path` (`annotated`
/// makes `echo` and `whoami` read-only).
fn item(name: &str, path: &str) -> String {
    format!(
        "- apiVersion: sekisho/v1alpha1\n  kind: MCPServer\n  name: {name}\n  \
         remote:\n    url: http://{UPSTREAM}/mcp/{path}\n  sign_in: none\n"
    )
}

async fn source(items: &[String]) -> String {
    seed().await;
    let name = unique("acc");
    git_commit(&name, &[("servers.yaml", &items.concat())]).await;
    let report = add_source(&name, "catalog", &name).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    name
}

/// Every request that reached the mock server at `path`, as text.
async fn upstream(path: &str) -> String {
    let log: Vec<Value> = http()
        .get(format!("{MOCK}/mcp-requests/{path}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    Value::Array(log).to_string()
}

/// Calls of `tool` that reached the mock server at `path`.
async fn reached(path: &str, tool: &str) -> usize {
    upstream(path)
        .await
        .matches(&format!("\\\"name\\\":\\\"{tool}\\\""))
        .count()
}

/// Calls `env`'s model route until it answers `token` with `status`, within
/// `within`: a change the hooks learn of from a notification.
async fn until(env: &str, token: &str, status: StatusCode, within: Duration) -> Value {
    let start = Instant::now();
    loop {
        let (now, body) = chat(env, token, 1).await;
        if now == status {
            return body;
        }
        assert!(
            start.elapsed() < within,
            "{env} still answers {now}: {body}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

// --- 9.1 / D327: tokens that aren't Sekisho's ---

fn b64(value: &Value) -> String {
    URL_SAFE_NO_PAD.encode(value.to_string())
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> Vec<u8> {
    let mut key = if key.len() > 64 {
        Sha256::digest(key).to_vec()
    } else {
        key.to_vec()
    };
    key.resize(64, 0);
    let mut inner = Sha256::new();
    inner.update(key.iter().map(|b| b ^ 0x36).collect::<Vec<_>>());
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(key.iter().map(|b| b ^ 0x5c).collect::<Vec<_>>());
    outer.update(inner.finalize());
    outer.finalize().to_vec()
}

/// Section 9.1, D327: a token Sekisho didn't sign, or signed another way
/// than the key's algorithm, is refused at the gateway and at the API, even
/// with a real key's `kid` and a real token's claims. The real one verifies
/// with the key the JWKS publishes, which the discovery document names.
#[tokio::test]
#[ignore]
async fn s9_1_d327_tokens_are_es384_and_a_forged_one_never_passes() {
    let ana = person("forge", &[GROUP]).await;
    let (env, _, _) = fresh_env("forge").await;
    let real = ana.tokens.access.clone();
    let parts: Vec<&str> = real.split('.').collect();
    let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).unwrap()).unwrap();
    let payload: Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
    assert_eq!(header["alg"], "ES384", "{header}");
    let kid = header["kid"].as_str().unwrap().to_owned();

    // The JWKS the discovery document names has the key, and it verifies the
    // token.
    let metadata: Value = http()
        .get(format!("{ADMIN}/.well-known/oauth-authorization-server"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let jwks: Value = http()
        .get(metadata["jwks_uri"].as_str().unwrap())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let published: Vec<PublicKey> = jwks["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| PublicKey::from_jwk(k).expect("a usable JWK"))
        .collect();
    let public = published.iter().find(|k| k.kid == kid).expect("its key");
    assert_eq!(public.alg, SigningAlgorithm::Es384);
    sekisho_core::session_token::verify(
        &real,
        |k| published.iter().find(|p| p.kid == k).cloned(),
        ADMIN,
        time::OffsetDateTime::now_utc(),
    )
    .expect("the real token verifies");

    // The real token is accepted at both.
    wait_route(&env, &real).await;
    assert_eq!(chat(&env, &real, 1).await.0, StatusCode::OK);
    assert_eq!(by(&real, "GET", "/api/v1/me", None).await.0, StatusCode::OK);

    // Forgeries: the real claims and the real `kid`.
    let claims: SessionClaims = serde_json::from_value(payload.clone()).unwrap();
    let secret = jwks["keys"][0]["x"].as_str().unwrap().to_owned();
    let signing_input = |alg: &str| {
        format!(
            "{}.{}",
            b64(&json!({ "alg": alg, "typ": "JWT", "kid": kid })),
            b64(&payload)
        )
    };
    let hs256 = {
        let input = signing_input("HS256");
        let mac = hmac_sha256(secret.as_bytes(), input.as_bytes());
        format!("{input}.{}", URL_SAFE_NO_PAD.encode(mac))
    };
    let attacker = |alg: SigningAlgorithm| {
        let made = SigningKey::generate_with(alg);
        let forged = SigningKey::from_private(kid.clone(), alg, &made.private_bytes()).unwrap();
        issue(&forged, &claims)
    };
    // The real token with its claims changed and the signature kept.
    let tampered = {
        let mut changed = payload.clone();
        changed["exp"] = json!(payload["exp"].as_i64().unwrap() + 3600);
        format!("{}.{}.{}", parts[0], b64(&changed), parts[2])
    };
    let forgeries = [
        ("alg none", format!("{}.", signing_input("none"))),
        ("HS256 keyed with the public key", hs256),
        (
            "ES384 signed by someone else",
            attacker(SigningAlgorithm::Es384),
        ),
        (
            "EdDSA under an ES384 key's kid",
            attacker(SigningAlgorithm::EdDsa),
        ),
        ("claims changed, signature kept", tampered),
    ];
    for (what, token) in forgeries {
        let (status, body) = chat(&env, &token, 1).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{what} at the gateway: {body}"
        );
        let (status, body) = by(&token, "GET", "/api/v1/me", None).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{what} at the API: {body}"
        );
    }
    // The real one still works after all of that.
    assert_eq!(chat(&env, &real, 1).await.0, StatusCode::OK);
}

// --- 9.14: an agent's whole life ---

/// Section 9.14 (D334, D335, D336): an admin makes an agent and gives a
/// group Run; a person in the group makes a key, and the agent calls a model
/// and a read-only tool with it. The person leaves the group and the key
/// stops within 5 s; back in it, it works. Offboarded, the key is revoked
/// for good, and the answer names who is left to run the agent.
#[tokio::test]
#[ignore]
async fn s9_14_d334_d336_a_group_gives_run_the_key_follows_it_and_offboarding_revokes_it() {
    let admin_access = admin_token().await;
    // `annotated` makes `echo` and `whoami` read-only.
    let mock = unique("srv");
    let source = source(&[item("alpha", &format!("{mock}/annotated"))]).await;
    let env = unique("life");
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

    // The agent: in the group the environment admits.
    let agent = unique("worker");
    let (s, made) = admin("POST", "/api/v1/agents", Some(json!({ "name": agent }))).await;
    assert_eq!(s, StatusCode::CREATED, "{made}");
    let agent_id: Uuid = made["id"].as_str().unwrap().parse().unwrap();
    join(&admin_access, GROUP, agent_id).await;

    // Ana runs it through a group; Bea directly.
    let runners = unique("runners");
    let ana = person("life-ana", &[GROUP]).await;
    let bea = person("life-bea", &[GROUP]).await;
    join(&admin_access, &runners, ana.id).await;
    for subject in [json!({ "group": runners }), json!({ "user": bea.id })] {
        let (s, body) = admin(
            "PUT",
            &format!("/api/v1/agents/{agent}/access/run"),
            Some(subject),
        )
        .await;
        assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    }
    // A person who holds nothing on it gets no key and is told nothing.
    let stranger = person("life-stranger", &[GROUP]).await;
    let (s, body) = by(
        &stranger.tokens.access,
        "POST",
        &format!("/api/v1/agents/{agent}/keys"),
        Some(json!({ "environment": env, "name": unique("nope") })),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{body}");

    // Ana makes the key, with the token of her session.
    let (s, key) = by(
        &ana.tokens.access,
        "POST",
        &format!("/api/v1/agents/{agent}/keys"),
        Some(json!({ "environment": env, "name": unique("bot") })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{key}");
    let key_id = key["id"].as_str().unwrap().to_owned();
    let token = key["token"].as_str().unwrap().to_owned();
    assert!(token.starts_with("sek_"), "{key}");

    // The agent calls a model, and the read-only tools only.
    wait_route(&env, &token).await;
    assert_eq!(chat(&env, &token, 1).await.0, StatusCode::OK);
    let mcp = session_with(&env, &token, &["alpha_echo", "alpha_whoami"]).await;
    assert!(!unknown_tool(&mcp.call("alpha_echo").await));
    assert!(unknown_tool(&mcp.call("alpha_wipe").await));
    assert_eq!(reached(&mock, "wipe").await, 0);
    assert!(reached(&mock, "echo").await >= 1);

    // Ana leaves the group: her key stops within 5 s, on every route, and is
    // listed as invalid, not revoked.
    leave(&admin_access, &runners, ana.id).await;
    let five = Duration::from_secs(5);
    let body = until(&env, &token, StatusCode::FORBIDDEN, five).await;
    assert_eq!(body["reason"], "invalid", "{body}");
    let (s, _, _) = Mcp::new(&env, &token)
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
    let (s, listed) = by(
        &bea.tokens.access,
        "GET",
        &format!("/api/v1/agents/{agent}/keys"),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{listed}");
    let mine = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["id"] == json!(key_id))
        .unwrap_or_else(|| panic!("no key {key_id} in {listed}"));
    assert_eq!(mine["state"], "invalid", "{mine}");

    // Back in the group, the same key works.
    join(&admin_access, &runners, ana.id).await;
    until(&env, &token, StatusCode::OK, five).await;

    // Offboarded, the key is revoked, and the answer names who else runs the
    // agent.
    let (s, done) = admin(
        "POST",
        &format!("/api/v1/users/{}/offboard", ana.id),
        Some(json!({})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{done}");
    assert_eq!(
        done["revoked_agent_keys"],
        json!([{ "key": key_id, "agent": agent }]),
        "{done}"
    );
    let cover = done["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["agent"] == json!(agent))
        .unwrap_or_else(|| panic!("the agent isn't named: {done}"));
    let run = cover["run"].as_array().unwrap();
    assert!(run.contains(&json!({ "user": bea.id })), "{cover}");
    assert_eq!(cover["admins_only"], false, "{cover}");
    let body = until(&env, &token, StatusCode::FORBIDDEN, five).await;
    assert_eq!(body["reason"], "revoked", "{body}");
    // It stays revoked.
    assert_eq!(chat(&env, &token, 1).await.0, StatusCode::FORBIDDEN);
}

// --- 9.5 / D337: keys narrower than their environment ---

/// Section 9.5, D337: a key limited to one model, one MCP server and one tool
/// reaches only those; an empty list reaches nothing; an entry that is no
/// longer in the environment matches nothing and never widens the key.
#[tokio::test]
#[ignore]
async fn s9_5_d337_a_limited_key_reaches_only_its_limits_and_empty_and_removed_reach_nothing() {
    ensure(
        "/api/v1/models",
        json!({ "name": MODEL_B, "provider": "mock", "input_price": "3", "output_price": "15" }),
    )
    .await;
    let (a, b) = (unique("alpha"), unique("beta"));
    let source = source(&[item("alpha", &a), item("beta", &b)]).await;
    let entry = |name: &str| format!("mcp-servers/{source}/{name}");
    let environment = |models: &[&str], servers: &[&str]| {
        json!({
            "models": models, "access_groups": [GROUP],
            "mcp_servers": servers.iter().map(|s| format!("{s}@{source}")).collect::<Vec<_>>()
        })
    };
    let env = unique("narrow");
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/environments/{env}"),
        Some(environment(&[MODEL, MODEL_B], &["alpha", "beta"])),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let key = async |limits: Value| -> String {
        let mut body =
            json!({ "environment": env, "name": unique("key"), "expires_at": in_a_month() });
        if !limits.is_null() {
            body["limits"] = limits;
        }
        let (s, made) = admin("POST", "/api/v1/me/keys", Some(body)).await;
        assert_eq!(s, StatusCode::CREATED, "{made}");
        made["token"].as_str().unwrap().to_owned()
    };
    let ask_model = async |token: &str, model: &str| -> (StatusCode, String) {
        let r = chat_request(
            &http(),
            &format!("/env/{env}/openai"),
            Some(token),
            model,
            1,
            0,
            false,
        )
        .send()
        .await
        .unwrap();
        (r.status(), r.text().await.unwrap())
    };

    // One model, one server, one tool.
    let one = key(json!({
        "models": [MODEL], "entries": [entry("alpha")],
        "tools": { entry("alpha"): ["echo"] }
    }))
    .await;
    wait_route(&env, &one).await;
    assert_eq!(ask_model(&one, MODEL).await.0, StatusCode::OK);
    let (status, body) = ask_model(&one, MODEL_B).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body.contains("model_not_found"), "{body}");
    let mcp = session_with(&env, &one, &["alpha_echo"]).await;
    assert!(!unknown_tool(&mcp.call("alpha_echo").await));
    for tool in ["alpha_whoami", "alpha_count"] {
        assert!(unknown_tool(&mcp.call(tool).await), "{tool}");
    }
    for tool in ["beta_echo", "beta_whoami"] {
        assert!(unreachable_tool(&mcp.call(tool).await), "{tool}");
    }
    let (alpha, beta) = (upstream(&a).await, upstream(&b).await);
    assert!(alpha.contains("\\\"name\\\":\\\"echo\\\""), "{alpha}");
    for hidden in ["whoami", "count"] {
        assert!(
            !alpha.contains(&format!("\\\"name\\\":\\\"{hidden}\\\"")),
            "{alpha}"
        );
    }
    assert!(!beta.contains("tools/call"), "a call reached beta: {beta}");

    // An empty list is nothing, never "all": no model, no server, and a
    // server with no tools.
    let none = key(json!({ "models": [], "entries": [] })).await;
    let start = Instant::now();
    loop {
        let (status, body) = ask_model(&none, MODEL).await;
        if status == StatusCode::NOT_FOUND {
            assert!(body.contains("model_not_found"), "{body}");
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "a key with no models: {status} {body}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    session_with(&env, &none, &[]).await;
    let no_tools =
        key(json!({ "entries": [entry("alpha")], "tools": { entry("alpha"): [] } })).await;
    session_with(&env, &no_tools, &[]).await;

    // The environment drops alpha and MODEL: a key limited to them matches
    // nothing. It does not become a key for the rest.
    let limited = key(json!({ "models": [MODEL], "entries": [entry("alpha")] })).await;
    session_with(
        &env,
        &limited,
        &[
            "alpha_ask",
            "alpha_count",
            "alpha_echo",
            "alpha_slow",
            "alpha_task",
            "alpha_whoami",
        ],
    )
    .await;
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/environments/{env}"),
        Some(environment(&[MODEL_B], &["beta"])),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    session_with(&env, &limited, &[]).await;
    let start = Instant::now();
    loop {
        let (status, body) = ask_model(&limited, MODEL_B).await;
        if status == StatusCode::NOT_FOUND {
            assert!(body.contains("model_not_found"), "{body}");
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the removed limits still let MODEL_B through: {status} {body}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert_eq!(ask_model(&limited, MODEL).await.0, StatusCode::NOT_FOUND);
    // The key list says so.
    let (s, keys) = admin("GET", "/api/v1/me/keys", None).await;
    assert_eq!(s, StatusCode::OK, "{keys}");
    let text = keys.to_string();
    assert!(text.contains("\"removed\":true"), "{text}");
}

// --- D342: a delegated token reaches the model and MCP routes only ---

/// D342: a person who holds Run works as the agent with a delegated token.
/// The token is refused on the A2A routes and by the API, and can't be
/// exchanged again for another. (The token's use on the model and MCP routes,
/// and its end with the session and with Run, are `act_as.rs`.)
#[tokio::test]
#[ignore]
async fn d342_a_delegated_token_is_refused_everywhere_but_the_model_and_mcp_routes() {
    seed().await;
    let admin_access = admin_token().await;
    // An A2A agent that nobody's address, in the environment.
    let source = unique("acc-a2a");
    let mock = unique("plain");
    let url = format!("{MOCK_INTERNAL}/a2a/{mock}");
    set_card(&mock, agent_card(&url)).await;
    git_commit(
        &source,
        &[(
            "plain.yaml",
            &format!(
                "apiVersion: sekisho/v1alpha1\nkind: A2AAgent\nname: plain\n\
                 description: The plain agent.\nurl: {url}\n"
            ),
        )],
    )
    .await;
    let report = add_source(&source, "catalog", &source).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    let env = unique("delegated");
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/environments/{env}"),
        Some(json!({
            "models": [MODEL], "access_groups": [GROUP],
            "a2a_agents": [format!("plain@{source}")]
        })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let agent = unique("actor");
    let (s, made) = admin("POST", "/api/v1/agents", Some(json!({ "name": agent }))).await;
    assert_eq!(s, StatusCode::CREATED, "{made}");
    join(
        &admin_access,
        GROUP,
        made["id"].as_str().unwrap().parse().unwrap(),
    )
    .await;
    let ada = person("delegated", &[GROUP]).await;
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/agents/{agent}/access/run"),
        Some(json!({ "user": ada.id })),
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");

    let exchange = async |subject: &str| -> (StatusCode, Value) {
        let response = http()
            .post(format!("{ADMIN}/oauth/token"))
            .form(&[
                ("grant_type", GRANT),
                ("client_id", CLI),
                ("subject_token", subject),
                ("subject_token_type", ACCESS_TOKEN),
                ("agent", agent.as_str()),
                ("environment", env.as_str()),
            ])
            .send()
            .await
            .unwrap();
        (
            response.status(),
            response.json().await.unwrap_or(Value::Null),
        )
    };
    // The grant and the environment reach the server's own cache within
    // seconds. This retry covers only a new Run grant reaching the cache; it
    // doesn't touch the 5 s promise for taking access away, which the
    // s9_14 test times on its own.
    let start = Instant::now();
    let got = loop {
        let (s, got) = exchange(&ada.tokens.access).await;
        if s == StatusCode::OK {
            break got;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "{s} {got}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let delegated = got["access_token"].as_str().unwrap().to_owned();

    // On the model route the token works (the control).
    wait_route(&env, &delegated).await;
    assert_eq!(chat(&env, &delegated, 1).await.0, StatusCode::OK);

    // The A2A route, which the same environment serves to a key, refuses it
    // as a token that isn't valid there.
    let (_, key) = new_key(&env).await;
    let route = format!("{GATEWAY}/env/{env}/a2a/plain");
    let message = json!({
        "jsonrpc": "2.0", "id": 1, "method": "SendMessage",
        "params": { "message": { "messageId": "m1", "role": "ROLE_USER", "parts": [{ "text": "hi" }] } }
    });
    let post = async |token: &str| {
        let response = http()
            .post(&route)
            .bearer_auth(token)
            .header("content-type", "application/json")
            .body(message.to_string())
            .send()
            .await
            .unwrap();
        (response.status(), response.text().await.unwrap())
    };
    let start = Instant::now();
    while post(&key).await.0 != StatusCode::OK {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the route never opened"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let (status, body) = post(&delegated).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert!(body.contains("invalid_token"), "{body}");
    let card = http()
        .get(format!("{route}/.well-known/agent-card.json"))
        .bearer_auth(&delegated)
        .send()
        .await
        .unwrap();
    assert_eq!(card.status(), StatusCode::UNAUTHORIZED);

    // The API doesn't know it, and it is no session to exchange again.
    assert_eq!(
        by(&delegated, "GET", "/api/v1/me", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        by(&delegated, "GET", &format!("/api/v1/agents/{agent}"), None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (s, again) = exchange(&delegated).await;
    assert!(s.is_client_error(), "{s} {again}");
    assert!(again.get("access_token").is_none(), "{again}");

    // Another environment's route doesn't take it either.
    let (other, _, _) = fresh_env("delegated-other").await;
    let (status, body) = chat(&other, &delegated, 1).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}
