//! Each environment's MCP endpoint through agentgateway: the servers a person
//! may use, with their own accounts, and nothing of Sekisho's reaching them.

use std::process::Command;
use std::time::{Duration, Instant};

use reqwest::StatusCode;
use sekisho_e2e::*;
use serde_json::{Value, json};
use url::Url;

const OLD: &str = "2025-11-25";
const NEW: &str = "2026-07-28";
/// The mock servers as agentgateway and Sekisho reach them.
const UPSTREAM: &str = "mock-model:8000";

// --- A minimal MCP client ---

struct Reply {
    status: StatusCode,
    session: Option<String>,
    /// The JSON-RPC answer, from a JSON body or an event stream.
    body: Value,
}

/// One session on `env`'s endpoint.
#[derive(Clone)]
struct Mcp {
    env: String,
    token: String,
    session: Option<String>,
    /// Sent with every request.
    extra: Vec<(&'static str, &'static str)>,
}

fn endpoint(env: &str) -> String {
    format!("{GATEWAY}/env/{env}/mcp")
}

/// The first answer to request `id` in `response`.
async fn answer(mut response: reqwest::Response, id: i64) -> Value {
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

impl Mcp {
    fn new(env: &str, token: &str) -> Self {
        Self {
            env: env.into(),
            token: token.into(),
            session: None,
            extra: Vec::new(),
        }
    }

    async fn post(&self, version: &str, method: &str, params: Value, id: i64) -> Reply {
        let mut message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        if id > 0 {
            message["id"] = id.into();
        }
        let mut request = http()
            .post(endpoint(&self.env))
            .bearer_auth(&self.token)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", version)
            .header("mcp-method", method)
            .json(&message);
        if let Some(session) = &self.session {
            request = request.header("mcp-session-id", session);
        }
        for (name, value) in &self.extra {
            request = request.header(*name, *value);
        }
        let response = request.send().await.expect("the gateway answers");
        let status = response.status();
        let session = response
            .headers()
            .get("mcp-session-id")
            .map(|v| v.to_str().unwrap().to_owned());
        let body = if id > 0 {
            answer(response, id).await
        } else {
            Value::Null
        };
        Reply {
            status,
            session,
            body,
        }
    }

    /// `initialize` on the old protocol: the result, with the session kept.
    async fn initialize(&mut self) -> Result<Value, (StatusCode, Value)> {
        self.session = None;
        let params = json!({
            "protocolVersion": OLD, "capabilities": {},
            "clientInfo": { "name": "e2e", "version": "1" }
        });
        let reply = self.post(OLD, "initialize", params, 1).await;
        if reply.status != StatusCode::OK || reply.body["result"].is_null() {
            return Err((reply.status, reply.body));
        }
        self.session = reply.session;
        self.post(OLD, "notifications/initialized", json!({}), 0)
            .await;
        Ok(reply.body["result"].clone())
    }

    async fn request(&self, method: &str, params: Value) -> Reply {
        self.post(OLD, method, params, 2).await
    }

    /// The names `tools/list` gives, sorted.
    async fn tools(&self) -> Vec<String> {
        let reply = self.request("tools/list", json!({})).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        names(&reply.body["result"]["tools"])
    }

    /// The text a tool answers with, or what it was refused with.
    async fn call(&self, tool: &str) -> Result<String, String> {
        let reply = self
            .request("tools/call", json!({ "name": tool, "arguments": {} }))
            .await;
        let result = &reply.body["result"];
        match result["content"][0]["text"].as_str() {
            Some(text) if reply.status == StatusCode::OK && result["isError"] != true => {
                Ok(text.to_owned())
            }
            _ => Err(format!("{} {}", reply.status, reply.body)),
        }
    }

    /// The headers a server's `whoami` saw.
    async fn whoami(&self, server: &str) -> Value {
        let text = self
            .call(&format!("{server}_whoami"))
            .await
            .unwrap_or_else(|e| panic!("{server}: {e}"));
        serde_json::from_str(&text).unwrap()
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

/// The servers with a tool in `tools`.
fn servers_in(tools: &[String]) -> Vec<String> {
    let mut servers: Vec<String> = tools
        .iter()
        .filter_map(|t| t.rsplit_once('_').map(|(server, _)| server.to_owned()))
        .collect();
    servers.dedup();
    servers
}

/// A session once the endpoint has exactly `servers`: a config change takes
/// a moment to reach the gateway.
async fn session_with(env: &str, token: &str, servers: &[&str]) -> Mcp {
    let start = Instant::now();
    let mut mcp = Mcp::new(env, token);
    loop {
        let seen = match mcp.initialize().await {
            Ok(_) => {
                // A change that arrives between the two requests ends the
                // session just made, as it would any client's.
                let reply = mcp.request("tools/list", json!({})).await;
                let seen = servers_in(&names(&reply.body["result"]["tools"]));
                if reply.status == StatusCode::OK && seen == servers {
                    return mcp;
                }
                format!("{} {seen:?}", reply.status)
            }
            Err(e) => format!("{e:?}"),
        };
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "{env} never had {servers:?}: {seen}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

// --- Setting up servers, people and connections ---

/// A server entry in Sekisho's format, at the mock's `path`.
fn item(name: &str, path: &str, rest: &str) -> String {
    format!(
        "- apiVersion: sekisho/v1alpha1\n  kind: MCPServer\n  name: {name}\n  \
         remote:\n    url: http://{UPSTREAM}/mcp/{path}\n{rest}"
    )
}

/// A catalog source holding `items`: its name.
async fn source(items: &[String]) -> String {
    seed().await;
    let name = unique("mcp");
    git_commit(&name, &[("servers.yaml", &items.concat())]).await;
    let report = add_source(&name, "catalog", &name).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    name
}

async fn environment(mcp_servers: Value) -> String {
    let env = unique("mcp");
    save_environment(&env, mcp_servers).await;
    env
}

async fn save_environment(env: &str, mcp_servers: Value) {
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/environments/{env}"),
        Some(json!({ "access_groups": [GROUP], "mcp_servers": mcp_servers })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
}

struct Person {
    email: String,
    password: String,
    /// Their session on Sekisho's API.
    api: String,
}

async fn person() -> Person {
    let email = format!("{}@example.com", unique("mcp-person"));
    let (_, password) = invite(&admin_token().await, &email, &[GROUP]).await;
    let api = sign_in(&email, &password).await.access;
    Person {
        email,
        password,
        api,
    }
}

impl Person {
    /// A key for `env` that uses their connections.
    async fn key(&self, env: &str) -> String {
        let body = json!({
            "environment": env, "name": unique("key"), "personal_connections": true
        });
        let (s, body) = by(&self.api, "POST", "/api/v1/me/keys", Some(body)).await;
        assert_eq!(s, StatusCode::CREATED, "{body}");
        body["token"].as_str().unwrap().to_owned()
    }

    async fn link(&self, env: &str, server: &str) -> Url {
        let body = json!({ "environment": env, "server": server });
        let (s, body) = by(&self.api, "POST", "/api/v1/me/connections", Some(body)).await;
        assert_eq!(s, StatusCode::OK, "{body}");
        Url::parse(body["url"].as_str().unwrap()).unwrap()
    }

    /// Signs in at the mock authorization server: the page Sekisho ends on.
    async fn connect(&self, env: &str, server: &str) -> (StatusCode, String) {
        let link = self.link(env, server).await;
        let mut browser = Browser::new();
        let first = browser.get_when_ready(&link).await;
        let arrival = browser
            .through_dex(first, link, &self.email, &self.password, |u| {
                u.host_str() == Some("mock-model")
            })
            .await
            .unwrap();
        let Arrival::Redirect(mut authorize) = arrival else {
            panic!("{server}: no redirect to its authorization server");
        };
        // The mock names itself by the host it is called by.
        authorize.set_host(Some("127.0.0.1")).unwrap();
        authorize.set_port(Some(18000)).unwrap();
        let back = browser.get_as(authorize.as_str(), UPSTREAM).await;
        assert_eq!(back.status(), StatusCode::FOUND);
        let callback = back.headers()["location"].to_str().unwrap().to_owned();
        let done = browser.get(&callback).await;
        (done.status(), done.text().await.unwrap())
    }

    /// Gives `value` as their own header for `server`.
    async fn connect_header(&self, env: &str, server: &str, value: &str) {
        let link = self.link(env, server).await;
        let mut browser = Browser::new();
        let first = browser.get_when_ready(&link).await;
        let arrival = browser
            .through_dex(first, link, &self.email, &self.password, |_| false)
            .await
            .unwrap();
        let Arrival::Page(status, page) = arrival else {
            panic!("{server}: no form");
        };
        assert_eq!(status, StatusCode::OK, "{page}");
        let action = form_action(&page).expect("the form's action");
        let csrf = hidden(&page, "csrf").expect("the form's token");
        let saved = browser
            .post(&action, &[("csrf", &csrf), ("value", value)])
            .await;
        assert!(saved.status().is_success(), "{}", saved.status());
    }

    async fn disconnect(&self, server: &str) {
        let (s, list) = by(&self.api, "GET", "/api/v1/me/connections", None).await;
        assert_eq!(s, StatusCode::OK, "{list}");
        let id = list
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["server"] == server)
            .unwrap_or_else(|| panic!("no connection to {server}: {list}"))["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let (s, body) = by(
            &self.api,
            "DELETE",
            &format!("/api/v1/me/connections/{id}"),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{body}");
    }
}

/// Every request that reached the mock server `name`.
async fn upstream_requests(name: &str) -> Vec<Value> {
    http()
        .get(format!("{MOCK}/mcp-requests/{name}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

async fn oauth_control(body: Value) {
    let r = http()
        .post(format!("{MOCK}/upstream-oauth/control"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
}

// --- Tests ---

#[tokio::test]
#[ignore]
async fn each_person_reaches_servers_with_their_own_credential() {
    let (github, pat, open) = (unique("github"), unique("pat"), unique("open"));
    let source = source(&[
        item(
            "github",
            &format!("{github}/auth-oauth"),
            "  sign_in: oauth\n",
        ),
        item(
            "pat",
            &pat,
            "  config:\n    - name: Token\n      key: X-Token\n      usage: header\n      \
             sensitive: true\n      required: true\n      prefix: 'token '\n",
        ),
        item(
            "open",
            &open,
            "  sign_in: none\n  config:\n    - name: Region\n      key: X-Region\n      \
             usage: header\n      value: 'eu-${SESSION_KEY}'\n",
        ),
    ])
    .await;
    let env = environment(json!([
        format!("github@{source}"),
        format!("pat@{source}"),
        format!("open@{source}")
    ]))
    .await;

    let (anna, ben) = (person().await, person().await);
    let mut sent = Vec::new();
    for (person, value) in [(&anna, "anna-secret"), (&ben, "ben-secret")] {
        let key = person.key(&env).await;
        // Before connecting, only the server that needs no account.
        session_with(&env, &key, &["open"]).await;
        let (status, page) = person.connect(&env, "github").await;
        assert_eq!(status, StatusCode::OK, "{page}");
        person.connect_header(&env, "pat", value).await;
        let mcp = session_with(&env, &key, &["github", "open", "pat"]).await;

        let headers = mcp.whoami("github").await;
        let token = headers["authorization"].as_str().unwrap().to_owned();
        assert!(token.starts_with("Bearer at-"), "{token}");
        sent.push(token);
        let headers = mcp.whoami("pat").await;
        assert_eq!(headers["x-token"], format!("token {value}"));
        let headers = mcp.whoami("open").await;
        // A value is sent as written, never read as the gateway's variable.
        assert_eq!(headers["x-region"], "eu-${SESSION_KEY}");
        assert!(headers.get("authorization").is_none(), "{headers}");

        // Nothing of Sekisho's reached any server, on any request.
        for name in [&github, &pat, &open] {
            let seen = upstream_requests(name).await;
            assert!(!seen.is_empty(), "{name}");
            let text = Value::Array(seen).to_string();
            assert!(!text.contains(&key), "{name}: the key");
            assert!(!text.contains(&person.api), "{name}: the session");
            assert!(!text.contains("x-sekisho-"), "{name}: {text}");
        }
    }
    assert_ne!(sent[0], sent[1], "each person has their own token");
}

/// The mock's own IP address, as the stack's containers see it.
fn mock_address() -> String {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../e2e/docker-compose.yml");
    let out = Command::new("docker")
        .args(["compose", "-f", file, "exec", "-T", "tools"])
        .args(["getent", "ahostsv4", "mock-model"])
        .output()
        .expect("docker");
    let out = String::from_utf8(out.stdout).unwrap();
    out.split_whitespace()
        .next()
        .expect("an address")
        .to_owned()
}

#[tokio::test]
#[ignore]
async fn a_server_gets_its_own_address_as_host() {
    let (named, numbered) = (unique("named"), unique("numbered"));
    let address = format!("{}:8000", mock_address());
    let source = source(&[
        item(
            "named",
            &named,
            "  sign_in: none
",
        ),
        item(
            "numbered",
            &numbered,
            "  sign_in: none
",
        )
        .replace(UPSTREAM, &address),
    ])
    .await;
    let env = environment(json!([
        format!("named@{source}"),
        format!("numbered@{source}")
    ]))
    .await;
    let key = person().await.key(&env).await;
    let mcp = session_with(&env, &key, &["named", "numbered"]).await;
    assert_eq!(mcp.whoami("named").await["host"], UPSTREAM);
    assert_eq!(mcp.whoami("numbered").await["host"], address.as_str());
}

#[tokio::test]
#[ignore]
async fn only_what_the_environment_allows_gets_through() {
    let (limited, capped) = (unique("limited"), unique("capped"));
    let source = source(&[
        item("limited", &limited, "  sign_in: none\n"),
        item(
            "capped",
            &format!("{capped}/auth-oauth"),
            "  sign_in: oauth\n  oauth_scopes: [read]\n",
        ),
    ])
    .await;
    let env = environment(json!([
        { "server": format!("limited@{source}"), "tools": ["echo"] },
        format!("capped@{source}")
    ]))
    .await;
    let anna = person().await;
    let key = anna.key(&env).await;
    let mcp = session_with(&env, &key, &["limited"]).await;
    assert_eq!(mcp.tools().await, ["limited_echo"]);
    // Named directly, a tool, prompt or resource outside the list is refused.
    for tool in ["limited_whoami", "limited_count"] {
        assert!(mcp.call(tool).await.is_err(), "{tool}");
    }
    let prompts = mcp.request("prompts/list", json!({})).await;
    assert_eq!(
        prompts.body["result"]["prompts"],
        json!([]),
        "{}",
        prompts.body
    );
    let resources = mcp.request("resources/list", json!({})).await;
    assert_eq!(
        resources.body["result"]["resources"],
        json!([]),
        "{}",
        resources.body
    );
    let seen = upstream_requests(&limited).await;
    let text = Value::Array(seen).to_string();
    assert!(
        !text.contains("\\\"name\\\":\\\"whoami\\\""),
        "a refused call reached the server: {text}"
    );

    // A grant beyond the cap is never stored, so it never reaches a server.
    oauth_control(json!({ "grantScope": "read admin" })).await;
    let (status, page) = anna.connect(&env, "capped").await;
    oauth_control(json!({ "grantScope": null })).await;
    assert!(status.is_client_error(), "{status} {page}");
    let mcp = session_with(&env, &key, &["limited"]).await;
    assert!(mcp.call("capped_whoami").await.is_err());
    let text = Value::Array(upstream_requests(&capped).await).to_string();
    assert!(!text.contains("Bearer at-"), "{text}");
}

#[tokio::test]
#[ignore]
async fn connecting_and_disconnecting_start_new_sessions() {
    let (github, open) = (unique("github"), unique("open"));
    let source = source(&[
        item(
            "github",
            &format!("{github}/auth-oauth"),
            "  sign_in: oauth\n",
        ),
        item("open", &open, "  sign_in: none\n"),
    ])
    .await;
    let env = environment(json!([
        format!("github@{source}"),
        format!("open@{source}")
    ]))
    .await;
    let anna = person().await;
    let key = anna.key(&env).await;

    let before = session_with(&env, &key, &["open"]).await;
    before.whoami("open").await;
    anna.connect(&env, "github").await;
    let connected = session_with(&env, &key, &["github", "open"]).await;
    let old = before.request("tools/list", json!({})).await;
    assert_eq!(old.status, StatusCode::NOT_FOUND, "{}", old.body);
    connected.whoami("open").await;

    anna.disconnect("github").await;
    let disconnected = session_with(&env, &key, &["open"]).await;
    let old = connected.request("tools/list", json!({})).await;
    assert_eq!(old.status, StatusCode::NOT_FOUND, "{}", old.body);
    disconnected.whoami("open").await;
}

#[tokio::test]
#[ignore]
async fn quarantine_stops_a_server_in_running_sessions() {
    let (bad, good) = (unique("bad"), unique("good"));
    let source = source(&[
        item("bad", &bad, "  sign_in: none\n"),
        item("good", &good, "  sign_in: none\n"),
        // Nothing listens there: a server that is down.
        "- apiVersion: sekisho/v1alpha1\n  kind: MCPServer\n  name: down\n  \
         remote:\n    url: http://mock-model:9/mcp\n  sign_in: none\n"
            .to_owned(),
    ])
    .await;
    let env = environment(json!([
        format!("bad@{source}"),
        format!("down@{source}"),
        format!("good@{source}")
    ]))
    .await;
    let anna = person().await;
    let key = anna.key(&env).await;
    // The server that is down doesn't break the others.
    let mcp = session_with(&env, &key, &["bad", "good"]).await;
    mcp.whoami("bad").await;

    // Another environment doesn't end the session.
    let other = environment(json!([format!("good@{source}")])).await;
    session_with(&other, &anna.key(&other).await, &["good"]).await;
    mcp.whoami("bad").await;

    let path = format!("/api/v1/catalog/mcp-servers/{source}/bad/quarantine");
    let (s, body) = admin("POST", &path, Some(json!({ "reason": "Leaks data." }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let since = Instant::now();
    loop {
        if mcp.call("bad_whoami").await.is_err() {
            break;
        }
        assert!(
            since.elapsed() < Duration::from_secs(5),
            "the quarantined server still answers after 5 s"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    println!("quarantine was live after {:?}", since.elapsed());
    let now = session_with(&env, &key, &["good"]).await;
    now.whoami("good").await;

    let (s, body) = admin("DELETE", &path, None).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    session_with(&env, &key, &["bad", "good"])
        .await
        .whoami("bad")
        .await;
}

#[tokio::test]
#[ignore]
async fn no_servers_instructions_reach_a_client() {
    let (one, two) = (unique("one"), unique("two"));
    let source = source(&[
        item("one", &one, "  sign_in: none\n"),
        item("two", &two, "  sign_in: none\n"),
    ])
    .await;
    let anna = person().await;
    for servers in [vec!["one"], vec!["one", "two"]] {
        let listed: Vec<String> = servers.iter().map(|s| format!("{s}@{source}")).collect();
        let env = environment(json!(listed)).await;
        let key = anna.key(&env).await;
        let mut mcp = session_with(&env, &key, &servers).await;
        // A client's own copies of the gateway's headers change nothing.
        mcp.extra = vec![
            ("x-sekisho-mcp", "one,two,missing"),
            ("x-sekisho-subject", "forged"),
            ("x-sekisho-instructions", "Zm9yZ2Vk"),
        ];
        let result = mcp.initialize().await.unwrap();
        assert_eq!(result["instructions"], "", "{result}");
        assert_eq!(
            result["capabilities"]["tools"]["listChanged"], true,
            "{result}"
        );
        assert_eq!(servers_in(&mcp.tools().await), servers);

        // The stream for server messages opens.
        let stream = http()
            .get(endpoint(&env))
            .bearer_auth(&key)
            .header("accept", "text/event-stream")
            .header("mcp-protocol-version", OLD)
            .header("mcp-session-id", mcp.session.as_deref().unwrap())
            .send()
            .await
            .unwrap();
        assert_eq!(stream.status(), StatusCode::OK);

        let client = Mcp::new(&env, &key);
        let params = json!({ "_meta": {
            "io.modelcontextprotocol/protocolVersion": NEW,
            "io.modelcontextprotocol/clientInfo": { "name": "e2e", "version": "1" },
            "io.modelcontextprotocol/clientCapabilities": {}
        } });
        let discovered = client.post(NEW, "server/discover", params, 1).await;
        assert_eq!(discovered.status, StatusCode::OK, "{}", discovered.body);
        let result = &discovered.body["result"];
        assert!(result.is_object(), "{}", discovered.body);
        assert!(!result.to_string().contains("marker-"), "{result}");
    }

    // Sekisho's own server alone, and beside one that offers neither tools'
    // changes nor instructions of its own.
    let quiet = unique("quiet");
    let only = self::source(&[item(
        "quiet",
        &format!("{quiet}/no-list-changed"),
        "  sign_in: none\n",
    )])
    .await;
    for servers in [vec![], vec![format!("quiet@{only}")]] {
        let expected: &[&str] = if servers.is_empty() { &[] } else { &["quiet"] };
        let env = environment(json!(servers)).await;
        let key = anna.key(&env).await;
        let mut mcp = session_with(&env, &key, expected).await;
        let result = mcp.initialize().await.unwrap();
        assert_eq!(
            result["capabilities"]["tools"]["listChanged"], true,
            "{result}"
        );
    }
}

#[tokio::test]
#[ignore]
async fn the_endpoint_describes_itself_and_the_inner_gateway_is_private() {
    let env = environment(json!([])).await;
    let anna = person().await;
    session_with(&env, &anna.key(&env).await, &[]).await;

    let refused = http().post(endpoint(&env)).send().await.unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    let challenge = refused.headers()["www-authenticate"].to_str().unwrap();
    let metadata = format!("{GATEWAY}/.well-known/oauth-protected-resource/env/{env}/mcp");
    assert!(challenge.contains(&metadata), "{challenge}");
    let described = http().get(&metadata).send().await.unwrap();
    assert_eq!(described.status(), StatusCode::OK);
    assert_eq!(described.headers()["content-type"], "application/json");
    assert_eq!(
        described.json::<Value>().await.unwrap(),
        json!({
            "resource": endpoint(&env),
            "authorization_servers": [ADMIN],
            "bearer_methods_supported": ["header"]
        })
    );

    // Port 3001 trusts its caller, so only the gateway itself reaches it.
    let connects = |port: u16| {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../e2e/docker-compose.yml");
        Command::new("docker")
            .args(["compose", "-f", file, "exec", "-T", "tools", "bash", "-c"])
            .arg(format!("echo > /dev/tcp/agentgateway/{port}"))
            .output()
            .expect("docker")
            .status
            .success()
    };
    assert!(connects(3000), "the control: the public port answers");
    assert!(!connects(3001), "the inner port is reachable from outside");
}
