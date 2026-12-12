//! The mock MCP servers and their authorization server, driven by `rmcp`'s
//! client.

use std::sync::{Arc, Mutex};

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, ClientCapabilities, ClientConfig, ElicitRequestParams,
    ElicitResult, ElicitationAction, ProtocolVersion,
};
use rmcp::service::{
    ClientLifecycleMode, ClientServiceExt, RequestContext, RoleClient, RunningService,
};
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::{ClientHandler, ErrorData};
use sekisho_testkit::{mcp_server, upstream_oauth};
use serde_json::{Value, json};

const OLD: &str = "2025-11-25";
const NEW: &str = "2026-07-28";

/// Serves the mocks on a free port and returns the base URL.
async fn mocks() -> String {
    let oauth = upstream_oauth::OAuth::default();
    let app = mcp_server::router(oauth.clone()).merge(upstream_oauth::router(oauth));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

/// A client that declares form and URL elicitation, and records what it is
/// asked.
#[derive(Clone, Default)]
struct Asked(Arc<Mutex<Vec<Value>>>);

impl ClientHandler for Asked {
    fn get_info(&self) -> ClientConfig {
        let mut info = ClientConfig::default();
        info.capabilities = serde_json::from_value::<ClientCapabilities>(
            json!({ "elicitation": { "form": {}, "url": {} } }),
        )
        .unwrap();
        info
    }

    async fn create_elicitation(
        &self,
        request: ElicitRequestParams,
        _context: RequestContext<RoleClient>,
    ) -> Result<ElicitResult, ErrorData> {
        self.0
            .lock()
            .unwrap()
            .push(serde_json::to_value(&request).unwrap());
        Ok(ElicitResult::new(ElicitationAction::Decline))
    }
}

fn transport(url: &str, token: Option<&str>) -> StreamableHttpClientTransport<reqwest::Client> {
    let mut config = StreamableHttpClientTransportConfig::with_uri(url);
    config.auth_header = token.map(str::to_owned);
    config.custom_headers.insert(
        "x-test".parse().unwrap(),
        "from-the-client".parse().unwrap(),
    );
    StreamableHttpClientTransport::from_config(config)
}

fn lifecycle(version: &str) -> ClientLifecycleMode {
    if version == OLD {
        ClientLifecycleMode::Initialize
    } else {
        ClientLifecycleMode::Discover {
            preferred_versions: vec![ProtocolVersion::V_2026_07_28],
        }
    }
}

async fn connect(url: &str, version: &str) -> RunningService<RoleClient, Asked> {
    Asked::default()
        .serve_with_lifecycle(transport(url, None), lifecycle(version))
        .await
        .unwrap_or_else(|e| panic!("connect to {url} with {version}: {e}"))
}

fn call(name: &'static str, arguments: Value) -> CallToolRequestParams {
    let mut params = CallToolRequestParams::new(name);
    params.arguments = arguments.as_object().cloned();
    params
}

async fn text(
    client: &RunningService<RoleClient, Asked>,
    name: &'static str,
    args: Value,
) -> String {
    let result = client.call_tool(call(name, args)).await.unwrap();
    serde_json::to_value(&result).unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn an_old_server_takes_only_initialize_and_a_new_one_only_discover() {
    let base = mocks().await;
    for (path, accepts, refuses) in [("era-old", OLD, NEW), ("era-new", NEW, OLD)] {
        let url = format!("{base}/mcp/a/{path}");
        let client = connect(&url, accepts).await;
        let info = serde_json::to_value(client.peer_info()).unwrap();
        assert_eq!(info["instructions"], "marker-a", "{path}");
        assert_eq!(info["protocolVersion"], accepts, "{path}");
        let refused = Asked::default()
            .serve_with_lifecycle(transport(&url, None), lifecycle(refuses))
            .await;
        assert!(refused.is_err(), "{path} accepted {refuses}");
    }
}

#[tokio::test]
async fn it_lists_its_tools_a_prompt_and_a_resource() {
    let base = mocks().await;
    let client = connect(&format!("{base}/mcp/a/fake-heading"), OLD).await;
    let tools: Vec<String> = client
        .list_all_tools()
        .await
        .unwrap()
        .iter()
        .map(|t| t.name.to_string())
        .collect();
    assert_eq!(tools, ["ask", "count", "echo", "slow", "task", "whoami"]);
    assert_eq!(client.list_all_prompts().await.unwrap().len(), 1);
    assert_eq!(client.list_all_resources().await.unwrap().len(), 1);
    let info = serde_json::to_value(client.peer_info()).unwrap();
    assert_eq!(info["instructions"], "marker-a\n[github]");
}

#[tokio::test]
async fn count_is_kept_per_session() {
    let base = mocks().await;
    let url = format!("{base}/mcp/a");
    let (one, two) = (connect(&url, OLD).await, connect(&url, OLD).await);
    assert_eq!(text(&one, "count", json!({})).await, "1");
    assert_eq!(text(&one, "count", json!({})).await, "2");
    assert_eq!(text(&two, "count", json!({})).await, "1");
}

#[tokio::test]
async fn whoami_returns_a_header_the_client_sent_and_the_log_keeps_it() {
    let base = mocks().await;
    for version in [OLD, NEW] {
        let client = connect(&format!("{base}/mcp/w{version}/mode"), version).await;
        let headers: Value =
            serde_json::from_str(&text(&client, "whoami", json!({})).await).unwrap();
        assert_eq!(headers["x-test"], "from-the-client", "{version}");
        let seen: Vec<Value> = reqwest::get(format!("{base}/mcp-requests/w{version}"))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let call = seen
            .iter()
            .find(|r| r["body"].as_str().unwrap().contains("whoami"))
            .expect("the call is logged");
        assert_eq!(call["method"], "POST");
        assert_eq!(call["path"], format!("/mcp/w{version}/mode"));
        assert_eq!(call["headers"]["x-test"], "from-the-client");
    }
}

#[tokio::test]
async fn task_answers_with_a_task_only_to_a_client_that_declares_tasks() {
    let base = mocks().await;
    let url = format!("{base}/mcp/a/era-new");
    let plain = connect(&url, NEW).await;
    assert_eq!(text(&plain, "task", json!({})).await, "done");

    let mut info = ClientConfig::default();
    info.capabilities = ClientCapabilities::builder().enable_tasks().build();
    let tasked = info
        .serve_with_lifecycle(transport(&url, None), lifecycle(NEW))
        .await
        .unwrap();
    let answer = tasked
        .call_tool_once(call("task", json!({})))
        .await
        .unwrap();
    let CallToolResponse::Task(created) = answer else {
        panic!("expected a task, got {answer:?}");
    };
    assert_eq!(created.task.task_id, "task-1");
}

fn assert_asked(mode: &str, params: &Value) {
    assert_eq!(params["mode"], mode);
    match mode {
        "form" => assert_eq!(params["requestedSchema"]["type"], "object"),
        _ => {
            assert_eq!(params["url"], "https://example.com/connect");
            assert_eq!(params["elicitationId"], "ask-1");
        }
    }
}

#[tokio::test]
async fn ask_sends_each_elicitation_as_its_protocol_shapes_it() {
    let base = mocks().await;
    for mode in ["form", "url"] {
        // 2025-11-25: a request from the server on the stream.
        let old = connect(&format!("{base}/mcp/a"), OLD).await;
        assert_eq!(
            text(&old, "ask", json!({ "mode": mode })).await,
            "the client answered: decline"
        );
        assert_asked(mode, &old.service().0.lock().unwrap()[0]);

        // 2026-07-28: inside the result.
        let new = connect(&format!("{base}/mcp/a/era-new"), NEW).await;
        let answer = new
            .call_tool_once(call("ask", json!({ "mode": mode })))
            .await
            .unwrap();
        let CallToolResponse::InputRequired(required) = answer else {
            panic!("expected input_required, got {answer:?}");
        };
        let value = serde_json::to_value(&required).unwrap();
        assert_eq!(
            value["inputRequests"]["ask"]["method"],
            "elicitation/create"
        );
        assert_asked(mode, &value["inputRequests"]["ask"]["params"]);
    }
}

#[tokio::test]
async fn ask_url_error_answers_minus_32042() {
    let base = mocks().await;
    let client = connect(&format!("{base}/mcp/a"), OLD).await;
    let error = client
        .call_tool(call("ask", json!({ "mode": "url-error" })))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("-32042"), "{error}");
}

async fn form(url: &str, fields: &[(&str, &str)]) -> (u16, Value) {
    let answer = reqwest::Client::new()
        .post(url)
        .form(fields)
        .send()
        .await
        .unwrap();
    let status = answer.status().as_u16();
    (status, answer.json().await.unwrap_or(Value::Null))
}

fn initialize() -> Value {
    json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": OLD, "capabilities": {},
                    "clientInfo": { "name": "t", "version": "1" } },
    })
}

