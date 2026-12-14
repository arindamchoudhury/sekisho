//! An A2A route's hooks: who may call an agent and with what (`extAuthz`),
//! and what the stream guard does with the agent's answers (`ext_proc`).

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::HeaderMap as ReplyHeaders;
use sekisho_a2a::rules::TaskIds;
use sekisho_catalog::card::check_card;
use sekisho_catalog::model::{A2aAgentSpec, CheckedEntry, EntrySpec};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::caller_token;
use sekisho_core::keys::EnvKeyId;
use sekisho_core::names::EnvName;
use sekisho_core::secret_box::SecretBox;
use sekisho_core::subject_token::SubjectKey;
use sekisho_hooks::a2a::{CallerSigner, MAX_BODY};
use sekisho_hooks::authz::{A2aAuthz, HooksState, McpAuthz, router};
use sekisho_hooks::cache::AuthCache;
use sekisho_hooks::drain::Drain;
use sekisho_hooks::extproc::StreamGuard;
use sekisho_hooks::mcp_guard::{Caller, McpGuard, ToolMessage, UpstreamRefusals};
use sekisho_hooks::tally::Tallies;
use sekisho_proto::common::HeaderValue;
use sekisho_proto::ext_proc::body_mutation::Mutation;
use sekisho_proto::ext_proc::external_processor_client::ExternalProcessorClient;
use sekisho_proto::ext_proc::external_processor_server::ExternalProcessorServer;
use sekisho_proto::ext_proc::processing_request::Request;
use sekisho_proto::ext_proc::processing_response::Response;
use sekisho_proto::ext_proc::{
    HeaderMap, HttpBody, HttpHeaders, ProcessingRequest, ProcessingResponse,
};
use sekisho_store::{
    EnvAgent, EnvironmentSpec, FoundEntry, IdsAdmitted, NewSource, Store, SyncFound, SyncOutcome,
    SyncRecord,
};
use sekisho_testkit::TestStore;
use sekisho_testkit::people::{person, rebound, session_token};
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::ReceiverStream;
use tonic::Streaming;
use tonic::transport::Channel;
use uuid::Uuid;

const ISSUER: &str = "https://sekisho.test";
const WEATHER: &str = "https://weather.example.com/a2a";
const WHO: &str = "https://who.example.com/a2a";
const LEGACY: &str = "https://legacy.example.com/a2a";

fn v10_card(url: &str) -> Value {
    json!({
        "name": "Agent",
        "description": "An agent.",
        "version": "1.0.0",
        "supportedInterfaces": [
            {"url": url, "protocolBinding": "JSONRPC", "protocolVersion": "1.0"}
        ],
        "capabilities": {"streaming": true},
        "skills": []
    })
}

fn v03_card(url: &str) -> Value {
    json!({
        "name": "Agent",
        "description": "An agent.",
        "version": "1.0.0",
        "protocolVersion": "0.3.0",
        "url": url,
        "preferredTransport": "JSONRPC",
        "capabilities": {"streaming": false},
        "skills": []
    })
}

fn agent_at(name: &str, url: &str, card: Option<Value>, caller_identity: bool) -> CheckedEntry {
    CheckedEntry {
        kind: EntryKind::A2aAgent,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::A2aAgent(A2aAgentSpec {
            description: format!("The {name} agent."),
            url: url.into(),
            card_url: Some(format!("{url}/.well-known/agent-card.json")),
            card: card.map(|c| check_card(c.to_string().as_bytes()).unwrap()),
            caller_identity,
        }),
        files: Vec::new(),
    }
}

async fn catalog(store: &Store, sb: &SecretBox, entries: Vec<CheckedEntry>) {
    let admin = person(store, "admin@example.com", &["eng"]).await;
    let source = "agents";
    store
        .add_source(
            sb,
            NewSource {
                name: SourceName::parse(source).unwrap(),
                kind: SourceKind::Catalog,
                url: SourceUrl::parse("https://git.example.com/agents.git", false).unwrap(),
                git_ref: None,
                folder: Folder::default(),
                username: None,
                token: None,
                allow_private_network: false,
            },
            admin,
        )
        .await
        .unwrap();
    let now = OffsetDateTime::now_utc();
    let record = SyncRecord {
        settings_at: None,
        commit: Some("c1".into()),
        started_at: now,
        finished_at: now,
        outcome: SyncOutcome::Ok(SyncFound {
            entries: entries.into_iter().map(FoundEntry::from_checked).collect(),
            refused: Vec::new(),
            warnings: Vec::new(),
            vmcps: Vec::new(),
            environments: Value::Null,
        }),
    };
    let report = store
        .record_sync(
            sb,
            &SourceName::parse(source).unwrap(),
            record,
            now + time::Duration::hours(1),
        )
        .await
        .unwrap();
    assert!(report.refused.is_empty(), "{:?}", report.refused);
}

