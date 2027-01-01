//! Each environment's MCP endpoint through agentgateway: the servers a person
//! may use, with their own accounts, and nothing of Sekisho's reaching them.

use std::process::Command;
use std::time::{Duration, Instant};

use reqwest::StatusCode;
use sekisho_e2e::*;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const OLD: &str = "2025-11-25";
const NEW: &str = "2026-07-28";
/// The mock servers as agentgateway and Sekisho reach them.
const UPSTREAM: &str = "mock-model:8000";

// --- A minimal MCP client ---

struct Reply {
    status: StatusCode,
    /// Its `Retry-After`.
    retry_after: Option<String>,
    session: Option<String>,
    /// The JSON-RPC answer, from a JSON body or an event stream.
    body: Value,
}

/// One session on `env`'s endpoint.
#[derive(Clone)]
struct Mcp {
    /// The gateway it is sent through.
    base: String,
    env: String,
    token: String,
    session: Option<String>,
    /// Sent with every request.
    extra: Vec<(&'static str, &'static str)>,
    /// What the client declares it can do, at `initialize`.
    capabilities: Value,
}

fn endpoint(env: &str) -> String {
    format!("{GATEWAY}/env/{env}/mcp")
}

fn endpoint_at(base: &str, env: &str) -> String {
    format!("{base}/env/{env}/mcp")
}

impl Mcp {
    fn new(env: &str, token: &str) -> Self {
        Self {
            base: GATEWAY.into(),
            env: env.into(),
            token: token.into(),
            session: None,
            extra: Vec::new(),
            capabilities: json!({}),
        }
    }

    async fn post(&self, version: &str, method: &str, params: Value, id: i64) -> Reply {
        let mut message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        if id > 0 {
            message["id"] = id.into();
        }
        let mut request = http()
            .post(endpoint_at(&self.base, &self.env))
            .bearer_auth(&self.token)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", version)
            .header("mcp-method", method)
            .json(&message);
        if let Some(session) = &self.session {
            request = request.header("mcp-session-id", session);
        }
        if version == NEW
            && let Some(name) = message["params"]["name"].as_str()
        {
            request = request.header("mcp-name", name);
        }
        for (name, value) in &self.extra {
            request = request.header(*name, *value);
        }
        let response = request.send().await.expect("the gateway answers");
        let status = response.status();
        let header = |name| {
            let value = response.headers().get(name)?;
            Some(value.to_str().unwrap().to_owned())
        };
        let (retry_after, session) = (header("retry-after"), header("mcp-session-id"));
        let body = if id > 0 {
            mcp_answer(response, id).await
        } else {
            Value::Null
        };
        Reply {
            status,
            retry_after,
            session,
            body,
        }
    }

    /// `initialize` on the old protocol: the result, with the session kept.
    /// The same session, sent through the gateway at `base`.
    fn through(&self, base: &str) -> Self {
        Self {
            base: base.into(),
            ..self.clone()
        }
    }