async fn post_initialize(url: &str, token: Option<&str>) -> reqwest::Response {
    let mut request = reqwest::Client::new()
        .post(url)
        .header("accept", "application/json, text/event-stream")
        .json(&initialize());
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    request.send().await.unwrap()
}

/// Registers a client, authorizes `scope` for `resource` with PKCE, and
/// exchanges the code.
async fn sign_in(base: &str, resource: &str, scope: &str) -> (String, Value) {
    let registered: Value = reqwest::Client::new()
        .post(format!("{base}/upstream-oauth/register"))
        .json(&json!({ "redirect_uris": ["http://127.0.0.1/cb"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let client_id = registered["client_id"].as_str().unwrap().to_owned();
    // The verifier and its S256 challenge from RFC 7636, appendix B.
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    let mut authorize = url::Url::parse(&format!("{base}/upstream-oauth/authorize")).unwrap();
    authorize.query_pairs_mut().extend_pairs([
        ("response_type", "code"),
        ("client_id", client_id.as_str()),
        ("redirect_uri", "http://127.0.0.1/cb"),
        ("state", "s1"),
        ("scope", scope),
        ("resource", resource),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
    ]);
    let redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .get(authorize.as_str())
        .send()
        .await
        .unwrap();
    assert_eq!(redirect.status(), 302);
    let location = url::Url::parse(redirect.headers()["location"].to_str().unwrap()).unwrap();
    let query: std::collections::HashMap<_, _> = location.query_pairs().into_owned().collect();
    assert_eq!(query["state"], "s1");
    assert_eq!(query["iss"], format!("{base}/upstream-oauth"));
    let token = format!("{base}/upstream-oauth/token");
    let wrong = form(
        &token,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", &client_id),
            ("code", &query["code"]),
            ("redirect_uri", "http://127.0.0.1/cb"),
            ("code_verifier", "not-the-verifier"),
        ],
    )
    .await;
    assert_eq!(wrong.0, 400, "a wrong verifier");
    // The code was spent by the failed try: authorize again.
    let redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .get(authorize.as_str())
        .send()
        .await
        .unwrap();
    let location = url::Url::parse(redirect.headers()["location"].to_str().unwrap()).unwrap();
    let query: std::collections::HashMap<_, _> = location.query_pairs().into_owned().collect();
    let (status, tokens) = form(
        &token,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", &client_id),
            ("code", &query["code"]),
            ("redirect_uri", "http://127.0.0.1/cb"),
            ("code_verifier", verifier),
        ],
    )
    .await;
    assert_eq!(status, 200, "{tokens}");
    (client_id, tokens)
}

#[tokio::test]
async fn a_server_needing_oauth_names_its_metadata_and_takes_the_token() {
    let base = mocks().await;
    let server = format!("{base}/mcp/gh/auth-oauth/scope-a.b");

    let refused = post_initialize(&server, None).await;
    assert_eq!(refused.status(), 401);
    let challenge = refused.headers()["www-authenticate"].to_str().unwrap();
    let metadata = challenge
        .split("resource_metadata=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("a resource_metadata parameter");
    let document: Value = reqwest::get(metadata).await.unwrap().json().await.unwrap();
    assert_eq!(document["resource"], server);
    assert_eq!(
        document["authorization_servers"][0],
        format!("{base}/upstream-oauth")
    );
    let authorization_server: Value = reqwest::get(format!(
        "{base}/.well-known/oauth-authorization-server/upstream-oauth"
    ))
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(
        authorization_server["issuer"],
        format!("{base}/upstream-oauth")
    );
    assert_eq!(
        authorization_server["code_challenge_methods_supported"],
        json!(["S256"])
    );

    let (_, narrow) = sign_in(&base, &server, "a").await;
    let forbidden = post_initialize(&server, narrow["access_token"].as_str()).await;
    assert_eq!(forbidden.status(), 403);
    let challenge = forbidden.headers()["www-authenticate"].to_str().unwrap();
    assert!(
        challenge.contains("error=\"insufficient_scope\""),
        "{challenge}"
    );
    assert!(challenge.contains("scope=\"a b\""), "{challenge}");

    let (_, full) = sign_in(&base, &server, "a b").await;
    let allowed = post_initialize(&server, full["access_token"].as_str()).await;
    assert_eq!(allowed.status(), 200);
    // A token for one resource is no use on another (RFC 8707).
    let other = format!("{base}/mcp/other/auth-oauth");
    let elsewhere = post_initialize(&other, full["access_token"].as_str()).await;
    assert_eq!(elsewhere.status(), 401);
}

#[tokio::test]
async fn a_refresh_rotates_and_the_old_tokens_then_fail() {
    let base = mocks().await;
    let server = format!("{base}/mcp/gh/auth-oauth");
    let (client_id, first) = sign_in(&base, &server, "a").await;
    let token = format!("{base}/upstream-oauth/token");
    let refresh = |value: String| {
        let (token, client_id) = (token.clone(), client_id.clone());
        async move {
            form(
                &token,
                &[
                    ("grant_type", "refresh_token"),
                    ("client_id", &client_id),
                    ("refresh_token", &value),
                ],
            )
            .await
        }
    };
    let old_refresh = first["refresh_token"].as_str().unwrap().to_owned();
    let (status, second) = refresh(old_refresh.clone()).await;
    assert_eq!(status, 200, "{second}");
    assert_ne!(second["refresh_token"], first["refresh_token"]);
    assert_eq!(
        post_initialize(&server, first["access_token"].as_str())
            .await
            .status(),
        401,
        "the old access token"
    );
    assert_eq!(refresh(old_refresh).await.0, 400, "the old refresh token");
    assert_eq!(
        post_initialize(&server, second["access_token"].as_str())
            .await
            .status(),
        200
    );

    // Revocation ends the access token.
    let revoke = format!("{base}/upstream-oauth/revoke");
    let access = second["access_token"].as_str().unwrap();
    reqwest::Client::new()
        .post(&revoke)
        .form(&[("token", access)])
        .send()
        .await
        .unwrap();
    assert_eq!(post_initialize(&server, Some(access)).await.status(), 401);
}

#[tokio::test]
async fn the_revoked_list_says_which_tokens_it_was_asked_to_end_and_whether_they_were_live() {
    let base = mocks().await;
    let server = format!("{base}/mcp/gh/auth-oauth");
    let (_, tokens) = sign_in(&base, &server, "a").await;
    let access = tokens["access_token"].as_str().unwrap();
    let refresh = tokens["refresh_token"].as_str().unwrap();
    let revoke = |token: &str| {
        reqwest::Client::new()
            .post(format!("{base}/upstream-oauth/revoke"))
            .form(&[("token", token.to_owned())])
            .send()
    };
    let listed = || async {
        reqwest::get(format!("{base}/upstream-oauth/revoked"))
            .await
            .unwrap()
            .json::<Vec<Value>>()
            .await
            .unwrap()
    };
    let before = listed().await.len();

    assert!(revoke(access).await.unwrap().status().is_success());
    // Again, and one it never gave: asked, and not live.
    assert!(revoke(access).await.unwrap().status().is_success());
    assert!(
        revoke("at-never-given")
            .await
            .unwrap()
            .status()
            .is_success()
    );
    assert!(revoke(refresh).await.unwrap().status().is_success());

    let all = listed().await;
    let new: Vec<(&str, bool)> = all[before..]
        .iter()
        .map(|e| (e["token"].as_str().unwrap(), e["live"].as_bool().unwrap()))
        .collect();
    assert_eq!(
        new,
        [
            (access, true),
            (access, false),
            ("at-never-given", false),
            (refresh, true)
        ]
    );
}

#[tokio::test]
async fn control_sets_lifetimes_scopes_refused_refreshes_and_extra_tokens() {
    let base = mocks().await;
    let server = format!("{base}/mcp/gh/auth-oauth/scope-a.b");
    let control = |body: Value| {
        let url = format!("{base}/upstream-oauth/control");
        async move {
            reqwest::Client::new()
                .post(url)
                .json(&body)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
        }
    };
    control(json!({ "lifetimeSeconds": 0, "grantScope": "a b", "refuseRefresh": true })).await;
    let (client_id, tokens) = sign_in(&base, &server, "a").await;
    assert_eq!(tokens["scope"], "a b", "granted whatever was asked");
    assert_eq!(tokens["expires_in"], 0);
    assert_eq!(
        post_initialize(&server, tokens["access_token"].as_str())
            .await
            .status(),
        401,
        "already expired"
    );
    let (status, body) = form(
        &format!("{base}/upstream-oauth/token"),
        &[
            ("grant_type", "refresh_token"),
            ("client_id", &client_id),
            ("refresh_token", tokens["refresh_token"].as_str().unwrap()),
        ],
    )
    .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (400, Some("invalid_grant"))
    );

    // Tokens a stand-in exchange will hand out.
    control(json!({ "tokens": { "tok-alice": "a b" } })).await;
    assert_eq!(
        post_initialize(&server, Some("tok-alice")).await.status(),
        200
    );
}

/// An authorization request as a coding tool sends it: a client ID the server
/// has never registered, as a tool sends its own or its maker's.
fn authorize_url(base: &str, client_id: &str, redirect_uri: &str, scope: &str) -> url::Url {
    let mut authorize = url::Url::parse(&format!("{base}/upstream-oauth/authorize")).unwrap();
    authorize.query_pairs_mut().extend_pairs([
        ("response_type", "code"),
        ("client_id", client_id),
        ("redirect_uri", redirect_uri),
        ("state", "s1"),
        ("scope", scope),
        ("resource", "http://mock/mcp/x"),
        (
            "code_challenge",
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
        ),
        ("code_challenge_method", "S256"),
    ]);
    authorize
}

async fn status_of(url: &url::Url) -> u16 {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .get(url.as_str())
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test]
async fn a_loose_server_takes_any_client_at_a_loopback_address_and_lists_what_was_asked() {
    let base = mocks().await;
    let client = "https://tool.example/client.json";
    let back = "http://127.0.0.1:4000/callback";
    let post = |body: Value| {
        let url = format!("{base}/upstream-oauth/control");
        async move {
            reqwest::Client::new()
                .post(url)
                .json(&body)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
        }
    };
    // As it is by default: a client it has not registered is refused.
    assert_eq!(
        status_of(&authorize_url(&base, client, back, "a")).await,
        400
    );

    post(json!({ "looseClients": true })).await;
    assert_eq!(
        status_of(&authorize_url(&base, client, back, "a b")).await,
        302
    );
    assert_eq!(
        status_of(&authorize_url(
            &base,
            "sekisho-pi",
            "http://localhost:7777/oauth/callback",
            ""
        ))
        .await,
        302,
        "any name, and localhost"
    );
    // Never a redirect off the machine, or to a page that isn't the tool's.
    for elsewhere in [
        "https://evil.example/cb",
        "http://10.0.0.5:4000/cb",
        "myapp://cb",
    ] {
        assert_eq!(
            status_of(&authorize_url(&base, client, elsewhere, "a")).await,
            400,
            "{elsewhere}"
        );
    }

    // What was asked, in order: the accepted ones only.
    let log: Vec<Value> = reqwest::get(format!("{base}/upstream-oauth/log"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        log,
        [
            json!({ "client_id": client, "redirect_uri": back, "scope": "a b",
                    "resource": "http://mock/mcp/x" }),
            json!({ "client_id": "sekisho-pi", "redirect_uri": "http://localhost:7777/oauth/callback",
                    "scope": "", "resource": "http://mock/mcp/x" }),
        ]
    );

    post(json!({ "looseClients": false })).await;
    assert_eq!(
        status_of(&authorize_url(&base, client, back, "a")).await,
        400,
        "strict again"
    );
}

#[tokio::test]
async fn the_authorization_server_describes_itself_wherever_a_tool_looks() {
    let base = mocks().await;
    // RFC 8414 puts the name of a path issuer after the well-known part; the
    // other paths are where a tool that doesn't do that looks: OpenID's, on
    // the issuer's path, and both of them on the host's.
    let paths = [
        "/.well-known/oauth-authorization-server/upstream-oauth",
        "/upstream-oauth/.well-known/oauth-authorization-server",
        "/upstream-oauth/.well-known/openid-configuration",
        "/.well-known/oauth-authorization-server",
        "/.well-known/openid-configuration",
    ];
    for path in paths {
        let found: Value = reqwest::get(format!("{base}{path}"))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(found["issuer"], format!("{base}/upstream-oauth"), "{path}");
        assert_eq!(
            found["registration_endpoint"],
            format!("{base}/upstream-oauth/register"),
            "{path}"
        );
    }
}

#[tokio::test]
async fn the_log_says_which_requests_the_server_refused_and_how() {
    let base = mocks().await;
    let server = format!("{base}/mcp/logged/auth-oauth/scope-a.b");
    post_initialize(&server, None).await;
    let (_, narrow) = sign_in(&base, &server, "a").await;
    post_initialize(&server, narrow["access_token"].as_str()).await;
    let (_, full) = sign_in(&base, &server, "a b").await;
    post_initialize(&server, full["access_token"].as_str()).await;

    let log: Vec<Value> = reqwest::get(format!("{base}/mcp-requests/logged"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let refused: Vec<&Value> = log.iter().map(|r| &r["refused"]).collect();
    assert_eq!(
        refused,
        [&json!(401), &json!(403), &Value::Null],
        "no token, too narrow a token, a token that does"
    );
}