async fn environment(store: &Store, name: &str, agents: &[&str]) -> Uuid {
    let admin = person(store, "admin@example.com", &["eng"]).await;
    store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into()],
                a2a_agents: agents.iter().map(|a| EntryRef::parse(a).unwrap()).collect(),
                ..EnvironmentSpec::new(EnvName::parse(name).unwrap())
            },
            admin,
        )
        .await
        .unwrap()
        .id
}

/// These tests don't reach a server, so nothing is refused.
struct NoRefusals;

#[tonic::async_trait]
impl UpstreamRefusals for NoRefusals {
    async fn refused(
        &self,
        _: &Caller,
        _: &EnvName,
        _: &str,
        _: u16,
        _: Option<&str>,
    ) -> ToolMessage {
        unreachable!("no server answers here")
    }

    async fn url_elicitation(&self, _: &Caller, _: &EnvName, _: &str) -> ToolMessage {
        unreachable!("no server answers here")
    }
}

struct Rig {
    base: String,
    http: reqwest::Client,
    client: ExternalProcessorClient<Channel>,
    store: TestStore,
    env_id: Uuid,
    ana: Uuid,
    ana_key: EnvKeyId,
    ana_token: String,
    ben: Uuid,
    ben_token: String,
    /// Ana's CLI session token.
    cli: String,
    /// The same session, bound to the environment's MCP endpoint.
    mcp: String,
}

async fn rig() -> Rig {
    let (store, secret_box) = sekisho_testkit::store().await;
    catalog(
        &store,
        &secret_box,
        vec![
            agent_at("weather", WEATHER, Some(v10_card(WEATHER)), false),
            agent_at("who", WHO, Some(v10_card(WHO)), true),
            agent_at("legacy", LEGACY, Some(v03_card(LEGACY)), false),
            // No card: no interface.
            agent_at("blank", "https://blank.example.com/a2a", None, false),
            agent_at(
                "elsewhere",
                "https://elsewhere.example.com/a2a",
                Some(v10_card("https://elsewhere.example.com/a2a")),
                false,
            ),
        ],
    )
    .await;
    let env_id = environment(&store, "data-team", &["weather", "who", "legacy", "blank"]).await;
    environment(&store, "ml-team", &["elsewhere"]).await;
    let env = EnvName::parse("data-team").unwrap();
    let expires = OffsetDateTime::now_utc() + time::Duration::days(1);
    let ana = person(&store, "ana@example.com", &["eng"]).await;
    let ben = person(&store, "ben@example.com", &["eng"]).await;
    let (ana_key, ana_token) = store
        .create_key(&env, ana, "ci", Some(expires))
        .await
        .unwrap();
    let (_, ben_token) = store
        .create_key(&env, ben, "ci-ben", Some(expires))
        .await
        .unwrap();
    let (cli, _) = session_token(&store, &secret_box, ISSUER, ana).await;
    let mcp = rebound(
        &store,
        &secret_box,
        &cli,
        &format!("{ISSUER}/env/data-team/mcp"),
    )
    .await;

    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    cache.spawn_refresh(store.clone());
    let clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync> = Arc::new(OffsetDateTime::now_utc);
    let state = HooksState {
        cache: Arc::clone(&cache),
        store: store.clone(),
        clock: Arc::clone(&clock),
        mcp: McpAuthz {
            subject_key: SubjectKey::new([7; 32]),
            gateway_url: ISSUER.into(),
        },
        a2a: A2aAuthz {
            signer: CallerSigner::new(secret_box.clone()),
        },
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let routes = router(state);
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });

    let guard = StreamGuard {
        cache: Arc::clone(&cache),
        store: store.clone(),
        clock,
        tallies: Tallies::new(),
        drain: Drain::new(),
        mcp: McpGuard {
            subject_key: SubjectKey::new([9; 32]),
            refusals: Arc::new(NoRefusals),
        },
    };
    let grpc = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let grpc_addr = grpc.local_addr().unwrap();
    tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(ExternalProcessorServer::new(guard))
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(grpc)),
    );
    let client = ExternalProcessorClient::connect(format!("http://{grpc_addr}"))
        .await
        .unwrap();
    Rig {
        base: format!("http://{addr}"),
        http: reqwest::Client::new(),
        client,
        store,
        env_id,
        ana,
        ana_key: ana_key.id,
        ana_token,
        ben,
        ben_token,
        cli,
        mcp,
    }
}