    async fn initialize(&mut self) -> Result<Value, (StatusCode, Value)> {
        self.session = None;
        let params = json!({
            "protocolVersion": OLD, "capabilities": self.capabilities,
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

    /// One request as a 2026-07-28 client sends it: no session, and who the
    /// client is on every request.
    async fn modern(&self, method: &str, mut params: Value) -> Reply {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": NEW,
            "io.modelcontextprotocol/clientInfo": { "name": "e2e", "version": "1" },
            "io.modelcontextprotocol/clientCapabilities": {}
        });
        self.post(NEW, method, params, 3).await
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

    /// A tool call however it was answered: the reply, and what a person
    /// reads in it.
    async fn call_said(&self, tool: &str) -> (Reply, String) {
        let reply = self
            .request("tools/call", json!({ "name": tool, "arguments": {} }))
            .await;
        let said = said(&reply);
        (reply, said)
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

/// What a person reads in a reply: a tool's text, or an error's message.
fn said(reply: &Reply) -> String {
    reply.body["result"]["content"][0]["text"]
        .as_str()
        .or_else(|| reply.body["error"]["message"].as_str())
        .map_or_else(|| reply.body.to_string(), str::to_owned)
}

/// The first link in `text`.
fn link_in(text: &str) -> Option<Url> {
    let at = text.find("http://").or_else(|| text.find("https://"))?;
    let end = text[at..]
        .find(char::is_whitespace)
        .map_or(text.len(), |n| at + n);
    Url::parse(&text[at..end]).ok()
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
    session_within(env, token, servers, Duration::from_secs(30)).await
}

/// The same, for as long as `patience`: a server whose sign-in an entry
/// doesn't settle waits for Sekisho's check, which comes every 30 s.
async fn session_within(env: &str, token: &str, servers: &[&str], patience: Duration) -> Mcp {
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
            start.elapsed() < patience,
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
    id: Uuid,
    email: String,
    password: String,
    /// Their session on Sekisho's API.
    api: String,
}

async fn person() -> Person {
    let email = format!("{}@example.com", unique("mcp-person"));
    let (id, password) = invite(&admin_token().await, &email, &[GROUP]).await;
    let api = sign_in(&email, &password).await.access;
    Person {
        id,
        email,
        password,
        api,
    }
}

impl Person {
    /// A key for `env` that uses their connections.
    async fn key(&self, env: &str) -> String {
        self.key_with_id(env).await.1
    }

    /// A key's ID and token.
    async fn key_with_id(&self, env: &str) -> (String, String) {
        let body = json!({
            "environment": env, "name": unique("key"), "personal_connections": true,
            "expires_at": in_a_month()
        });
        let (s, body) = by(&self.api, "POST", "/api/v1/me/keys", Some(body)).await;
        assert_eq!(s, StatusCode::CREATED, "{body}");
        (
            body["id"].as_str().unwrap().to_owned(),
            body["token"].as_str().unwrap().to_owned(),
        )
    }

    /// What a coding tool is given when this person signs it in to `env`'s
    /// endpoint: the session they are, unlike a key.
    async fn tool(&self, env: &str) -> Tokens {
        tool_sign_in(&self.email, &self.password, &endpoint(env)).await
    }

    async fn link(&self, env: &str, server: &str) -> Url {
        let body = json!({ "environment": env, "server": server });
        let (s, body) = by(&self.api, "POST", "/api/v1/me/connections", Some(body)).await;
        assert_eq!(s, StatusCode::OK, "{body}");
        Url::parse(body["url"].as_str().unwrap()).unwrap()
    }

    /// Signs in at the mock authorization server: the page Sekisho ends on.
    async fn connect(&self, env: &str, server: &str) -> (StatusCode, String) {
        self.connect_via(self.link(env, server).await).await
    }

    /// The same, from a link they were given.
    async fn connect_via(&self, link: Url) -> (StatusCode, String) {
        connect_upstream(&self.email, &self.password, link, UPSTREAM).await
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

/// The server's own authorization server ends `token`, as a person could at
/// the server's own settings.
async fn revoke_upstream(token: &str) {
    let ended = http()
        .post(format!("{MOCK}/upstream-oauth/revoke"))
        .form(&[("token", token)])
        .send()
        .await
        .unwrap();
    assert!(ended.status().is_success());
}

/// A session that reaches `server`'s `whoami`, once a change has reached the
/// gateway: the headers it saw.
async fn whoami_when_ready(env: &str, token: &str, server: &str) -> Value {
    let start = Instant::now();
    loop {
        let mut mcp = Mcp::new(env, token);
        let tried = match mcp.initialize().await {
            Ok(_) => mcp.call(&format!("{server}_whoami")).await,
            Err(e) => Err(format!("{e:?}")),
        };
        match tried {
            Ok(text) => return serde_json::from_str(&text).unwrap(),
            Err(e) => assert!(
                start.elapsed() < Duration::from_secs(30),
                "{server} never answered: {e}"
            ),
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// `mcp`'s stream for server messages, open and quiet.
async fn idle_stream(mcp: &Mcp) -> reqwest::Response {
    let mut stream = http()
        .get(endpoint(&mcp.env))
        .bearer_auth(&mcp.token)
        .header("accept", "text/event-stream")
        .header("mcp-protocol-version", OLD)
        .header("mcp-session-id", mcp.session.as_deref().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status(), StatusCode::OK);
    // Nothing ends it by itself.
    if let Ok(read) = tokio::time::timeout(Duration::from_millis(700), stream.chunk()).await {
        assert!(matches!(read, Ok(Some(_))), "the stream ended on its own");
    }
    stream
}

/// A 2026-07-28 client's stream for server messages, acknowledged and quiet.
async fn listening(mcp: &Mcp) -> reqwest::Response {
    let message = json!({
        "jsonrpc": "2.0", "id": 4, "method": "subscriptions/listen",
        "params": {
            "notifications": { "toolsListChanged": true },
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": NEW,
                "io.modelcontextprotocol/clientInfo": { "name": "e2e", "version": "1" },
                "io.modelcontextprotocol/clientCapabilities": {}
            }
        }
    });
    let mut stream = http()
        .post(endpoint(&mcp.env))
        .bearer_auth(&mcp.token)
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", NEW)
        .header("mcp-method", "subscriptions/listen")
        .json(&message)
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status(), StatusCode::OK);
    let ack = tokio::time::timeout(Duration::from_secs(5), stream.chunk())
        .await
        .expect("an acknowledgment")
        .unwrap()
        .expect("the stream is open");
    let ack = String::from_utf8_lossy(&ack);
    assert!(ack.contains("subscriptions/acknowledged"), "{ack}");
    // Nothing ends it by itself.
    let until = Instant::now() + Duration::from_millis(1500);
    while let Ok(read) = tokio::time::timeout_at(until.into(), stream.chunk()).await {
        assert!(matches!(read, Ok(Some(_))), "the stream ended on its own");
    }
    stream
}

/// `message` POSTed as a 2026-07-28 client that ends its body with an HTTP
/// trailer, written by hand since no client here sends one. The connection
/// closes after the answer.
async fn post_with_trailer(mcp: &Mcp, message: &Value) -> tokio::net::TcpStream {
    use tokio::io::AsyncWriteExt as _;

    let gateway = Url::parse(GATEWAY).unwrap();
    let address = (gateway.host_str().unwrap(), gateway.port().unwrap());
    let method = message["method"].as_str().unwrap();
    let name = message["params"]["name"]
        .as_str()
        .map(|name| format!("mcp-name: {name}\r\n"))
        .unwrap_or_default();
    let body = message.to_string();
    let request = format!(
        "POST /env/{env}/mcp HTTP/1.1\r\nhost: {host}:{port}\r\n\
         authorization: Bearer {token}\r\n\
         accept: application/json, text/event-stream\r\n\
         content-type: application/json\r\n\
         mcp-protocol-version: {NEW}\r\nmcp-method: {method}\r\n{name}\
         connection: close\r\ntransfer-encoding: chunked\r\ntrailer: x-t\r\n\r\n\
         {length:x}\r\n{body}\r\n0\r\nx-t: 1\r\n\r\n",
        env = mcp.env,
        host = address.0,
        port = address.1,
        token = mcp.token,
        length = body.len(),
    );
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    stream
}

/// What `stream` has sent once `has` is in it, or it closed.
async fn read_until(stream: &mut tokio::net::TcpStream, has: &str) -> String {
    use tokio::io::AsyncReadExt as _;

    let mut seen = Vec::new();
    let mut part = [0; 4096];
    // For the whole of it: a stream left open keeps sending pings.
    let until = tokio::time::Instant::now() + Duration::from_secs(8);
    while !String::from_utf8_lossy(&seen).contains(has) {
        let read = tokio::time::timeout_at(until, stream.read(&mut part))
            .await
            .unwrap_or_else(|_| panic!("no {has:?} in 8 s"));
        match read {
            // An error and a clean end both end it.
            Ok(0) | Err(_) => break,
            Ok(n) => seen.extend_from_slice(&part[..n]),
        }
    }
    String::from_utf8_lossy(&seen).into_owned()
}

/// A request with a trailer reaches the gateway's hooks in other messages
/// than one without: both are read.
#[tokio::test]
#[ignore]
async fn a_request_with_a_trailer_is_read_like_any_other() {
    let good = unique("good");
    let source = source(&[item("good", &good, "  sign_in: none\n")]).await;
    let env = environment(json!([format!("good@{source}")])).await;
    let key = person().await.key(&env).await;
    let mcp = session_with(&env, &key, &["good"]).await;
    let message = json!({
        "jsonrpc": "2.0", "id": 5, "method": "tools/call",
        "params": {
            "name": "good_whoami", "arguments": {},
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": NEW,
                "io.modelcontextprotocol/clientInfo": { "name": "e2e", "version": "1" },
                "io.modelcontextprotocol/clientCapabilities":
                    { "elicitation": { "form": {}, "url": {} } }
            }
        }
    });
    let mut stream = post_with_trailer(&mcp, &message).await;
    // To the end: the connection closes after the answer.
    let answer = read_until(&mut stream, "no such text").await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    let calls: Vec<String> = upstream_requests(&good)
        .await
        .iter()
        .map(Value::to_string)
        .filter(|r| r.contains("tools/call"))
        .collect();
    assert!(
        !calls.is_empty(),
        "the call never reached the server: {answer}"
    );
    for call in calls {
        assert!(call.contains("elicitation"), "{call}");
        assert!(!call.contains("\\\"url\\\":"), "{call}");
    }
}

/// How long after `cut` the stream ended.
async fn ended_after(mut stream: reqwest::Response, cut: Instant) -> Duration {
    loop {
        match tokio::time::timeout(Duration::from_secs(8), stream.chunk()).await {
            Ok(Ok(Some(_))) => continue,
            // An error and a clean end both end it.
            Ok(_) => return cut.elapsed(),
            Err(_) => panic!("the stream was still open 8 s after the cut"),
        }
    }
}

/// A `tools/call` answered as a stream: everything the server sent the
/// client, and the answer to the call. The client answers each question the
/// server asks with `answer`.
async fn call_streaming(
    mcp: &Mcp,
    tool: &str,
    arguments: Value,
    answer: Value,
) -> (Vec<Value>, Value) {
    let message = json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": { "name": tool, "arguments": arguments }
    });
    let mut response = http()
        .post(endpoint(&mcp.env))
        .bearer_auth(&mcp.token)
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", OLD)
        .header("mcp-method", "tools/call")
        .header("mcp-session-id", mcp.session.as_deref().unwrap())
        .json(&message)
        .send()
        .await
        .unwrap();
    let streamed = response
        .headers()
        .get("content-type")
        .is_some_and(|v| v.to_str().unwrap().starts_with("text/event-stream"));
    if !streamed {
        let body = response.json().await.unwrap_or(Value::Null);
        return (vec![body.clone()], body);
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    let (mut seen, mut buffer) = (Vec::new(), String::new());
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let chunk = tokio::time::timeout(left, response.chunk())
            .await
            .expect("the call went on for 20 s")
            .unwrap();
        let Some(chunk) = chunk else {
            panic!("the stream ended without an answer: {seen:?}");
        };
        buffer.push_str(&String::from_utf8_lossy(&chunk).replace("\r\n", "\n"));
        while let Some(end) = buffer.find("\n\n") {
            let event: String = buffer.drain(..end + 2).collect();
            for line in event.lines() {
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let Ok(sent) = serde_json::from_str::<Value>(data.trim()) else {
                    continue;
                };
                if sent["method"] == "elicitation/create" {
                    let reply = json!({ "jsonrpc": "2.0", "id": sent["id"], "result": answer });
                    let posted = http()
                        .post(endpoint(&mcp.env))
                        .bearer_auth(&mcp.token)
                        .header("accept", "application/json, text/event-stream")
                        .header("mcp-protocol-version", OLD)
                        .header("mcp-session-id", mcp.session.as_deref().unwrap())
                        .json(&reply)
                        .send()
                        .await
                        .unwrap();
                    assert!(posted.status().is_success(), "{}", posted.status());
                }
                seen.push(sent.clone());
                if sent["id"] == 2 && sent["method"].is_null() {
                    return (seen, sent);
                }
            }
        }
    }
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
        let mut mcp = session_with(&env, &key, &["github", "open", "pat"]).await;
        // Claude Code behind a proxy, with copies of what only the gateway
        // may say (plan 6): none reaches a server, and the hook is shown the
        // address the proxy's line names.
        let version = unique("9.8");
        let user_agent = format!("claude-cli/{version} (external, cli)");
        mcp.extra = vec![
            ("x-sekisho-tool", "claude-code"),
            ("user-agent", Box::leak(user_agent.into_boxed_str())),
        ];
        mcp.extra.extend(FORGED_CONTEXT);

        let headers = mcp.whoami("github").await;
        hook_saw_claude_code(&version, "mcp").await;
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

/// A 2026-07-28 client has no session and no GET stream: it listens with a
/// POST, which a quarantine ends like any stream that began with the server.
#[tokio::test]
#[ignore]
async fn quarantine_ends_a_modern_clients_listening_stream() {
    let (bad, good) = (unique("bad"), unique("good"));
    let source = source(&[
        item("bad", &bad, "  sign_in: none\n"),
        item("good", &good, "  sign_in: none\n"),
    ])
    .await;
    let env = environment(json!([format!("bad@{source}"), format!("good@{source}")])).await;
    let key = person().await.key(&env).await;
    let mcp = session_with(&env, &key, &["bad", "good"]).await;
    let stream = listening(&mcp).await;
    let mut trailed = post_with_trailer(
        &mcp,
        &json!({
            "jsonrpc": "2.0", "id": 4, "method": "subscriptions/listen",
            "params": {
                "notifications": { "toolsListChanged": true },
                "_meta": {
                    "io.modelcontextprotocol/protocolVersion": NEW,
                    "io.modelcontextprotocol/clientInfo": { "name": "e2e", "version": "1" },
                    "io.modelcontextprotocol/clientCapabilities": {}
                }
            }
        }),
    )
    .await;
    let ack = read_until(&mut trailed, "subscriptions/acknowledged").await;
    assert!(ack.starts_with("HTTP/1.1 200"), "{ack}");

    let path = format!("/api/v1/catalog/mcp-servers/{source}/bad/quarantine");
    let (s, body) = admin("POST", &path, Some(json!({ "reason": "Leaks data." }))).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let since = Instant::now();
    let after = ended_after(stream, since).await;
    println!("the listening stream ended after {after:?}");
    assert!(after < Duration::from_secs(5), "{after:?}");
    read_until(&mut trailed, "\r\n0\r\n\r\n").await;
    let after = since.elapsed();
    assert!(after < Duration::from_secs(5), "with a trailer: {after:?}");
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
    // Once the hooks have the quarantine too, a refused call says so.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(mcp.call("bad_whoami").await.is_err());

    let (s, body) = admin("DELETE", &path, None).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    session_with(&env, &key, &["bad", "good"])
        .await
        .whoami("bad")
        .await;

    // agentgateway refused the call, for want of such a server; the record
    // says which refusal it was.
    let row = wait_audit_row(&env, "server_quarantined", "mcp").await;
    assert_eq!(row["event"], "access.refused", "{row}");
    assert_eq!(row["actor_kind"], "person", "{row}");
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

// --- Sessions, streams and refusals (task 12) ---

#[tokio::test]
#[ignore]
async fn a_session_belongs_to_the_person_who_made_it() {
    let source = source(&[item("open", &unique("open"), "  sign_in: none\n")]).await;
    let env = environment(json!([format!("open@{source}")])).await;
    let (anna, ben) = (person().await, person().await);
    let (anna_key, ben_key, second) = (
        anna.key(&env).await,
        ben.key(&env).await,
        anna.key(&env).await,
    );
    let mcp = session_with(&env, &anna_key, &["open"]).await;
    session_with(&env, &ben_key, &["open"]).await;
    session_with(&env, &second, &["open"]).await;
    let id = mcp.session.clone().unwrap();
    let (bare, proof) = id.rsplit_once('~').expect("the ID carries its proof");
    // The first character of the proof carries a full six bits.
    let first = proof.chars().next().unwrap();
    let changed = format!(
        "{bare}~{}{}",
        if first == 'a' { 'b' } else { 'a' },
        &proof[1..]
    );

    for (what, key, session) in [
        ("another person's key", &ben_key, id.as_str()),
        ("a changed ID", &anna_key, changed.as_str()),
        ("an ID cut off before its proof", &anna_key, bare),
    ] {
        let mut other = Mcp::new(&env, key);
        other.session = Some(session.to_owned());
        let reply = other.request("tools/list", json!({})).await;
        assert_eq!(
            reply.status,
            StatusCode::NOT_FOUND,
            "{what}: {}",
            reply.body
        );
    }

    // Hers is hers with any key of hers, and it kept working.
    let mut again = Mcp::new(&env, &second);
    again.session = Some(id.clone());
    let reply = again.request("tools/list", json!({})).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    mcp.whoami("open").await;
}

#[tokio::test]
#[ignore]
async fn an_idle_stream_ends_when_its_credential_does() {
    let source = source(&[item("open", &unique("open"), "  sign_in: none\n")]).await;
    let env = environment(json!([format!("open@{source}")])).await;
    let admin_id = {
        let (_, me) = admin("GET", "/api/v1/me", None).await;
        me["id"].as_str().unwrap().to_owned()
    };

    // A coding tool's session ends.
    let anna = person().await;
    let tokens = anna.tool(&env).await;
    let mcp = session_with(&env, &tokens.access, &["open"]).await;
    let stream = idle_stream(&mcp).await;
    let cut = Instant::now();
    tool_sign_out(&tokens).await;
    let ended = ended_after(stream, cut).await;
    println!("a tool's session ended its stream after {ended:?}");
    assert!(ended <= Duration::from_millis(2500), "{ended:?}");

    // A key is revoked.
    let ben = person().await;
    let (key_id, key) = ben.key_with_id(&env).await;
    let mcp = session_with(&env, &key, &["open"]).await;
    let stream = idle_stream(&mcp).await;
    let cut = Instant::now();
    let (s, body) = by(
        &ben.api,
        "POST",
        &format!("/api/v1/me/keys/{key_id}/revoke"),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    let ended = ended_after(stream, cut).await;
    println!("a revoked key ended its stream after {ended:?}");
    assert!(ended <= Duration::from_millis(2500), "{ended:?}");

    // A person is offboarded, which disables them.
    let cleo = person().await;
    let key = cleo.key(&env).await;
    let mcp = session_with(&env, &key, &["open"]).await;
    let stream = idle_stream(&mcp).await;
    let cut = Instant::now();
    let (s, body) = admin(
        "POST",
        &format!("/api/v1/users/{}/offboard", cleo.id),
        Some(json!({ "new_owner": admin_id })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let ended = ended_after(stream, cut).await;
    println!("a disabled person ended their stream after {ended:?}");
    assert!(ended <= Duration::from_millis(2500), "{ended:?}");
}

#[tokio::test]
#[ignore]
async fn a_token_revoked_upstream_gets_a_link_and_connecting_again_fixes_it() {
    let github = unique("github");
    let source = source(&[item(
        "github",
        &format!("{github}/auth-oauth"),
        "  sign_in: oauth\n",
    )])
    .await;
    let env = environment(json!([format!("github@{source}")])).await;
    let anna = person().await;
    let (status, page) = anna.connect(&env, "github").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let tokens = anna.tool(&env).await;
    let mcp = session_with(&env, &tokens.access, &["github"]).await;
    let old = mcp.whoami("github").await["authorization"]
        .as_str()
        .unwrap()
        .to_owned();

    revoke_upstream(old.strip_prefix("Bearer ").unwrap()).await;
    let (reply, said) = mcp.call_said("github_whoami").await;
    // Answered as the tool's own error, with where to go.
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["result"]["isError"], true, "{}", reply.body);
    assert!(
        said.contains("github no longer accepts your sign-in"),
        "{said}"
    );
    let link = link_in(&said).unwrap_or_else(|| panic!("no link: {said}"));
    // Nothing the server or the gateway said gets through.
    assert!(!said.contains("401") && !said.contains("Bearer"), "{said}");

    let (status, page) = anna.connect_via(link).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let new = whoami_when_ready(&env, &tokens.access, "github").await;
    assert_ne!(new["authorization"], old, "a new token");
}

#[tokio::test]
#[ignore]
async fn a_server_that_lists_to_anyone_but_refuses_calls_asks_for_a_sign_in() {
    let (late, keyed) = (unique("late"), unique("keyed"));
    let source = source(&[
        item("late", &format!("{late}/auth-calls"), ""),
        item("keyed", &format!("{keyed}/auth-calls"), ""),
    ])
    .await;
    let env = environment(json!([format!("late@{source}"), format!("keyed@{source}")])).await;

    // A key can't sign in: it is told whose it is to fix, with no link.
    // Sekisho's check of a server that doesn't say it needs a sign-in
    // comes every 30 s, so the first session waits for it.
    let ben = person().await;
    let key = ben.key(&env).await;
    let mcp = session_within(&env, &key, &["keyed", "late"], Duration::from_secs(75)).await;
    let (_, said) = mcp.call_said("keyed_whoami").await;
    assert!(said.contains("a key can't sign in"), "{said}");
    assert!(link_in(&said).is_none(), "{said}");

    // For a person, the first refusal turns sign-in on, and says how to
    // connect.
    let anna = person().await;
    let tokens = anna.tool(&env).await;
    // `keyed` is known to need a sign-in by now, so `connect` is offered.
    let mcp = session_with(&env, &tokens.access, &["late", "sekisho"]).await;
    let (reply, said) = mcp.call_said("late_whoami").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["result"]["isError"], true, "{}", reply.body);
    assert!(said.contains("late"), "{said}");
    let link = link_in(&said).unwrap_or_else(|| panic!("no link: {said}"));
    let (status, page) = anna.connect_via(link).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let headers = whoami_when_ready(&env, &tokens.access, "late").await;
    let token = headers["authorization"].as_str().unwrap();
    assert!(token.starts_with("Bearer at-"), "{token}");
}

#[tokio::test]
#[ignore]
async fn a_server_that_wants_more_access_is_asked_within_the_cap_and_refused_beyond_it() {
    let (within, beyond) = (unique("within"), unique("beyond"));
    let source = source(&[
        item(
            "within",
            &format!("{within}/auth-calls/scope-write"),
            "  sign_in: oauth\n  oauth_scopes: [read, write]\n",
        ),
        item(
            "beyond",
            &format!("{beyond}/auth-calls/scope-write"),
            "  sign_in: oauth\n  oauth_scopes: [read]\n",
        ),
    ])
    .await;
    let env = environment(json!([
        format!("within@{source}"),
        format!("beyond@{source}")
    ]))
    .await;
    let anna = person().await;
    // Connected with `read` only, though more was asked for.
    oauth_control(json!({ "grantScope": "read" })).await;
    let a = anna.connect(&env, "within").await;
    let b = anna.connect(&env, "beyond").await;
    oauth_control(json!({ "grantScope": null })).await;
    assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK), "{a:?} {b:?}");
    let tokens = anna.tool(&env).await;
    let mcp = session_with(&env, &tokens.access, &["beyond", "within"]).await;

    // Within the cap: what it needs, and a link to give it.
    let (_, said) = mcp.call_said("within_whoami").await;
    assert!(
        said.contains("needs more access than you gave it: write"),
        "{said}"
    );
    let link = link_in(&said).unwrap_or_else(|| panic!("no link: {said}"));
    let (status, page) = anna.connect_via(link).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    whoami_when_ready(&env, &tokens.access, "within").await;

    // Beyond it: said so, to the admin it is for, and no link.
    let mcp = session_with(&env, &tokens.access, &["beyond", "within"]).await;
    let (reply, said) = mcp.call_said("beyond_whoami").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        said.contains("more access than Sekisho may give it: write (the most allowed: read)"),
        "{said}"
    );
    assert!(link_in(&said).is_none(), "{said}");
}

/// The same end to end for the audit: the server's answer is recorded, not
/// the 200 the client reads, and the request beyond the cap is an event.
#[tokio::test]
#[ignore]
async fn a_step_up_beyond_the_cap_is_recorded() {
    let name = unique("capped");
    let source = source(&[item(
        "capped",
        &format!("{name}/auth-calls/scope-write"),
        "  sign_in: oauth\n  oauth_scopes: [read]\n",
    )])
    .await;
    let env = environment(json!([format!("capped@{source}")])).await;
    let anna = person().await;
    oauth_control(json!({ "grantScope": "read" })).await;
    let connected = anna.connect(&env, "capped").await;
    oauth_control(json!({ "grantScope": null })).await;
    assert_eq!(connected.0, StatusCode::OK, "{connected:?}");
    let tokens = anna.tool(&env).await;
    let mcp = session_with(&env, &tokens.access, &["capped"]).await;
    let (reply, said) = mcp.call_said("capped_whoami").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(said.contains("more access than Sekisho"), "{said}");

    let events = wait_audit_events(&env, "mcp.scope_beyond_cap", 1).await;
    assert_eq!(events.len(), 1, "{events:#?}");
    assert_eq!(events[0]["actor_id"], anna.id.to_string(), "{events:#?}");
    assert_eq!(events[0]["outcome"], "failure", "{events:#?}");
    assert_eq!(events[0]["reason"], "scope_beyond_cap", "{events:#?}");
    let calls = wait_tool_calls(&env, 1).await;
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert_eq!(calls[0]["target_name"], "capped", "{calls:#?}");
    assert_eq!(calls[0]["client_status"], 200, "{calls:#?}");
    assert_eq!(calls[0]["upstream_status"], 403, "{calls:#?}");
    assert_eq!(calls[0]["error_type"], "403", "{calls:#?}");
    assert_eq!(calls[0]["outcome"], "failure", "{calls:#?}");
}

/// A `tools/call` crosses the public route and the private one, and is one
/// record, under the ID the public route's guard made (D373). A client's own
/// ID is not used, and no other server is told the real one.
#[tokio::test]
#[ignore]
async fn one_record_per_tool_call_across_the_two_hops() {
    let name = unique("recorded");
    let source = source(&[item("recorded", &name, "  sign_in: none\n")]).await;
    let env = environment(json!([format!("recorded@{source}")])).await;
    let ana = person().await;
    let (key_id, key) = ana.key_with_id(&env).await;
    let mut mcp = session_with(&env, &key, &["recorded"]).await;
    mcp.extra = vec![
        ("x-sekisho-request", FORGED_ID),
        ("x-sekisho-tool", "codex"),
    ];
    let marker = unique("said-to-the-tool").replace('-', "");
    let echo = json!({ "name": "recorded_echo", "arguments": { "text": marker } });
    let old = mcp.request("tools/call", echo.clone()).await;
    assert_eq!(said(&old), marker, "{}", old.body);
    wait_tool_calls(&env, 1).await;
    mcp.session = None;
    let new = mcp.modern("tools/call", echo).await;
    assert_eq!(said(&new), marker, "{}", new.body);
    wait_tool_calls(&env, 2).await;
    // A second record of either would have come by now.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let rows = wait_tool_calls(&env, 2).await;
    // Nor is there one of the session's start and its lists.
    assert_eq!(rows.len(), 2, "{rows:#?}");
    for row in &rows {
        assert_eq!(row["kind"], "mcp", "{row}");
        assert_eq!(row["mcp_method"], "tools/call", "{row}");
        assert_eq!(row["mcp_tool"], "echo", "{row}");
        assert_eq!(row["target_kind"], "mcp_server", "{row}");
        assert_eq!(row["target_name"], "recorded", "{row}");
        assert_eq!(row["actor_id"], ana.id.to_string(), "{row}");
        assert_eq!(row["credential_id"], key_id, "{row}");
        assert_eq!(row["tool_name"], "codex", "{row}");
        assert_eq!(row["client_status"], 200, "{row}");
        assert_eq!(row["upstream_status"], 200, "{row}");
        assert_eq!(row["outcome"], "success", "{row}");
        assert_eq!(row["parent_request_id"], Value::Null, "{row}");
        let id = row["request_id"].as_str().expect("a request ID");
        assert_eq!(id.len(), 32, "{row}");
        assert_ne!(id, FORGED_ID);
    }
    assert_ne!(rows[0]["request_id"], rows[1]["request_id"]);
    let received = upstream_requests(&name).await;
    assert!(!received.is_empty());
    for request in &received {
        assert!(
            request["headers"].get("x-sekisho-request").is_none(),
            "{request}"
        );
    }
    assert_nowhere_in_the_database(&marker, &env);
}

const FORGED_ID: &str = "ffffffffffffffffffffffffffffffff";

/// A client that leaves in the middle of a call: the call is recorded, and
/// how it went is unknown, whatever status the answer began with.
#[tokio::test]
#[ignore]
async fn a_tool_call_whose_client_leaves_is_unknown() {
    let name = unique("left");
    let source = source(&[item("left", &name, "  sign_in: none\n")]).await;
    let env = environment(json!([format!("left@{source}")])).await;
    let ana = person().await;
    let key = ana.key(&env).await;
    let mut mcp = session_with(&env, &key, &["left"]).await;
    // It answers after 20 s, and the client goes after two.
    let slow = json!({ "name": "left_slow", "arguments": { "steps": 4 } });
    for (n, era) in [OLD, NEW].into_iter().enumerate() {
        let call = async {
            if era == OLD {
                mcp.request("tools/call", slow.clone()).await
            } else {
                mcp.modern("tools/call", slow.clone()).await
            }
        };
        let left = tokio::time::timeout(Duration::from_secs(2), call).await;
        assert!(left.is_err(), "{era}: the call ended first");
        let gone = Instant::now();
        let rows = wait_tool_calls(&env, n + 1).await;
        assert!(
            gone.elapsed() < Duration::from_secs(10),
            "{era}: recorded only when the server was done"
        );
        assert_eq!(rows.len(), n + 1, "{era}: {rows:#?}");
        assert_eq!(rows[n]["outcome"], "unknown", "{era}: {rows:#?}");
        assert_eq!(rows[n]["mcp_tool"], "slow", "{era}: {rows:#?}");
        mcp.session = None;
    }
}

/// `tool` called on both protocols: the record of each call, in order.
async fn recorded_on_both(env: &str, mut mcp: Mcp, tool: &str) -> Vec<Value> {
    let params = json!({ "name": tool, "arguments": {} });
    let old = mcp.request("tools/call", params.clone()).await;
    println!("{OLD}: {} {}", old.status, old.body);
    wait_tool_calls(env, 1).await;
    mcp.session = None;
    let new = mcp.modern("tools/call", params).await;
    println!("{NEW}: {} {}", new.status, new.body);
    let rows = wait_tool_calls(env, 2).await;
    assert_eq!(rows.len(), 2, "{rows:#?}");
    rows
}

/// A server that breaks the connection in the middle of its answer: the
/// gateway ends the answer with an error of its own, which the server never
/// gave. Its 200 did come.
#[tokio::test]
#[ignore]
async fn a_tool_call_whose_server_breaks_off_is_unknown() {
    let name = unique("breaks");
    let path = format!("{name}/breaks-off");
    let source = source(&[item("breaks", &path, "  sign_in: none\n")]).await;
    let env = environment(json!([format!("breaks@{source}")])).await;
    let key = person().await.key(&env).await;
    let mcp = session_with(&env, &key, &["breaks"]).await;
    for row in recorded_on_both(&env, mcp, "breaks_whoami").await {
        assert_eq!(row["target_name"], "breaks", "{row}");
        assert_eq!(row["outcome"], "unknown", "{row}");
        assert_eq!(row["jsonrpc_code"], Value::Null, "{row}");
        assert_eq!(row["error_type"], Value::Null, "{row}");
        assert_eq!(row["client_status"], 200, "{row}");
        assert_eq!(row["upstream_status"], 200, "{row}");
    }
}

/// A listed server that is down gave no answer, so no status either: what the
/// client is told is the gateway's.
#[tokio::test]
#[ignore]
async fn a_tool_call_to_a_server_that_is_down_is_unknown() {
    let up = unique("up");
    // Nothing listens there.
    let down = item("down", "down", "  sign_in: none\n").replace(UPSTREAM, "mock-model:9");
    let source = source(&[item("up", &up, "  sign_in: none\n"), down]).await;
    let env = environment(json!([format!("up@{source}"), format!("down@{source}")])).await;
    let key = person().await.key(&env).await;
    // Its tools aren't listed, but the server is in the same config.
    let mcp = session_with(&env, &key, &["up"]).await;
    for row in recorded_on_both(&env, mcp, "down_whoami").await {
        assert_eq!(row["target_name"], "down", "{row}");
        assert_eq!(row["mcp_tool"], "whoami", "{row}");
        assert_eq!(row["outcome"], "unknown", "{row}");
        assert_eq!(row["jsonrpc_code"], Value::Null, "{row}");
        assert_eq!(row["error_type"], Value::Null, "{row}");
        assert_eq!(row["client_status"], 500, "{row}");
        assert_eq!(row["upstream_status"], Value::Null, "{row}");
    }
}

/// What the mock's authorization server was asked for, in order.
async fn authorizations() -> Vec<Value> {
    http()
        .get(format!("{MOCK}/upstream-oauth/log"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// The tokens the mock's authorization server was asked to revoke, in order,
/// each with whether it was live.
async fn revoked() -> Vec<Value> {
    http()
        .get(format!("{MOCK}/upstream-oauth/revoked"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// What the mock server at `path` answers an `initialize` that carries
/// `token`, called by the host Sekisho knows it by.
async fn upstream_answers(path: &str, token: &str) -> StatusCode {
    http()
        .post(format!("{MOCK}/mcp/{path}"))
        .header("host", UPSTREAM)
        .bearer_auth(token)
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", OLD)
        .json(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": OLD, "capabilities": {},
                "clientInfo": { "name": "e2e", "version": "1" } }
        }))
        .send()
        .await
        .unwrap()
        .status()
}

/// 9.7: a server that grants more than Sekisho asked for is refused, its
/// tokens are ended at the server, and nothing of what it granted is kept.
#[tokio::test]
#[ignore]
async fn a_server_that_grants_more_than_was_asked_is_refused_and_nothing_is_kept() {
    let greedy = unique("greedy");
    let source = source(&[item(
        "greedy",
        &format!("{greedy}/auth-oauth"),
        "  sign_in: oauth\n  oauth_scopes: [read]\n",
    )])
    .await;
    let env = environment(json!([format!("greedy@{source}")])).await;
    let anna = person().await;

    let ended = revoked().await.len();
    oauth_control(json!({ "grantScope": "read write admin" })).await;
    let (status, page) = anna.connect(&env, "greedy").await;
    oauth_control(json!({ "grantScope": null })).await;
    // What it granted was ended at the server at once.
    let after = revoked().await;
    assert!(
        after[ended..].iter().any(|t| t["live"] == true),
        "no live token was revoked: {after:?}"
    );
    println!("the page after a server granted too much: {status} {page}");
    assert!(
        !page.to_lowercase().contains("connected") || page.to_lowercase().contains("not connected"),
        "{status} {page}"
    );

    // No connection, so no call carries a token, and the person is offered a link.
    let (s, list) = by(&anna.api, "GET", "/api/v1/me/connections", None).await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .all(|c| c["server"] != "greedy"),
        "{list}"
    );
    let tokens = anna.tool(&env).await;
    // Only Sekisho's own server (the connect tool) is listed: greedy is not.
    let mcp = session_within(&env, &tokens.access, &["sekisho"], Duration::from_secs(60)).await;
    let before = upstream_requests(&greedy).await.len();
    let (_, said) = mcp
        .call_with("sekisho_connect", json!({ "server": "greedy" }))
        .await;
    println!("what connect said: {said}");
    assert!(
        link_in(&said).is_some(),
        "connect gave no link to connect with: {said}"
    );
    assert_eq!(upstream_requests(&greedy).await.len(), before);
    assert!(
        upstream_requests(&greedy)
            .await
            .iter()
            .all(|r| r["headers"]["authorization"].is_null()),
        "a request carried a token"
    );
}

/// 9.7: narrowing a cap ends the wider connection. The next call neither
/// uses the wider token nor reaches the server, and connecting again asks
/// for no more than the new cap.
#[tokio::test]
#[ignore]
async fn narrowing_a_cap_stops_the_wider_token_at_the_next_call() {
    let capped = unique("capped");
    let source = source(&[item(
        "capped",
        &format!("{capped}/auth-oauth"),
        "  sign_in: oauth\n  oauth_scopes: [read, write]\n",
    )])
    .await;
    let env = environment(json!([format!("capped@{source}")])).await;
    let anna = person().await;
    let (status, page) = anna.connect(&env, "capped").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let tokens = anna.tool(&env).await;
    let wider = whoami_when_ready(&env, &tokens.access, "capped").await;
    let given = wider["authorization"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(given.starts_with("Bearer "), "{wider}");
    let wide_token = given.trim_start_matches("Bearer ").to_owned();
    let path = format!("{capped}/auth-oauth");
    assert_eq!(upstream_answers(&path, &wide_token).await, StatusCode::OK);
    let asked = authorizations().await;
    let first = asked.last().unwrap()["scope"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        first.split_whitespace().any(|s| s == "write"),
        "the first sign-in asked for {first:?}"
    );

    // The environment narrows to `read`.
    save_environment(
        &env,
        json!([{ "server": format!("capped@{source}"), "scopes": ["read"] }]),
    )
    .await;
    let start = Instant::now();
    let refused = loop {
        let mut mcp = Mcp::new(&env, &tokens.access);
        if mcp.initialize().await.is_ok() {
            // A change that arrives between the requests ends this session.
            let reply = mcp.request("tools/list", json!({})).await;
            if reply.status == StatusCode::OK {
                let listed = names(&reply.body["result"]["tools"]);
                if !listed.iter().any(|t| t == "capped_whoami") {
                    break format!("not listed: {listed:?}");
                }
                let (_, said) = mcp.call_said("capped_whoami").await;
                if link_in(&said).is_some() {
                    break said;
                }
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the wider token still works after the cap was narrowed"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    println!("after narrowing: {refused}");

    // The wider token is ended at the server too: Sekisho revokes what it
    // retired on its next round, within 30 s.
    let start = Instant::now();
    while upstream_answers(&path, &wide_token).await != StatusCode::UNAUTHORIZED {
        assert!(
            start.elapsed() < Duration::from_secs(75),
            "the wider token still works at the server"
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    // The wider token reached the server no more. (Its calls before are on
    // the log; the last one before the change is the latest with it.)
    let after_narrowing = upstream_requests(&capped).await.len();
    let mut mcp = Mcp::new(&env, &tokens.access);
    if mcp.initialize().await.is_ok() {
        let _ = mcp.call_said("capped_whoami").await;
    }
    assert_eq!(
        upstream_requests(&capped).await.len(),
        after_narrowing,
        "a call reached the server on the wider connection"
    );

    // Connecting again asks for the new cap only.
    let (status, page) = anna.connect(&env, "capped").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let again = authorizations().await;
    let last = again.last().unwrap()["scope"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        last.split_whitespace().any(|s| s == "read")
            && !last.split_whitespace().any(|s| s == "write"),
        "the second sign-in asked for {last:?}"
    );
    let narrow = whoami_when_ready(&env, &tokens.access, "capped").await;
    assert_ne!(
        narrow["authorization"], wider["authorization"],
        "the wider token came back"
    );
}

#[tokio::test]
#[ignore]
async fn an_expired_token_with_no_refresh_token_gives_a_link_not_a_400() {
    let github = unique("github");
    let source = source(&[item(
        "github",
        &format!("{github}/auth-oauth"),
        "  sign_in: oauth\n",
    )])
    .await;
    let env = environment(json!([format!("github@{source}")])).await;
    let anna = person().await;
    oauth_control(json!({ "lifetimeSeconds": 8, "noRefreshToken": true })).await;
    let connected = anna.connect(&env, "github").await;
    let since = Instant::now();
    oauth_control(json!({ "lifetimeSeconds": 3600, "noRefreshToken": false })).await;
    assert_eq!(connected.0, StatusCode::OK, "{connected:?}");
    let tokens = anna.tool(&env).await;
    let mcp = session_with(&env, &tokens.access, &["github"]).await;
    mcp.whoami("github").await;

    // Past its end, with nothing to renew it.
    let wait = Duration::from_secs(10).saturating_sub(since.elapsed());
    tokio::time::sleep(wait).await;
    let (reply, said) = mcp.call_said("github_whoami").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(said.contains("needs you to sign in again"), "{said}");
    // The server never got the call: the failure is the gateway's.
    let rows = wait_tool_calls(&env, 2).await;
    let failed = rows.last().unwrap();
    assert_eq!(failed["outcome"], "failure", "{failed}");
    assert_eq!(failed["error_type"], "400", "{failed}");
    assert_eq!(failed["client_status"], 200, "{failed}");
    assert_eq!(failed["upstream_status"], Value::Null, "{failed}");
    let link = link_in(&said).unwrap_or_else(|| panic!("no link: {said}"));
    let (status, page) = anna.connect_via(link).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    whoami_when_ready(&env, &tokens.access, "github").await;
}

#[tokio::test]
#[ignore]
async fn a_server_cannot_send_a_client_to_a_web_page() {
    let ask = unique("ask");
    let source = source(&[item("ask", &ask, "  sign_in: none\n")]).await;
    let env = environment(json!([format!("ask@{source}")])).await;
    let anna = person().await;
    let key = anna.key(&env).await;
    session_with(&env, &key, &["ask"]).await;
    let mut mcp = Mcp::new(&env, &key);
    mcp.capabilities = json!({ "elicitation": { "form": {}, "url": {} } });
    mcp.initialize().await.unwrap();

    // The gateway gave the server no URL mode to ask in.
    let hello: Vec<Value> = upstream_requests(&ask)
        .await
        .iter()
        .filter_map(|r| serde_json::from_str::<Value>(r["body"].as_str()?).ok())
        .filter(|b| b["method"] == "initialize")
        .collect();
    assert!(!hello.is_empty(), "no initialize reached the server");
    for sent in &hello {
        let declared = &sent["params"]["capabilities"]["elicitation"];
        assert!(declared.get("url").is_none(), "{sent}");
    }

    // A question in a form reaches the client, and its answer the server.
    let accepted = json!({ "action": "accept", "content": { "branch": "main" } });
    let (seen, result) =
        call_streaming(&mcp, "ask_ask", json!({ "mode": "form" }), accepted.clone()).await;
    let asked: Vec<&Value> = seen
        .iter()
        .filter(|m| m["method"] == "elicitation/create")
        .collect();
    assert_eq!(asked.len(), 1, "{seen:?}");
    assert_eq!(asked[0]["params"]["message"], "Which branch?", "{seen:?}");
    let reply = Reply {
        status: StatusCode::OK,
        retry_after: None,
        session: None,
        body: result.clone(),
    };
    assert_eq!(said(&reply), "the client answered: accept", "{result}");

    // A page to open never arrives, however the server asks.
    for mode in ["url", "url-error"] {
        let (seen, result) =
            call_streaming(&mcp, "ask_ask", json!({ "mode": mode }), accepted.clone()).await;
        let everything = Value::Array(seen).to_string();
        assert!(
            !everything.contains("example.com/connect"),
            "{mode}: {everything}"
        );
        assert!(
            !everything.contains("\"mode\":\"url\""),
            "{mode}: {everything}"
        );
        assert!(!result.to_string().contains("-32042"), "{mode}: {result}");
    }
}

/// agentgateway forwards a server's error status and redirect as they are,
/// and names in an answer that Sekisho's parser keeps for itself: none of
/// them gets a page, or the client, past Sekisho.
#[tokio::test]
#[ignore]
async fn a_server_cannot_get_round_the_ban_on_web_pages() {
    let ask = unique("ask");
    let moved = unique("moved");
    let pushes = unique("pushes");
    let busy = unique("busy");
    let source = source(&[
        item("ask", &ask, "  sign_in: none\n"),
        item("moved", &format!("{moved}/moved"), "  sign_in: none\n"),
        item(
            "pushes",
            &format!("{pushes}/pushes-a-page"),
            "  sign_in: none\n",
        ),
        item("busy", &format!("{busy}/busy"), "  sign_in: none\n"),
    ])
    .await;
    let env = environment(json!([
        format!("ask@{source}"),
        format!("moved@{source}"),
        format!("pushes@{source}"),
        format!("busy@{source}")
    ]))
    .await;
    let key = person().await.key(&env).await;
    let mcp = session_with(&env, &key, &["ask", "busy", "moved", "pushes"]).await;

    // An error status with the request in its body, said to be HTML.
    let (reply, said) = mcp.call_said("pushes_whoami").await;
    assert!(said.contains("open a web page"), "{} {said}", reply.status);
    assert!(!reply.body.to_string().contains("example.com/connect"));

    // An error said to be compressed: the client is told when to try again.
    let (reply, said) = mcp.call_said("busy_whoami").await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS, "{said}");
    assert_eq!(reply.retry_after.as_deref(), Some("7"), "{said}");
    assert!(said.contains("couldn't get an answer"), "{said}");
    // The gateway asks each server for an answer that isn't. Sekisho's own
    // probe of the server's tools, which may come at any time, needn't.
    let mut asked = upstream_requests(&busy).await;
    asked.retain(|request| request["headers"]["user-agent"] != "sekisho");
    assert!(
        !asked.is_empty(),
        "nothing the gateway sent reached the server"
    );
    for request in &asked {
        assert_eq!(
            request["headers"]["accept-encoding"], "identity",
            "{request}"
        );
    }

    // A redirect a client would follow, past the gateway.
    let (reply, said) = mcp.call_said("moved_whoami").await;
    assert_eq!(reply.status, StatusCode::BAD_GATEWAY, "{said}");

    // A request for input under a name the hooks can't parse.
    let params = json!({
        "name": "ask_ask", "arguments": { "mode": "url-hidden" },
        "_meta": {
            "io.modelcontextprotocol/protocolVersion": NEW,
            "io.modelcontextprotocol/clientInfo": { "name": "e2e", "version": "1" },
            "io.modelcontextprotocol/clientCapabilities": { "elicitation": { "form": {} } }
        }
    });
    let reply = Mcp::new(&env, &key)
        .post(NEW, "tools/call", params, 3)
        .await;
    println!(
        "a request the hooks can't read: {} {}",
        reply.status, reply.body
    );
    let body = reply.body.to_string();
    assert!(!body.contains("example.com/connect"), "{body}");
    assert!(
        body.contains("couldn't get an answer"),
        "{} {body}",
        reply.status
    );

    // A task whose state asks for it, which a client polls for.
    let tasks = json!({
        "io.modelcontextprotocol/protocolVersion": NEW,
        "io.modelcontextprotocol/clientInfo": { "name": "e2e", "version": "1" },
        "io.modelcontextprotocol/clientCapabilities": {
            "extensions": { "io.modelcontextprotocol/tasks": {} }
        }
    });
    let client = Mcp::new(&env, &key);
    for (mode, told) in [("url", "open a web page"), ("none", "done")] {
        let params = json!({ "name": "ask_task", "arguments": { "mode": mode }, "_meta": tasks });
        let made = client.post(NEW, "tools/call", params, 4).await;
        let id = &made.body["result"]["taskId"];
        assert!(id.is_string(), "{mode}: {} {}", made.status, made.body);
        let mut client = Mcp::new(&env, &key);
        client.extra = vec![("mcp-name", id.as_str().unwrap().to_owned().leak())];
        let params = json!({ "taskId": id, "_meta": tasks });
        let state = client.post(NEW, "tasks/get", params, 5).await;
        let body = state.body.to_string();
        assert!(body.contains(told), "{mode}: {} {body}", state.status);
        assert!(!body.contains("example.com/connect"), "{mode}: {body}");
    }

    for server in [&ask, &moved, &pushes, &busy] {
        assert!(
            upstream_requests(server)
                .await
                .iter()
                .any(|r| r.to_string().contains("tools/call")),
            "{server} was never called"
        );
    }
}

// --- When Sekisho's hooks can't be reached ---

fn is_public_mcp_route(name: &str) -> bool {
    name.starts_with("mcp-") && !name.ends_with("-inner")
}

#[tokio::test]
#[ignore]
async fn an_mcp_endpoint_stays_closed_when_the_hooks_may_fail_open() {
    let open = unique("open");
    let source = source(&[item("open", &open, "  sign_in: none\n")]).await;
    let env = environment(json!([format!("open@{source}")])).await;
    let key = person().await.key(&env).await;
    session_with(&env, &key, &["open"]).await;

    let _restore = RestoreSekisho;
    assert!(recreate_sekisho("authz,extproc"), "recreating sekisho");

    // The setting took effect on the model routes and not on MCP.
    let config = config_where_models("extProc", "failOpen").await;
    config_where_models("extAuthz", "allow").await;
    for (hook, closed) in [("extAuthz", "deny"), ("extProc", "failClosed")] {
        let modes = failure_modes(&config, hook);
        let mcp: Vec<_> = modes
            .iter()
            .filter(|(name, _)| is_public_mcp_route(name))
            .collect();
        assert!(!mcp.is_empty(), "no MCP route has {hook}");
        for (name, mode) in mcp {
            assert_eq!(mode, closed, "{name}'s {hook}");
        }
    }

    // With Sekisho there, MCP works as before.
    let mcp = session_with(&env, &key, &["open"]).await;
    mcp.whoami("open").await;

    // With Sekisho gone, nothing is let through, and no server is called.
    // Counted once both replicas are gone: until then either asks this server
    // for its tool list every few seconds (D339).
    assert!(stop_sekisho(), "stopping sekisho");
    tokio::time::sleep(Duration::from_secs(1)).await;
    let before = upstream_requests(&open).await.len();
    let tries = [
        ("a new session", None),
        ("a call in the old one", mcp.session.clone()),
    ];
    for (what, session) in tries {
        let method = if session.is_some() {
            "tools/call"
        } else {
            "initialize"
        };
        let mut request = http()
            .post(endpoint(&env))
            .bearer_auth(&key)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", OLD)
            .header("mcp-method", method)
            .json(&json!({
                "jsonrpc": "2.0", "id": 1, "method": method,
                "params": { "name": "open_whoami", "arguments": {},
                    "protocolVersion": OLD, "capabilities": {},
                    "clientInfo": { "name": "e2e", "version": "1" } }
            }));
        if let Some(session) = session {
            request = request.header("mcp-session-id", session);
        }
        let response = request.send().await.expect("the gateway answers");
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        assert!(
            status.is_client_error() || status.is_server_error(),
            "{what} got {status}: {body}"
        );
    }
    let after = upstream_requests(&open).await;
    assert_eq!(
        after.len(),
        before,
        "a request reached the server: {:?}",
        after.get(before..)
    );

    // Back as the stack had it: closed everywhere, and working.
    assert!(recreate_sekisho(""), "restoring sekisho");
    config_where_models("extProc", "failClosed").await;
    config_where_models("extAuthz", "deny").await;
    session_with(&env, &key, &["open"]).await;
}

// --- MCP's authorization rules: consent first, and a secret only where it belongs ---

/// What the mock servers and authorization server have heard: a server's
/// requests, and the authorizations given. Nothing else of the mock's moves
/// by itself, so a count that stays is nothing asked.
async fn heard(servers: &[&str]) -> Vec<usize> {
    let mut counts = vec![authorizations().await.len()];
    for server in servers {
        counts.push(upstream_requests(server).await.len());
    }
    counts
}

/// MCP's consent order: a tool's sign-in reaches no server and no server's
/// authorization server before the person approves, whether they approve,
/// deny, or go on without connecting anything. Only connecting asks.
#[tokio::test]
#[ignore]
async fn nothing_is_asked_of_a_server_before_the_person_approves() {
    let (gated, open) = (unique("gated"), unique("open"));
    let source = source(&[
        item(
            "gated",
            &format!("{gated}/auth-oauth"),
            "  sign_in: oauth\n",
        ),
        item("open", &open, "  sign_in: none\n"),
    ])
    .await;
    let env = environment(json!([format!("gated@{source}"), format!("open@{source}")])).await;
    let anna = person().await;
    // Only the server that needs a sign-in is counted: Sekisho itself asks one
    // that needs none for its tool list, every few seconds in this stack, with
    // no person's credential (D339), and that is not what a sign-in does.
    let servers = [gated.as_str()];
    let start = heard(&servers).await;

    // The tool's browser, signed in, at the page that asks to approve it.
    let mut authorize = Url::parse(&format!("{ADMIN}/oauth/authorize")).unwrap();
    authorize
        .query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", TOOL)
        .append_pair("redirect_uri", TOOL_REDIRECT)
        .append_pair("state", "e2e-consent")
        // The challenge of RFC 7636's appendix B: the code is never redeemed.
        .append_pair(
            "code_challenge",
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
        )
        .append_pair("code_challenge_method", "S256")
        .append_pair("resource", &endpoint(&env));
    let mut browser = Browser::new();
    let first = browser.get_when_ready(&authorize).await;
    let arrival = browser
        .through_dex(
            first,
            authorize.clone(),
            &anna.email,
            &anna.password,
            is_tool_callback,
        )
        .await
        .unwrap();
    let Arrival::Page(status, page) = arrival else {
        panic!("the tool was sent back before it was approved");
    };
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains(&anna.email) && page.contains(&env), "{page}");
    assert_eq!(heard(&servers).await, start, "asked before any decision");

    // Denied: the tool is told so, and still nothing has been asked.
    let sekisho = Url::parse(ADMIN).unwrap();
    let action = sekisho.join(&form_action(&page).unwrap()).unwrap();
    let csrf = hidden(&page, "csrf").unwrap();
    let denied = browser
        .post(action.as_str(), &[("decision", "deny"), ("csrf", &csrf)])
        .await;
    assert_eq!(denied.status(), StatusCode::FOUND);
    let back = denied.headers()["location"].to_str().unwrap().to_owned();
    assert!(
        back.starts_with(TOOL_REDIRECT) && back.contains("error=access_denied"),
        "{back}"
    );
    assert!(!back.contains("code="), "{back}");
    assert_eq!(heard(&servers).await, start, "asked after a denial");

    // Approved, and on past the page of accounts to connect, with none
    // connected: the tool has its tokens, and still nothing has been asked.
    let tokens = anna.tool(&env).await;
    assert!(!tokens.access.is_empty());
    assert_eq!(heard(&servers).await, start, "asked by a sign-in");

    // Connecting is what asks, as the control that the counts can move.
    let (status, page) = anna.connect(&env, "gated").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(heard(&servers).await[0] > start[0], "the log never moves");
}

/// A client an admin registered goes only to the authorization server it was
/// registered at. Where the server's metadata now names another, the sign-in
/// is refused before anything is sent there.
#[tokio::test]
#[ignore]
async fn a_server_that_names_another_issuer_never_gets_an_admins_secret() {
    let moved = unique("moved");
    let source = source(&[item(
        "moved",
        &format!("{moved}/auth-oauth"),
        "  sign_in: oauth\n",
    )])
    .await;
    let env = environment(json!([format!("moved@{source}")])).await;
    let anna = person().await;
    let secret = unique("admin-secret");
    let path = format!("/api/v1/catalog/mcp-servers/{source}/moved/oauth-client");
    let (status, body) = admin(
        "PUT",
        &path,
        Some(json!({
            "issuer": "https://auth.old.example.com",
            "client_id": "admin-client",
            "client_secret": secret,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains(&secret), "{body}");

    // The mock's metadata names its own issuer, not the one the client is for.
    let before = heard(&[moved.as_str()]).await;
    let link = anna.link(&env, "moved").await;
    let mut browser = Browser::new();
    let first = browser.get_when_ready(&link).await;
    let arrival = browser
        .through_dex(first, link, &anna.email, &anna.password, |u| {
            u.host_str() == Some("mock-model")
        })
        .await
        .unwrap();
    let Arrival::Page(status, page) = arrival else {
        panic!("the person was sent to an authorization server the client isn't for");
    };
    assert!(!status.is_success(), "{status} {page}");
    assert!(page.contains("auth.old.example.com"), "{page}");
    assert!(!page.contains(&secret), "{page}");
    // No authorization was asked for, and the server was not called with one.
    assert_eq!(authorizations().await.len(), before[0]);
    let seen = upstream_requests(&moved).await;
    assert!(
        seen.iter().all(|r| r["headers"]["authorization"].is_null()),
        "{seen:?}"
    );

    // Taking the client away lets the person connect, as a control.
    let (status, body) = admin("DELETE", &path, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, page) = anna.connect(&env, "moved").await;
    assert_eq!(status, StatusCode::OK, "{page}");
}

// --- Two gateways, and one on an old config ---

/// Calls `tool` until it answers: a gateway that was just restarted, or has
/// just read a change, takes a moment.
async fn answers_within(mcp: &Mcp, tool: &str, patience: Duration) -> String {
    let start = Instant::now();
    loop {
        let tried = tokio::time::timeout(Duration::from_secs(5), mcp.call(tool)).await;
        match tried {
            Ok(Ok(text)) => return text,
            Ok(Err(e)) => assert!(
                start.elapsed() < patience,
                "{tool} never answered through {}: {e}",
                mcp.base
            ),
            Err(_) => assert!(
                start.elapsed() < patience,
                "{tool} never answered through {}: it hung",
                mcp.base
            ),
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// Risk 10: a session opened through one gateway works through another with
/// the same config and session key, and through the first once it restarted.
/// The server's own session follows: its count goes on from where it was.
#[tokio::test]
#[ignore]
async fn a_session_opened_through_one_gateway_works_through_the_other_also_after_a_restart() {
    let open = unique("open");
    let source = source(&[item("open", &open, "  sign_in: none\n")]).await;
    let env = environment(json!([format!("open@{source}")])).await;
    let key = person().await.key(&env).await;

    let first = session_with(&env, &key, &["open"]).await;
    assert_eq!(first.call("open_count").await.as_deref(), Ok("1"));
    // The second gateway reads the same file, a moment after the first.
    let second = first.through(GATEWAY_2);
    assert_eq!(
        answers_within(&second, "open_count", Duration::from_secs(30)).await,
        "2",
        "the server's session did not follow it to the other gateway"
    );
    assert_eq!(first.call("open_count").await.as_deref(), Ok("3"));

    // A session begun through the second works through the first.
    let mut other = Mcp::new(&env, &key).through(GATEWAY_2);
    other
        .initialize()
        .await
        .expect("a session on the second gateway");
    assert_eq!(other.call("open_count").await.as_deref(), Ok("1"));
    assert_eq!(
        other.through(GATEWAY).call("open_count").await.as_deref(),
        Ok("2")
    );

    // The first gateway restarts: both sessions go on, through either.
    compose(&["restart", "agentgateway"]);
    let start = Instant::now();
    while http().get(GATEWAY).send().await.is_err() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the first gateway never came back"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    assert_eq!(
        answers_within(&first, "open_count", Duration::from_secs(60)).await,
        "4"
    );
    assert_eq!(second.call("open_count").await.as_deref(), Ok("5"));
    assert_eq!(
        answers_within(
            &other.through(GATEWAY),
            "open_count",
            Duration::from_secs(30)
        )
        .await,
        "3"
    );
    assert_eq!(other.call("open_count").await.as_deref(), Ok("4"));
}

/// Starts the gateway agent again if the test fails with it stopped.
struct RestoreGatewayAgent;

impl Drop for RestoreGatewayAgent {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../e2e/docker-compose.yml");
            let _ = Command::new("docker")
                .args(["compose", "-f", file, "start", "gateway-agent"])
                .status();
        }
    }
}

/// D292, Review Focus 6: a gateway on an old config (agentgateway keeps its
/// last one while the gateway agent is away) never gets a token for a server
/// that has moved, and the new address is served within 5 s of the agent's
/// return.
#[tokio::test]
#[ignore]
async fn a_gateway_on_an_old_config_gets_no_token_for_a_server_that_moved() {
    let (old, new) = (unique("old"), unique("new"));
    let source = source(&[item(
        "github",
        &format!("{old}/auth-oauth"),
        "  sign_in: oauth\n",
    )])
    .await;
    let env = environment(json!([format!("github@{source}")])).await;
    let anna = person().await;
    let (status, page) = anna.connect(&env, "github").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let tokens = anna.tool(&env).await;
    let before = whoami_when_ready(&env, &tokens.access, "github").await;
    let old_token = before["authorization"].as_str().unwrap().to_owned();
    assert!(old_token.starts_with("Bearer at-"), "{old_token}");

    // The gateway agent stops, so agentgateway keeps the config it has.
    let _restore = RestoreGatewayAgent;
    compose(&["stop", "gateway-agent"]);
    let (heard_old, heard_new) = (
        upstream_requests(&old).await.len(),
        upstream_requests(&new).await.len(),
    );

    // The entry moves to another URL, and the person connects there.
    git_commit(
        &source,
        &[(
            "servers.yaml",
            &item("github", &format!("{new}/auth-oauth"), "  sign_in: oauth\n"),
        )],
    )
    .await;
    let report = sync_now(&source).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    // Only a source's first sync applies itself: the move waits for this.
    let (status, applied) = admin(
        "POST",
        &format!("/api/v1/catalog-sources/{source}/apply"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(
        applied["updated"].as_array().map(Vec::len),
        Some(1),
        "{applied}"
    );
    let (status, page) = anna.connect(&env, "github").await;
    assert_eq!(status, StatusCode::OK, "{page}");

    // Through the old config the call is refused, and the old address gets
    // no token: the gateway's session no longer matches what the person may
    // use (agentgateway: "session not found"), and if it asked for the old
    // URL's token the exchange would refuse it (D292, proven in
    // `sekisho-mcp`'s exchange tests). The new address hears only Sekisho's
    // own check of the connection just made, never a call.
    let mut mcp = Mcp::new(&env, &tokens.access);
    let outcome = match mcp.initialize().await {
        Ok(_) => mcp.call("github_whoami").await,
        Err(e) => Err(format!("no session: {e:?}")),
    };
    println!("through the old config: {outcome:?}");
    assert!(outcome.is_err(), "the call was answered: {outcome:?}");
    let seen = upstream_requests(&old).await;
    assert!(
        seen[heard_old..]
            .iter()
            .all(|r| r["headers"]["authorization"].is_null()),
        "the old address was sent a token: {seen:?}"
    );
    let seen = upstream_requests(&new).await;
    assert!(
        seen[heard_new..]
            .iter()
            .filter(|r| !r["headers"]["authorization"].is_null())
            .all(|r| r["body"]
                .as_str()
                .is_some_and(|b| !b.contains("tools/call"))),
        "the new address was sent a token for a call: {seen:?}"
    );

    // The agent comes back: within 5 s the calls reach the new URL, with the
    // new token.
    compose(&["start", "gateway-agent"]);
    let back = Instant::now();
    let after = loop {
        let mut mcp = Mcp::new(&env, &tokens.access);
        if mcp.initialize().await.is_ok()
            && let Ok(text) = mcp.call("github_whoami").await
        {
            break serde_json::from_str::<Value>(&text).unwrap();
        }
        assert!(
            back.elapsed() < Duration::from_secs(20),
            "the new address was never served"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    let took = back.elapsed();
    println!("the new address was served {took:?} after the agent started");
    assert!(took < Duration::from_secs(5), "took {took:?}");
    let new_token = after["authorization"].as_str().unwrap();
    assert!(new_token.starts_with("Bearer at-"), "{new_token}");
    assert_ne!(new_token, old_token, "the old token was used");
    let seen = upstream_requests(&old).await;
    assert!(
        seen[heard_old..]
            .iter()
            .all(|r| r["headers"]["authorization"].is_null()),
        "the old address was sent a token after the move: {seen:?}"
    );
}

// --- Sekisho's own tools: connecting accounts, and what instructions reach the model ---

impl Mcp {
    /// A tool call with `arguments`, however it was answered.
    async fn call_with(&self, tool: &str, arguments: Value) -> (Reply, String) {
        let reply = self
            .request(
                "tools/call",
                json!({ "name": tool, "arguments": arguments }),
            )
            .await;
        let said = said(&reply);
        (reply, said)
    }
}

/// The `instructions` a new session on `env` is given, once they hold
/// `marker`: a check runs in the background after the first session.
async fn instructions_with(env: &str, token: &str, marker: &str) -> String {
    let start = Instant::now();
    loop {
        let mut mcp = Mcp::new(env, token);
        let seen = match mcp.initialize().await {
            Ok(result) => {
                let text = result["instructions"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                if text.contains(marker) {
                    return text;
                }
                text
            }
            Err(e) => format!("{e:?}"),
        };
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "{env} never had {marker} in its instructions: {seen}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[tokio::test]
#[ignore]
async fn the_connect_tool_gives_a_link_and_the_servers_tools_follow() {
    let github = unique("github");
    let source = source(&[item(
        "github",
        &format!("{github}/auth-oauth"),
        "  sign_in: oauth\n",
    )])
    .await;
    let env = environment(json!([format!("github@{source}")])).await;
    let anna = person().await;
    let tokens = anna.tool(&env).await;

    // Not connected: only `connect` is offered, and it gives the link.
    let mcp = session_with(&env, &tokens.access, &["sekisho"]).await;
    assert_eq!(mcp.tools().await, ["sekisho_connect"]);
    let (reply, said) = mcp
        .call_with("sekisho_connect", json!({ "server": "github" }))
        .await;
    assert_ne!(reply.body["result"]["isError"], true, "{}", reply.body);
    assert!(said.contains("github"), "{said}");
    let link = link_in(&said).unwrap_or_else(|| panic!("no link: {said}"));

    let (status, page) = anna.connect_via(link).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    // The next session has the server's tools, and nothing to connect.
    let mcp = session_with(&env, &tokens.access, &["github"]).await;
    assert!(mcp.tools().await.iter().all(|t| !t.ends_with("_connect")));
    mcp.whoami("github").await;

    // A key has no `connect`, even for a person with accounts to connect.
    let ben = person().await;
    let key = ben.key(&env).await;
    let keyed = session_with(&env, &key, &[]).await;
    assert!(keyed.tools().await.is_empty());
    let (reply, _) = keyed
        .call_with("sekisho_connect", json!({ "server": "github" }))
        .await;
    assert!(
        reply.status != StatusCode::OK || reply.body["result"]["isError"] == true,
        "{}",
        reply.body
    );
}

#[tokio::test]
#[ignore]
async fn a_token_the_server_ended_is_found_by_a_check_and_the_next_session_names_it() {
    let github = unique("github");
    let source = source(&[item(
        "github",
        &format!("{github}/auth-oauth"),
        "  sign_in: oauth\n",
    )])
    .await;
    let env = environment(json!([format!("github@{source}")])).await;
    let anna = person().await;
    let (status, page) = anna.connect(&env, "github").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    // The server ends every token, and neither a call nor Sekisho knows.
    oauth_control(json!({ "revokeAll": true })).await;
    // A 401 within 30 s of connecting says nothing about the token (D312).
    tokio::time::sleep(Duration::from_secs(32)).await;

    let tokens = anna.tool(&env).await;
    // The first session starts the check; the next shows what it found.
    let mut first = Mcp::new(&env, &tokens.access);
    first.initialize().await.expect("a session");
    let mcp = session_with(&env, &tokens.access, &["sekisho"]).await;
    assert_eq!(mcp.tools().await, ["sekisho_connect"]);
    let (reply, said) = mcp.call_with("sekisho_connect", json!({})).await;
    assert_ne!(reply.body["result"]["isError"], true, "{}", reply.body);
    assert!(said.contains("github"), "{said}");
    let (_, said) = mcp
        .call_with("sekisho_connect", json!({ "server": "github" }))
        .await;
    let link = link_in(&said).unwrap_or_else(|| panic!("no link: {said}"));
    // Nothing the server or the gateway said gets through.
    assert!(!said.contains("401") && !said.contains("Bearer"), "{said}");

    let (status, page) = anna.connect_via(link).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    whoami_when_ready(&env, &tokens.access, "github").await;
}

#[tokio::test]
#[ignore]
async fn a_kept_servers_instructions_reach_the_next_session_and_a_dropped_ones_never_do() {
    let (keep, drop, mine) = (unique("keep"), unique("drop"), unique("mine"));
    let source = source(&[
        item("keep", &keep, "  sign_in: none\n  instructions: keep\n"),
        item("drop", &drop, "  sign_in: none\n"),
        item(
            "mine",
            &format!("{mine}/auth-oauth"),
            "  sign_in: oauth\n  instructions: keep\n",
        ),
    ])
    .await;
    let env = environment(json!([
        format!("keep@{source}"),
        format!("drop@{source}"),
        format!("mine@{source}")
    ]))
    .await;
    let anna = person().await;
    let (status, page) = anna.connect(&env, "mine").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let key = anna.key(&env).await;

    // The first session starts the reading; later ones are given the text.
    session_with(&env, &key, &["drop", "keep", "mine"]).await;
    let text = instructions_with(&env, &key, &format!("marker-{keep}")).await;
    assert!(text.contains(&format!("marker-{mine}")), "{text}");
    assert!(!text.contains(&format!("marker-{drop}")), "{text}");

    // Someone who has not connected `mine` is given the others only.
    let ben = person().await;
    let ben_key = ben.key(&env).await;
    let theirs = instructions_with(&env, &ben_key, &format!("marker-{keep}")).await;
    assert!(!theirs.contains(&format!("marker-{mine}")), "{theirs}");
    assert!(!theirs.contains(&format!("marker-{drop}")), "{theirs}");

    // Disconnecting takes `mine` out of Anna's next session.
    anna.disconnect("mine").await;
    let start = Instant::now();
    loop {
        let mut mcp = Mcp::new(&env, &key);
        let result = mcp.initialize().await.expect("a session");
        let text = result["instructions"].as_str().unwrap_or_default();
        if !text.contains(&format!("marker-{mine}")) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "a disconnected server's instructions are still given: {text}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

// --- `sekisho mcp` (Task 15b) ---

/// `sekisho mcp <env>` in the tools container with `key`, once the
/// endpoint has exactly `servers` for it.
async fn bridge_with(
    env: &str,
    key: &str,
    servers: &[&str],
    lifecycle: bridge::Lifecycle,
) -> bridge::Bridge {
    session_with(env, key, servers).await;
    bridge::spawn(
        &[("SEKISHO_KEY", key), ("SEKISHO_MCP_LOG", "debug")],
        &format!("exec sekisho mcp {env} --tool codex"),
    )
    .connect(lifecycle)
    .await
}

impl Person {
    /// A key for `env` that doesn't use their connections.
    async fn key_of_its_own(&self, env: &str) -> String {
        let body = json!({
            "environment": env, "name": unique("key"), "personal_connections": false,
            "expires_at": in_a_month()
        });
        let (s, body) = by(&self.api, "POST", "/api/v1/me/keys", Some(body)).await;
        assert_eq!(s, StatusCode::CREATED, "{body}");
        body["token"].as_str().unwrap().to_owned()
    }
}

/// D280: in CI, `SEKISHO_KEY` reaches the endpoint through `sekisho mcp`: a
/// key with `personal_connections` uses the person's accounts, one without
/// only what needs none.
#[tokio::test]
#[ignore]
async fn sekisho_mcp_with_a_key_reaches_what_the_key_may() {
    let (pat, open) = (unique("pat"), unique("open"));
    let source = source(&[
        item(
            "pat",
            &pat,
            "  config:\n    - name: Token\n      key: X-Token\n      usage: header\n      \
             sensitive: true\n      required: true\n",
        ),
        item("open", &open, "  sign_in: none\n"),
    ])
    .await;
    let env = environment(json!([format!("pat@{source}"), format!("open@{source}")])).await;
    let anna = person().await;
    anna.connect_header(&env, "pat", "anna-secret").await;

    let with = bridge_with(&env, &anna.key(&env).await, &["open", "pat"], bridge::old()).await;
    assert_eq!(servers_in(&with.tools().await), ["open", "pat"]);
    let headers = with
        .call("pat_whoami", json!({}))
        .await
        .expect("pat_whoami");
    let headers: Value = serde_json::from_str(&headers).unwrap();
    assert_eq!(headers["x-token"], "anna-secret");
    assert_eq!(headers["x-sekisho-tool"], Value::Null, "{headers}");
    let (took, _) = with.close().await;
    println!("the bridge exited {took:?} after stdin closed");

    let without = bridge_with(
        &env,
        &anna.key_of_its_own(&env).await,
        &["open"],
        bridge::old(),
    )
    .await;
    assert_eq!(servers_in(&without.tools().await), ["open"]);
    let said = without.call("open_echo", json!({ "text": "hello" })).await;
    assert_eq!(said.as_deref(), Ok("hello"));
    let refused = without.call("pat_whoami", json!({})).await;
    assert!(refused.is_err(), "{refused:?}");
    without.close().await;
}

/// Review Focus 1: a server connected during a session shows its tools in
/// that session: the gateway starts a new session, the bridge starts it
/// again and tells the tool its list changed, with no restart.
#[tokio::test]
#[ignore]
async fn a_server_connected_mid_session_shows_its_tools_without_a_restart() {
    let (pat, open) = (unique("pat"), unique("open"));
    let source = source(&[
        item(
            "pat",
            &pat,
            "  config:\n    - name: Token\n      key: X-Token\n      usage: header\n      \
             sensitive: true\n      required: true\n",
        ),
        item("open", &open, "  sign_in: none\n"),
    ])
    .await;
    let env = environment(json!([format!("pat@{source}"), format!("open@{source}")])).await;
    let ben = person().await;
    let key = ben.key(&env).await;
    let bridge = bridge_with(&env, &key, &["open"], bridge::old()).await;
    assert_eq!(servers_in(&bridge.tools().await), ["open"]);

    ben.connect_header(&env, "pat", "ben-secret").await;
    let start = Instant::now();
    loop {
        let changed = bridge.told.changed.notified();
        if servers_in(&bridge.tools().await) == ["open", "pat"] {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "pat's tools never appeared:\n{}",
            bridge.stderr()
        );
        let _ = tokio::time::timeout(Duration::from_secs(1), changed).await;
    }
    let told = bridge
        .told
        .tools_changed
        .load(std::sync::atomic::Ordering::SeqCst);
    println!("connected mid-session: told the list changed {told} time(s)");
    assert!(told >= 1, "{}", bridge.stderr());
    let headers = bridge
        .call("pat_whoami", json!({}))
        .await
        .expect("pat_whoami");
    assert!(headers.contains("ben-secret"), "{headers}");
    bridge.close().await;
}

/// D280's limits: through the bridge, an old client reaches servers that
/// speak 2025-11-25; one that speaks only 2026-07-28 isn't reachable. A new
/// client falls back to `initialize`, since the bridge answers
/// `server/discover` with -32601. What each sees is printed.
#[tokio::test]
#[ignore]
async fn sekisho_mcp_with_old_new_and_mixed_servers() {
    let (old_path, new_path) = (unique("old"), unique("new"));
    let source = source(&[
        item("old", &format!("{old_path}/era-old"), "  sign_in: none\n"),
        item("new", &format!("{new_path}/era-new"), "  sign_in: none\n"),
    ])
    .await;
    for (kind, servers, new_client) in [
        ("old", vec!["old"], false),
        ("mixed", vec!["old", "new"], true),
        ("new", vec!["new"], true),
    ] {
        let env = environment(json!(
            servers
                .iter()
                .map(|s| format!("{s}@{source}"))
                .collect::<Vec<_>>()
        ))
        .await;
        let (_, key) = new_key(&env).await;
        let lifecycle = || {
            if new_client {
                bridge::new_then_old()
            } else {
                bridge::old()
            }
        };
        // A session once the gateway has the environment, and the old
        // server's tools once it lists them.
        let start = Instant::now();
        let outcome = loop {
            let tried = bridge::spawn(
                &[("SEKISHO_KEY", key.as_str())],
                &format!("exec sekisho mcp {env}"),
            )
            .try_connect(lifecycle())
            .await;
            let waited = start.elapsed() > Duration::from_secs(30);
            match tried {
                Ok(bridge) => {
                    let names = bridge.tools().await;
                    if !servers.contains(&"old") || names.iter().any(|n| n == "old_echo") || waited
                    {
                        break Ok((bridge, names));
                    }
                    bridge.close().await;
                }
                Err(e) if waited => break Err(e),
                Err(_) => {}
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        };
        let (bridge, names) = match outcome {
            Ok(found) => found,
            Err(e) => {
                println!("{kind}: no session through the bridge: {e}");
                assert!(!servers.contains(&"old"), "{kind}: {e}");
                continue;
            }
        };
        let reached = servers_in(&names);
        let missing: Vec<&str> = servers
            .iter()
            .copied()
            .filter(|s| !reached.iter().any(|r| r == s))
            .collect();
        println!("{kind}: listed {names:?}, missing {missing:?}");
        if servers.contains(&"old") {
            assert!(!missing.contains(&"old"), "{kind}: {names:?}");
            let said = bridge.call("old_echo", json!({ "text": kind })).await;
            assert_eq!(said.as_deref(), Ok(kind), "{}", bridge.stderr());
        }
        bridge.close().await;
    }
}

/// The bridge's cost: 200 `echo` calls straight to the endpoint and 200
/// through `sekisho mcp` (in the tools container, over `docker compose
/// exec`'s pipes), each median printed.
#[tokio::test]
#[ignore]
async fn the_bridges_overhead_on_200_calls() {
    let source = source(&[item("open", &unique("open"), "  sign_in: none\n")]).await;
    let env = environment(json!([format!("open@{source}")])).await;
    let (_, key) = new_key(&env).await;
    let direct = session_with(&env, &key, &["open"]).await;
    let mut straight = Vec::new();
    for i in 0..200 {
        let start = Instant::now();
        let reply = direct
            .request(
                "tools/call",
                json!({ "name": "open_echo", "arguments": { "text": i.to_string() } }),
            )
            .await;
        straight.push(start.elapsed());
        assert_eq!(reply.body["result"]["content"][0]["text"], i.to_string());
    }
    let bridge = bridge_with(&env, &key, &["open"], bridge::old()).await;
    let mut bridged = Vec::new();
    for i in 0..200 {
        let start = Instant::now();
        let said = bridge
            .call("open_echo", json!({ "text": i.to_string() }))
            .await;
        bridged.push(start.elapsed());
        assert_eq!(said, Ok(i.to_string()));
    }
    bridge.close().await;
    let (straight, bridged) = (median(straight), median(bridged));
    println!("200 echo calls: straight median {straight:?}, through sekisho mcp {bridged:?}");
    assert!(
        bridged < straight + Duration::from_millis(50),
        "{bridged:?} against {straight:?}"
    );
}

// --- Acceptance: both protocol generations, and latency (task 17) ---

/// A client of either generation. A new one asks `server/discover` first and
/// falls back to `initialize` when told there is no such method; an old one
/// only knows `initialize`.
struct Client {
    mcp: Mcp,
    stateless: bool,
}

impl Client {
    /// Once the endpoint lists exactly `tools`: the client, and for a new one
    /// what `server/discover` answered.
    async fn connect(env: &str, token: &str, new: bool, tools: &[String]) -> (Self, Value) {
        let start = Instant::now();
        loop {
            let mut mcp = Mcp::new(env, token);
            let discovered = if new {
                mcp.modern("server/discover", json!({})).await.body
            } else {
                Value::Null
            };
            let stateless = discovered["result"].is_object();
            let started = stateless || mcp.initialize().await.is_ok();
            let client = Self { mcp, stateless };
            let mut seen = Vec::new();
            if started {
                let reply = client.request("tools/list", json!({})).await;
                seen = names(&reply.body["result"]["tools"]);
                if reply.status == StatusCode::OK && seen == tools {
                    return (client, discovered);
                }
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "{env} never listed {tools:?}: {seen:?} {discovered}"
            );
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }

    async fn request(&self, method: &str, params: Value) -> Reply {
        if self.stateless {
            self.mcp.modern(method, params).await
        } else {
            self.mcp.request(method, params).await
        }
    }

    /// Calls `tool`: whether it was answered with a result, and what a person
    /// reads.
    async fn call(&self, tool: &str) -> (bool, String) {
        let params = json!({ "name": tool, "arguments": { "text": "hello" } });
        let reply = self.request("tools/call", params).await;
        let answered = reply.status == StatusCode::OK
            && reply.body["result"].is_object()
            && reply.body["result"]["isError"] != true;
        (answered, said(&reply))
    }

    /// The token `server` was sent with this person's call.
    async fn token_at(&self, server: &str) -> String {
        let (answered, said) = self.call(&format!("{server}_whoami")).await;
        assert!(answered, "{server}: {said}");
        let headers: Value = serde_json::from_str(&said).unwrap();
        let token = headers["authorization"].as_str().unwrap();
        token.strip_prefix("Bearer ").unwrap().to_owned()
    }
}

/// Risk 12: an old and a new client, each against old, new and mixed servers.
/// Where a server is reached: the person's own sign-in, their own token at
/// the server, the environment's allow-list, and revocation at the server and
/// at Sekisho all hold. From a session, a server that speaks only 2026-07-28
/// is left out of the list and a call to it fails: the gateway passes the call
/// on, and the server refuses it.
#[tokio::test]
#[ignore]
async fn old_and_new_clients_against_old_new_and_mixed_servers() {
    let (old, new) = (unique("era-old"), unique("era-new"));
    let source = source(&[
        item(
            "old",
            &format!("{old}/era-old/auth-oauth"),
            "  sign_in: oauth\n",
        ),
        item(
            "new",
            &format!("{new}/era-new/auth-oauth"),
            "  sign_in: oauth\n",
        ),
    ])
    .await;
    let only_whoami =
        |server: &str| json!({ "server": format!("{server}@{source}"), "tools": ["whoami"] });
    let old_env = environment(json!([only_whoami("old")])).await;
    let new_env = environment(json!([only_whoami("new")])).await;
    let mixed_env = environment(json!([only_whoami("new"), only_whoami("old")])).await;
    let anna = person().await;
    for (env, server) in [(&old_env, "old"), (&new_env, "new")] {
        let (status, page) = anna.connect(env, server).await;
        assert_eq!(status, StatusCode::OK, "{server}: {page}");
    }

    // The new client of the new server comes first: it shows the gateway has
    // that environment before the old client is asked about it.
    let mut clients = Vec::new();
    for (what, env, new_client, reached) in [
        ("a new client, new server", &new_env, true, "new"),
        ("a new client, old server", &old_env, true, "old"),
        ("a new client, mixed servers", &mixed_env, true, "old"),
        ("an old client, old server", &old_env, false, "old"),
        ("an old client, mixed servers", &mixed_env, false, "old"),
    ] {
        let tokens = anna.tool(env).await;
        let tools = [format!("{reached}_whoami")];
        let (client, discovered) = Client::connect(env, &tokens.access, new_client, &tools).await;
        if new_client {
            // It stays stateless only where every server speaks 2026-07-28;
            // otherwise it is told to fall back.
            assert_eq!(client.stateless, env == &new_env, "{what}: {discovered}");
            if !client.stateless {
                assert_eq!(discovered["error"]["code"], -32601, "{what}: {discovered}");
            }
        }
        assert!(client.token_at(reached).await.starts_with("at-"), "{what}");
        let (answered, said) = client.call(&format!("{reached}_echo")).await;
        assert!(
            !answered,
            "{what}: a tool outside the list answered: {said}"
        );
        println!("{what}: reached {reached}");
        clients.push((what, env.clone(), client, tokens, reached));
    }

    // An old client of the new server reaches nothing.
    let tokens = anna.tool(&new_env).await;
    let mut mcp = Mcp::new(&new_env, &tokens.access);
    let listed = match mcp.initialize().await {
        Ok(_) => names(&mcp.request("tools/list", json!({})).await.body["result"]["tools"]),
        Err((status, body)) => {
            println!("an old client, new server: no session: {status} {body}");
            Vec::new()
        }
    };
    assert!(!listed.iter().any(|n| n.starts_with("new_")), "{listed:?}");
    let answered = mcp.call("new_whoami").await;
    println!("an old client, new server: listed {listed:?}, call {answered:?}");
    assert!(answered.is_err(), "{answered:?}");

    // Refused calls never left the gateway.
    for name in [&old, &new] {
        let seen = Value::Array(upstream_requests(name).await).to_string();
        assert!(
            seen.contains("\\\"name\\\":\\\"whoami\\\""),
            "{name}: {seen}"
        );
        assert!(
            !seen.contains("\\\"name\\\":\\\"echo\\\""),
            "{name}: {seen}"
        );
    }

    // The server ends her token: the next call says so, for each generation.
    for server in ["new", "old"] {
        let reaching: Vec<&Client> = clients
            .iter()
            .filter(|c| c.4 == server)
            .map(|c| &c.2)
            .collect();
        revoke_upstream(&reaching[0].token_at(server).await).await;
        let (answered, said) = reaching[0].call(&format!("{server}_whoami")).await;
        assert!(!answered, "{server}: {said}");
        assert!(
            said.contains(&format!("{server} no longer accepts your sign-in")),
            "{server}: {said}"
        );
        for client in &reaching {
            let (answered, said) = client.call(&format!("{server}_whoami")).await;
            assert!(!answered, "{server}: {said}");
        }
    }

    // Her tool's sign-in ends: every client of either generation is refused.
    for (what, _, client, tokens, _) in &clients {
        let cut = Instant::now();
        tool_sign_out(tokens).await;
        loop {
            let status = client.request("tools/list", json!({})).await.status;
            if status == StatusCode::UNAUTHORIZED {
                break;
            }
            assert!(
                cut.elapsed() < Duration::from_secs(5),
                "{what}: still {status} after sign-out"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

/// One request straight to a mock server, as the gateway would make it.
async fn straight(url: &str, session: Option<&str>, message: Value) -> (Option<String>, Value) {
    let id = message["id"].as_i64();
    let mut request = http()
        .post(url)
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", OLD)
        .json(&message);
    if let Some(session) = session {
        request = request.header("mcp-session-id", session);
    }
    let response = request.send().await.unwrap();
    assert!(response.status().is_success(), "{}", response.status());
    let session = response
        .headers()
        .get("mcp-session-id")
        .map(|v| v.to_str().unwrap().to_owned());
    let body = match id {
        Some(id) => mcp_answer(response, id).await,
        None => Value::Null,
    };
    (session, body)
}

/// Design section 2: an `echo` through the endpoint takes under 5 ms more
/// (median) than one straight to the server. That bounds what the hooks add,
/// since it also counts the gateway's two passes. A server signed in to
/// costs a token exchange too, printed apart.
#[tokio::test]
#[ignore]
async fn a_call_through_the_endpoint_adds_under_5ms() {
    let (open, signed) = (unique("open"), unique("signed"));
    let source = source(&[
        item("open", &open, "  sign_in: none\n"),
        item(
            "signed",
            &format!("{signed}/auth-oauth"),
            "  sign_in: oauth\n",
        ),
    ])
    .await;
    let open_env = environment(json!([format!("open@{source}")])).await;
    let signed_env = environment(json!([format!("signed@{source}")])).await;
    let anna = person().await;
    let (status, page) = anna.connect(&signed_env, "signed").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let plain = session_with(&open_env, &anna.key(&open_env).await, &["open"]).await;
    let exchanged = session_with(&signed_env, &anna.key(&signed_env).await, &["signed"]).await;

    let url = format!("{MOCK}/mcp/{open}");
    let params = json!({
        "protocolVersion": OLD, "capabilities": {},
        "clientInfo": { "name": "e2e", "version": "1" }
    });
    let initialize = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params });
    let (session, _) = straight(&url, None, initialize).await;
    let ready = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    straight(&url, session.as_deref(), ready).await;

    let echo = |name: &str| json!({ "name": name, "arguments": { "text": "hello" } });
    let (mut direct, mut through, mut signed_in) = (Vec::new(), Vec::new(), Vec::new());
    for round in 0..205 {
        let message = json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": echo("echo")
        });
        let start = Instant::now();
        let (_, body) = straight(&url, session.as_deref(), message).await;
        let a = start.elapsed();
        assert_eq!(body["result"]["content"][0]["text"], "hello", "{body}");
        let start = Instant::now();
        let reply = plain.request("tools/call", echo("open_echo")).await;
        let b = start.elapsed();
        assert_eq!(said(&reply), "hello");
        let start = Instant::now();
        let reply = exchanged.request("tools/call", echo("signed_echo")).await;
        let c = start.elapsed();
        assert_eq!(said(&reply), "hello");
        // The first five warm up connections and caches.
        if round >= 5 {
            direct.push(a);
            through.push(b);
            signed_in.push(c);
        }
    }
    let (direct, through, signed_in) = (median(direct), median(through), median(signed_in));
    println!(
        "echo, median of 200: straight {direct:?}, through the endpoint {through:?}, \
         with a token exchanged {signed_in:?}"
    );
    assert!(
        through.saturating_sub(direct) < Duration::from_millis(5),
        "the endpoint adds {:?}",
        through.saturating_sub(direct)
    );
}