struct Reply {
    status: u16,
    json: Value,
    headers: ReplyHeaders,
}

async fn send(rig: &Rig, method: &str, path: &str, token: Option<&str>, body: Vec<u8>) -> Reply {
    let mut request = rig
        .http
        .request(method.parse().unwrap(), format!("{}{path}", rig.base))
        .body(body);
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let text = response.text().await.unwrap();
    Reply {
        status,
        json: serde_json::from_str(&text).unwrap_or(Value::Null),
        headers,
    }
}

async fn post(rig: &Rig, agent: &str, token: Option<&str>, body: &Value) -> Reply {
    post_raw(rig, agent, token, body.to_string().into_bytes()).await
}

async fn post_raw(rig: &Rig, agent: &str, token: Option<&str>, body: Vec<u8>) -> Reply {
    let path = format!("/env/data-team/a2a/{agent}");
    send(rig, "POST", &path, token, body).await
}

fn send_message(id: u64, task: Option<&str>, context: Option<&str>) -> Value {
    let mut message = json!({"role": "ROLE_USER", "parts": [{"text": "hello"}]});
    if let Some(task) = task {
        message["taskId"] = json!(task);
    }
    if let Some(context) = context {
        message["contextId"] = json!(context);
    }
    json!({"jsonrpc": "2.0", "id": id, "method": "SendMessage", "params": {"message": message}})
}

fn get_task(id: u64, task: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "GetTask", "params": {"id": task}})
}

fn caller_token_of(reply: &Reply) -> Option<String> {
    reply
        .headers
        .get("x-sekisho-caller")
        .map(|v| v.to_str().unwrap().to_owned())
}

async fn agent(rig: &Rig, name: &str) -> EnvAgent {
    rig.store
        .env_agents(&[rig.env_id], false)
        .await
        .unwrap()
        .remove(&rig.env_id)
        .unwrap()
        .unwrap()
        .into_iter()
        .find(|a| a.target == name)
        .unwrap()
}

fn ids(tasks: &[&str], contexts: &[&str]) -> TaskIds {
    TaskIds {
        tasks: tasks.iter().map(|s| (*s).to_owned()).collect(),
        contexts: contexts.iter().map(|s| (*s).to_owned()).collect(),
    }
}

// ---- extAuthz ----

#[tokio::test]
async fn a_request_that_may_go_on_is_let_through_without_a_caller_token() {
    let rig = rig().await;
    let reply = post(
        &rig,
        "weather",
        Some(&rig.ana_token),
        &send_message(1, None, None),
    )
    .await;
    assert_eq!(reply.status, 200);
    assert_eq!(caller_token_of(&reply), None);
    assert_eq!(reply.headers["x-sekisho-env"], "data-team");
    assert_eq!(reply.headers["x-sekisho-person"], rig.ana.to_string());
}

#[tokio::test]
async fn an_agent_that_is_not_called_is_one_404_whatever_the_reason() {
    let rig = rig().await;
    let body = send_message(1, None, None);
    let mut replies = Vec::new();
    // Not in the catalog, without an interface, and in another environment.
    for name in ["nobody", "blank", "elsewhere"] {
        replies.push(post(&rig, name, Some(&rig.ana_token), &body).await);
    }
    for reply in &replies {
        assert_eq!(reply.status, 404);
        assert_eq!(reply.json, replies[0].json);
    }
    assert_eq!(
        replies[0].json,
        json!({"error": "not_found", "message": "no such agent"})
    );
}

#[tokio::test]
async fn the_credential_is_checked_before_the_agent_is_looked_up() {
    let rig = rig().await;
    let body = send_message(1, None, None);
    for token in [None, Some("sek_nope_nope")] {
        let there = post(&rig, "weather", token, &body).await;
        let gone = post(&rig, "nobody", token, &body).await;
        assert_ne!(there.status, 404, "{token:?}");
        assert_eq!(there.status, gone.status, "{token:?}");
        assert_eq!(there.json, gone.json, "{token:?}");
    }
}

#[tokio::test]
async fn each_refusal_says_why() {
    let rig = rig().await;
    let push = json!({
        "jsonrpc": "2.0", "id": 1, "method": "SendMessage",
        "params": {
            "message": {"role": "ROLE_USER", "parts": []},
            "configuration": {"taskPushNotificationConfig": {"url": "https://x.example.com"}}
        }
    });
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "ListTasks", "params": {}});
    let unknown = json!({"jsonrpc": "2.0", "id": 1, "method": "Frobnicate"});
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (b"not json".to_vec(), "not_json"),
        (Vec::new(), "not_json"),
        (b"[{}]".to_vec(), "batch"),
        (
            br#"{"method":"GetTask","method":"CancelTask"}"#.to_vec(),
            "duplicate_key",
        ),
        (
            br#"{"method":"GetTask","Params":{"id":"anas"}}"#.to_vec(),
            "respelled_key",
        ),
        (unknown.to_string().into_bytes(), "method_not_allowed"),
        (push.to_string().into_bytes(), "push_notifications"),
        (list.to_string().into_bytes(), "list_tasks"),
    ];
    for (body, reason) in cases {
        let reply = post_raw(&rig, "weather", Some(&rig.ana_token), body).await;
        assert_eq!(reply.status, 403, "{reason}");
        assert_eq!(reply.json["error"], "a2a_refused", "{reason}");
        assert_eq!(reply.json["reason"], reason);
        assert!(
            reply.json["message"]
                .as_str()
                .is_some_and(|m| !m.is_empty())
        );
    }
}

#[tokio::test]
async fn only_a_method_of_the_interfaces_version_is_passed() {
    let rig = rig().await;
    let old = json!({"jsonrpc": "2.0", "id": 1, "method": "message/send", "params": {"message": {"role": "user", "parts": []}}});
    let new = send_message(1, None, None);
    for (agent, body, passes) in [
        ("weather", &old, false),
        ("weather", &new, true),
        ("legacy", &old, true),
        ("legacy", &new, false),
    ] {
        let reply = post(&rig, agent, Some(&rig.ana_token), body).await;
        if passes {
            assert_eq!(reply.status, 200, "{agent}");
        } else {
            assert_eq!(reply.status, 403, "{agent}");
            assert_eq!(reply.json["reason"], "method_not_allowed", "{agent}");
        }
    }
}

#[tokio::test]
async fn a_list_of_tasks_goes_only_to_an_agent_that_is_told_who_calls() {
    let rig = rig().await;
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "ListTasks", "params": {}});
    assert_eq!(
        post(&rig, "who", Some(&rig.ana_token), &list).await.status,
        200
    );
    assert_eq!(
        post(&rig, "weather", Some(&rig.ana_token), &list)
            .await
            .status,
        403
    );
}

#[tokio::test]
async fn the_caller_token_goes_only_to_an_agent_that_asked_and_verifies() {
    let rig = rig().await;
    let body = send_message(1, None, None);
    let reply = post(&rig, "who", Some(&rig.ana_token), &body).await;
    assert_eq!(reply.status, 200);
    let token = caller_token_of(&reply).expect("a caller token");
    let now = OffsetDateTime::now_utc();
    let keys = rig.store.published_keys(now).await.unwrap();
    let claims = caller_token::verify(
        &token,
        |kid| keys.iter().find(|k| k.kid == kid).cloned(),
        ISSUER,
        WHO,
        now,
    )
    .unwrap();
    assert_eq!(claims.sub, rig.ana.to_string());
    assert_eq!(claims.env, "data-team");
    assert_eq!(claims.key.as_deref(), Some(rig.ana_key.as_str()));
    // Bound to this agent: another's URL doesn't verify it.
    assert!(
        caller_token::verify(
            &token,
            |kid| keys.iter().find(|k| k.kid == kid).cloned(),
            ISSUER,
            WEATHER,
            now,
        )
        .is_err()
    );
    // A session carries no key.
    let session = post(&rig, "who", Some(&rig.cli), &body).await;
    let claims = caller_token::unverified_claims(&caller_token_of(&session).unwrap()).unwrap();
    assert!(claims.get("key").is_none());
    // Nothing to an agent that didn't ask.
    assert_eq!(
        caller_token_of(&post(&rig, "weather", Some(&rig.ana_token), &body).await),
        None
    );
}

#[tokio::test]
async fn an_mcp_endpoints_token_is_refused_but_a_cli_token_is_not() {
    let rig = rig().await;
    let body = send_message(1, None, None);
    let route = post(&rig, "weather", Some(&rig.mcp), &body).await;
    assert_eq!(route.json["reason"], "invalid_token");
    assert!(
        route.status == 401 || route.status == 403,
        "{}",
        route.status
    );
    let card = send(
        &rig,
        "GET",
        "/env/data-team/a2a/weather/.well-known/agent-card.json",
        Some(&rig.mcp),
        Vec::new(),
    )
    .await;
    assert_eq!(card.json["reason"], "invalid_token");
    assert_eq!(
        post(&rig, "weather", Some(&rig.cli), &body).await.status,
        200
    );
}

#[tokio::test]
async fn a_card_is_for_people_who_may_use_the_environment() {
    let rig = rig().await;
    let card = |agent: &str| format!("/env/data-team/a2a/{agent}/.well-known/agent-card.json");
    let ok = send(
        &rig,
        "GET",
        &card("weather"),
        Some(&rig.ana_token),
        Vec::new(),
    )
    .await;
    assert_eq!(ok.status, 200);
    let gone = send(
        &rig,
        "GET",
        &card("nobody"),
        Some(&rig.ana_token),
        Vec::new(),
    )
    .await;
    assert_eq!(gone.status, 404);
    let blank = send(
        &rig,
        "GET",
        &card("blank"),
        Some(&rig.ana_token),
        Vec::new(),
    )
    .await;
    assert_eq!((blank.status, &blank.json), (404, &gone.json));
    let anonymous = send(&rig, "GET", &card("weather"), None, Vec::new()).await;
    assert_ne!(anonymous.status, 200);
    // A card is read, not posted to; a route is posted to, not read.
    let posted = send(
        &rig,
        "POST",
        &card("weather"),
        Some(&rig.ana_token),
        Vec::new(),
    )
    .await;
    assert_eq!(posted.status, 404);
    let read = send(
        &rig,
        "GET",
        "/env/data-team/a2a/weather",
        Some(&rig.ana_token),
        Vec::new(),
    )
    .await;
    assert_eq!(read.status, 404);
}

/// A SendMessage of exactly `size` bytes.
fn message_of_size(size: usize) -> Vec<u8> {
    let empty = send_message(1, None, None)
        .to_string()
        .replace("hello", "")
        .len();
    let mut message = send_message(1, None, None).to_string();
    message = message.replace("hello", &"x".repeat(size - empty));
    assert_eq!(message.len(), size);
    message.into_bytes()
}

#[tokio::test]
async fn a_body_at_the_limit_goes_on_and_one_byte_over_does_not() {
    let rig = rig().await;
    let at = post_raw(
        &rig,
        "weather",
        Some(&rig.ana_token),
        message_of_size(MAX_BODY),
    )
    .await;
    assert_eq!(at.status, 200);
    let over = post_raw(
        &rig,
        "weather",
        Some(&rig.ana_token),
        message_of_size(MAX_BODY + 1),
    )
    .await;
    assert_eq!(over.status, 413);
    assert_eq!(over.json["reason"], "too_large");
}

#[tokio::test]
async fn a_task_or_context_is_its_creators_and_others_hear_task_not_found() {
    let rig = rig().await;
    let weather = agent(&rig, "weather").await;
    let now = OffsetDateTime::now_utc();
    rig.store
        .remember_a2a_ids(
            weather.entry_id,
            "data-team",
            rig.ana,
            &ids(&["t1"], &["c1"]),
            now,
        )
        .await
        .unwrap();
    let not_found = |id: u64| json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32001, "message": "Task not found"}});
    // Ben can't read, cancel or continue Ana's task, or join her context.
    let ben = Some(rig.ben_token.as_str());
    for (id, body) in [
        (7, get_task(7, "t1")),
        (8, send_message(8, Some("t1"), None)),
        (9, send_message(9, None, Some("c1"))),
    ] {
        let reply = post(&rig, "weather", ben, &body).await;
        assert_eq!(reply.status, 404, "{body}");
        assert_eq!(reply.json, not_found(id), "{body}");
    }
    // A task nobody has is the same answer, for anyone.
    let nobody = post(&rig, "weather", Some(&rig.ana_token), &get_task(5, "nope")).await;
    assert_eq!((nobody.status, nobody.json), (404, not_found(5)));
    // Ana can.
    for body in [get_task(1, "t1"), send_message(2, Some("t1"), Some("c1"))] {
        assert_eq!(
            post(&rig, "weather", Some(&rig.ana_token), &body)
                .await
                .status,
            200
        );
    }
    // The same IDs on another agent are another agent's.
    assert_eq!(post(&rig, "who", ben, &get_task(3, "t1")).await.status, 404);
    // A new context is the first caller's from the first send.
    assert_eq!(
        post(&rig, "weather", ben, &send_message(4, None, Some("c2")))
            .await
            .status,
        200
    );
    let ana = Some(rig.ana_token.as_str());
    let taken = post(&rig, "weather", ana, &send_message(6, None, Some("c2"))).await;
    assert_eq!((taken.status, taken.json), (404, not_found(6)));
}

// ---- ext_proc ----

fn message(request: Request) -> ProcessingRequest {
    ProcessingRequest {
        request: Some(request),
        ..Default::default()
    }
}

fn header(key: &str, value: &str) -> HeaderValue {
    HeaderValue {
        key: key.into(),
        value: String::new(),
        raw_value: value.as_bytes().to_vec(),
    }
}

type Tx = mpsc::Sender<ProcessingRequest>;

/// Opens a stream for a call to `agent` and returns it after the answer to
/// the request headers.
async fn open(rig: &Rig, agent: &str, token: &str) -> (Tx, Streaming<ProcessingResponse>) {
    let (tx, rx) = mpsc::channel(8);
    tx.send(message(Request::RequestHeaders(HttpHeaders {
        headers: Some(HeaderMap {
            headers: vec![
                header(":path", &format!("/env/data-team/a2a/{agent}")),
                header("authorization", &format!("Bearer {token}")),
            ],
        }),
        end_of_stream: true,
    })))
    .await
    .unwrap();
    let mut out = rig
        .client
        .clone()
        .process(ReceiverStream::new(rx))
        .await
        .unwrap()
        .into_inner();
    let first = next(&mut out).await.expect("an answer");
    assert!(
        matches!(first.response, Some(Response::RequestHeaders(_))),
        "{first:?}"
    );
    (tx, out)
}

async fn next(out: &mut Streaming<ProcessingResponse>) -> Option<ProcessingResponse> {
    timeout(Duration::from_secs(3), out.next())
        .await
        .expect("an answer within 3 s")
        .map(|r| r.unwrap())
}

async fn answer_headers(tx: &Tx, content_type: &str) {
    tx.send(message(Request::ResponseHeaders(HttpHeaders {
        headers: Some(HeaderMap {
            headers: vec![
                header(":status", "200"),
                header("content-type", content_type),
            ],
        }),
        end_of_stream: false,
    })))
    .await
    .unwrap();
}

async fn chunk(tx: &Tx, bytes: &[u8], end: bool) {
    tx.send(message(Request::ResponseBody(HttpBody {
        body: bytes.to_vec(),
        end_of_stream: end,
    })))
    .await
    .unwrap();
}

fn released(answer: &ProcessingResponse) -> (Vec<u8>, bool) {
    let Some(Response::ResponseBody(body)) = &answer.response else {
        panic!("not a body answer: {answer:?}")
    };
    match body
        .response
        .as_ref()
        .and_then(|c| c.body_mutation.as_ref())
        .and_then(|m| m.mutation.as_ref())
    {
        Some(Mutation::StreamedResponse(streamed)) => {
            (streamed.body.clone(), streamed.end_of_stream)
        }
        other => panic!("not a streamed mutation: {other:?}"),
    }
}

fn immediate(answer: &ProcessingResponse) -> (i32, Value) {
    let Some(Response::ImmediateResponse(immediate)) = &answer.response else {
        panic!("not immediate: {answer:?}")
    };
    (
        immediate.status.as_ref().unwrap().code,
        serde_json::from_str(&immediate.body).unwrap(),
    )
}

async fn admits(rig: &Rig, agent: &EnvAgent, user: Uuid, ids: &TaskIds) -> IdsAdmitted {
    rig.store
        .admit_a2a_ids(
            agent.entry_id,
            "data-team",
            user,
            ids,
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap()
}

fn task_answer(id: &str, context: &str) -> Vec<u8> {
    json!({"jsonrpc": "2.0", "id": 1, "result": {"task": {"id": id, "contextId": context, "status": {"state": "TASK_STATE_WORKING"}}}})
        .to_string()
        .into_bytes()
}

#[tokio::test]
async fn a_json_answer_is_held_whole_and_recorded_before_it_is_released() {
    let rig = rig().await;
    let weather = agent(&rig, "weather").await;
    let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
    answer_headers(&tx, "application/json; charset=utf-8").await;
    assert!(matches!(
        next(&mut out).await.unwrap().response,
        Some(Response::ResponseHeaders(_))
    ));
    let all = task_answer("t-new", "c-new");
    let (first, second) = all.split_at(20);
    chunk(&tx, first, false).await;
    let held = next(&mut out).await.unwrap();
    assert_eq!(released(&held), (Vec::new(), false));
    // Nothing is named yet, so nothing is anyone's.
    assert_eq!(
        admits(&rig, &weather, rig.ben, &ids(&["t-new"], &[])).await,
        IdsAdmitted::UnknownTask
    );
    chunk(&tx, second, true).await;
    let done = next(&mut out).await.unwrap();
    // By the time the answer is out, the IDs are Ana's.
    assert_eq!(
        admits(&rig, &weather, rig.ana, &ids(&["t-new"], &["c-new"])).await,
        IdsAdmitted::Yes
    );
    assert_eq!(
        admits(&rig, &weather, rig.ben, &ids(&["t-new"], &[])).await,
        IdsAdmitted::UnknownTask
    );
    assert_eq!(released(&done), (all, true));
}

#[tokio::test]
async fn an_event_stream_is_released_one_whole_event_at_a_time() {
    let rig = rig().await;
    let weather = agent(&rig, "weather").await;
    let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
    answer_headers(&tx, "text/event-stream").await;
    next(&mut out).await.unwrap();
    let one = format!(
        "data: {}\n\n",
        String::from_utf8(task_answer("t1", "c1")).unwrap()
    );
    let two = format!(
        "data: {}\r\n\r\n",
        String::from_utf8(task_answer("t2", "c2")).unwrap()
    );
    let (head, tail) = two.split_at(10);
    chunk(&tx, format!("{one}{head}").as_bytes(), false).await;
    let first = next(&mut out).await.unwrap();
    assert_eq!(released(&first).0, one.as_bytes());
    assert_eq!(
        admits(&rig, &weather, rig.ben, &ids(&["t1"], &[])).await,
        IdsAdmitted::UnknownTask
    );
    assert_eq!(
        admits(&rig, &weather, rig.ana, &ids(&["t2"], &[])).await,
        IdsAdmitted::UnknownTask,
        "an event not yet whole names nothing"
    );
    chunk(&tx, tail.as_bytes(), true).await;
    let last = next(&mut out).await.unwrap();
    assert_eq!(released(&last), (two.into_bytes(), true));
    assert_eq!(
        admits(&rig, &weather, rig.ana, &ids(&["t2"], &["c2"])).await,
        IdsAdmitted::Yes
    );
}

#[tokio::test]
async fn an_answer_naming_someone_elses_task_never_reaches_the_client() {
    let rig = rig().await;
    let weather = agent(&rig, "weather").await;
    rig.store
        .remember_a2a_ids(
            weather.entry_id,
            "data-team",
            rig.ben,
            &ids(&["bens"], &[]),
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
    answer_headers(&tx, "application/json").await;
    next(&mut out).await.unwrap();
    chunk(&tx, &task_answer("bens", "c9"), true).await;
    let cut = next(&mut out).await.unwrap();
    assert_eq!(
        immediate(&cut),
        (
            502,
            json!({"error": "bad_gateway", "reason": "unrecorded_ids"})
        )
    );
    assert!(next(&mut out).await.is_none());
    // And the context in that answer wasn't claimed.
    assert_eq!(
        admits(&rig, &weather, rig.ben, &ids(&[], &["c9"])).await,
        IdsAdmitted::Yes
    );
}

#[tokio::test]
async fn an_answer_that_is_neither_json_nor_events_passes_as_it_is() {
    let rig = rig().await;
    let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
    answer_headers(&tx, "text/plain").await;
    next(&mut out).await.unwrap();
    chunk(&tx, b"some text", false).await;
    assert_eq!(
        released(&next(&mut out).await.unwrap()),
        (b"some text".to_vec(), false)
    );
}

/// Nothing in a compressed answer, or in one that says it is JSON and isn't,
/// can be read, so no ID in it would be recorded as the caller's: such an
/// answer ends with a 502 instead of leaving the caller unable to use it.
#[tokio::test]
async fn an_answer_that_cannot_be_read_ends_instead_of_going_unrecorded() {
    let rig = rig().await;
    // Compressed: refused at its headers.
    let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
    tx.send(message(Request::ResponseHeaders(HttpHeaders {
        headers: Some(HeaderMap {
            headers: vec![
                header(":status", "200"),
                header("content-type", "application/json"),
                header("content-encoding", "gzip"),
            ],
        }),
        end_of_stream: false,
    })))
    .await
    .unwrap();
    assert_eq!(
        immediate(&next(&mut out).await.unwrap()),
        (
            502,
            json!({"error": "bad_gateway", "reason": "encoded_answer"})
        )
    );
    // Said to be JSON, isn't.
    let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
    answer_headers(&tx, "application/json").await;
    next(&mut out).await.unwrap();
    chunk(&tx, b"\x1f\x8b not json", true).await;
    assert_eq!(
        immediate(&next(&mut out).await.unwrap()),
        (
            502,
            json!({"error": "bad_gateway", "reason": "unreadable_answer"})
        )
    );
    // An empty one names nothing and passes.
    let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
    answer_headers(&tx, "application/json").await;
    next(&mut out).await.unwrap();
    chunk(&tx, b"", true).await;
    assert_eq!(released(&next(&mut out).await.unwrap()), (Vec::new(), true));
}

#[tokio::test]
async fn a_stream_for_an_agent_that_is_gone_is_a_404() {
    let rig = rig().await;
    let (_tx, mut out) = open_missing(&rig, "nobody").await;
    let answer = next(&mut out).await.expect("an answer");
    assert_eq!(
        immediate(&answer),
        (
            404,
            json!({"error": "not_found", "reason": "no_such_agent"})
        )
    );
}

/// Like [`open`], for a stream the guard answers at once.
async fn open_missing(rig: &Rig, agent: &str) -> (Tx, Streaming<ProcessingResponse>) {
    let (tx, rx) = mpsc::channel(8);
    tx.send(message(Request::RequestHeaders(HttpHeaders {
        headers: Some(HeaderMap {
            headers: vec![
                header(":path", &format!("/env/data-team/a2a/{agent}")),
                header("authorization", &format!("Bearer {}", rig.ana_token)),
            ],
        }),
        end_of_stream: true,
    })))
    .await
    .unwrap();
    let out = rig
        .client
        .clone()
        .process(ReceiverStream::new(rx))
        .await
        .unwrap()
        .into_inner();
    (tx, out)
}

#[tokio::test]
async fn revoking_the_key_cuts_a_running_answer_within_two_seconds() {
    let rig = rig().await;
    let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
    answer_headers(&tx, "text/event-stream").await;
    next(&mut out).await.unwrap();
    rig.store.revoke_key(&rig.ana_key).await.unwrap();
    // Nothing is sent: the guard looks by itself.
    let cut = timeout(Duration::from_secs(2), out.next())
        .await
        .expect("cut within 2 s")
        .unwrap()
        .unwrap();
    assert_eq!(
        immediate(&cut),
        (403, json!({"error": "forbidden", "reason": "revoked"}))
    );
}

#[tokio::test]
async fn an_agent_taken_out_of_the_environment_ends_its_running_answers() {
    let rig = rig().await;
    let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
    answer_headers(&tx, "text/event-stream").await;
    next(&mut out).await.unwrap();
    environment(&rig.store, "data-team", &["who", "legacy"]).await;
    let cut = timeout(Duration::from_secs(3), out.next())
        .await
        .expect("cut within 3 s")
        .unwrap()
        .unwrap();
    assert_eq!(
        immediate(&cut),
        (
            403,
            json!({"error": "forbidden", "reason": "agent_removed"})
        )
    );
}
