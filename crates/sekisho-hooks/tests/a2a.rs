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
use sekisho_core::agents::{AgentLevel, Subject};
use sekisho_core::audit::AuditContext;
use sekisho_core::caller_token::{self, CallerKind};
use sekisho_core::keys::{EnvKeyId, hash_secret};
use sekisho_core::names::{AgentName, EnvName, GroupName};
use sekisho_core::secret_box::SecretBox;
use sekisho_core::subject_token::SubjectKey;
use sekisho_hooks::a2a::{CallerSigner, MAX_BODY};
use sekisho_hooks::authz::{A2aAuthz, HooksState, McpAuthz, router};
use sekisho_hooks::cache::AuthCache;
use sekisho_hooks::drain::Drain;
use sekisho_hooks::extproc::StreamGuard;
use sekisho_hooks::mcp_guard::{Caller, McpGuard, ToolMessage, UpstreamRefusals};
use sekisho_hooks::ratelimit::Charger;
use sekisho_hooks::tally::Tallies;
use sekisho_proto::common::HeaderValue;
use sekisho_proto::ext_proc::body_mutation::Mutation;
use sekisho_proto::ext_proc::external_processor_client::ExternalProcessorClient;
use sekisho_proto::ext_proc::external_processor_server::ExternalProcessorServer;
use sekisho_proto::ext_proc::processing_request::Request;
use sekisho_proto::ext_proc::processing_response::Response;
use sekisho_proto::ext_proc::{
    HeaderMap, HttpBody, HttpHeaders, HttpTrailers, ProcessingRequest, ProcessingResponse,
};
use sekisho_store::{
    EntryKey, EnvAgent, EnvironmentSpec, FoundEntry, IdsAdmitted, NewSource, Store, SyncFound,
    SyncOutcome, SyncRecord,
};
use sekisho_testkit::TestStore;
use sekisho_testkit::audit::{AuditRow, CallRow};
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
            &AuditContext::system(),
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
            &AuditContext::system(),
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
                // `bots` is the group the tests of agents as callers use.
                access_groups: vec!["github/eng".into(), "bots".into()],
                a2a_agents: agents.iter().map(|a| EntryRef::parse(a).unwrap()).collect(),
                ..EnvironmentSpec::new(EnvName::parse(name).unwrap())
            },
            admin,
            &AuditContext::system(),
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
    cache: Arc<AuthCache>,
    /// Made the catalog and the environments.
    admin: Uuid,
    ana: Uuid,
    ana_key: EnvKeyId,
    ana_token: String,
    ben: Uuid,
    ben_token: String,
    /// Ana's CLI session token.
    cli: String,
    /// The same session, bound to the environment's MCP endpoint.
    mcp: String,
    audit: sekisho_store::audit::AuditWriter,
}

async fn rig() -> Rig {
    rig_with(&[]).await
}

/// A rig whose hooks take members of `admin_groups` for admins.
async fn rig_with(admin_groups: &[&str]) -> Rig {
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
    let admin = person(&store, "admin@example.com", &["eng"]).await;
    environment(&store, "ml-team", &["elsewhere"]).await;
    let env = EnvName::parse("data-team").unwrap();
    let expires = OffsetDateTime::now_utc() + time::Duration::days(1);
    let ana = person(&store, "ana@example.com", &["eng"]).await;
    let ben = person(&store, "ben@example.com", &["eng"]).await;
    let (ana_key, ana_token) = store
        .create_key(&env, ana, "ci", Some(expires), &AuditContext::system())
        .await
        .unwrap();
    let (_, ben_token) = store
        .create_key(&env, ben, "ci-ben", Some(expires), &AuditContext::system())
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

    let cache = AuthCache::load_with_admin_groups(
        &store,
        ISSUER.into(),
        ISSUER.into(),
        admin_groups.iter().map(|g| (*g).to_owned()).collect(),
    )
    .await
    .unwrap();
    cache.spawn_refresh(store.clone());
    let clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync> = Arc::new(OffsetDateTime::now_utc);
    let audit = sekisho_store::audit::AuditWriter::start(store.clone(), 1_000).0;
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
        audit: audit.clone(),
        trusted_proxies: Vec::new().into(),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let routes = router(state);
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });

    let guard = StreamGuard {
        cache: Arc::clone(&cache),
        store: store.clone(),
        audit: audit.clone(),
        clock,
        charger: Charger::new(
            Arc::clone(&cache),
            store.clone(),
            Arc::new(OffsetDateTime::now_utc),
            hash_secret("unused"),
            Tallies::new(),
            Drain::new(),
        ),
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
        cache,
        admin,
        ana,
        ana_key: ana_key.id,
        ana_token,
        ben,
        ben_token,
        cli,
        mcp,
        audit,
    }
}

struct Reply {
    status: u16,
    json: Value,
    text: String,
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
        text,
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
    // Said nothing about a tool (D228).
    assert_eq!(reply.headers["x-sekisho-tool"], "unknown");
    assert!(reply.headers.get("x-sekisho-tool-version").is_none());
}

/// D228: an A2A call's and card's answers name the coding tool too.
#[tokio::test]
async fn an_a2a_request_names_the_coding_tool() {
    let rig = rig().await;
    let card = "/env/data-team/a2a/weather/.well-known/agent-card.json";
    for (method, path) in [("POST", "/env/data-team/a2a/weather"), ("GET", card)] {
        let response = rig
            .http
            .request(method.parse().unwrap(), format!("{}{path}", rig.base))
            .bearer_auth(&rig.ana_token)
            .header("x-sekisho-tool", "codex")
            .header("user-agent", "codex_cli_rs/0.145.0 (linux)")
            .header("session-id", "s-9")
            .body(send_message(1, None, None).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{path}");
        let headers = response.headers();
        assert_eq!(headers["x-sekisho-tool"], "codex", "{path}");
        assert_eq!(headers["x-sekisho-tool-version"], "0.145.0", "{path}");
        assert_eq!(headers["x-sekisho-session"], "s-9", "{path}");
    }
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

/// Each refusal is a row (D359), with the caller and the reason. A key spelled
/// another way is an `auth.refused` (D332); the rest are `access.refused`.
#[tokio::test]
async fn a_refused_call_is_recorded() {
    let rig = rig().await;
    let respelled = br#"{"method":"GetTask","Params":{"id":"anas-zq4711"}}"#.to_vec();
    let unknown = json!({"jsonrpc": "2.0", "id": 1, "method": "Frobnicate-zq4711"});
    post_raw(&rig, "weather", Some(&rig.ana_token), respelled).await;
    post(&rig, "weather", Some(&rig.ana_token), &unknown).await;
    // An agent that isn't there is the client's own word: one kind of row.
    for agent in ["nosuch-1", "nosuch-2"] {
        let reply = post(&rig, agent, Some(&rig.ana_token), &unknown).await;
        assert_eq!(reply.status, 404);
    }
    rig.audit.flush().await;
    let rows = sekisho_testkit::audit::rows_but_changes(rig.store.pool()).await;
    let seen: Vec<_> = rows
        .iter()
        .map(|r| (r.event.as_str(), r.reason.as_deref().unwrap(), r.count))
        .collect();
    assert_eq!(
        seen,
        [
            ("auth.refused", "respelled_key", 1),
            ("access.refused", "method_not_allowed", 1),
            ("access.refused", "not_found", 2),
        ]
    );
    let secret = rig.ana_token.splitn(3, '_').nth(2).unwrap();
    for row in rows {
        assert_eq!(row.actor_id, Some(rig.ana));
        assert_eq!(row.credential_id.as_deref(), Some(rig.ana_key.as_str()));
        assert_eq!(row.environment_name.as_deref(), Some("data-team"));
        assert_eq!(row.route.as_deref(), Some("a2a"));
        for hidden in [secret, "zq4711", "nosuch"] {
            assert!(!row.text.contains(hidden), "{}", row.text);
        }
    }
}

/// Each of the reasons a call isn't passed on for has a row of its own, with
/// the caller's key and nothing of what was sent.
#[tokio::test]
async fn each_reason_a_call_is_not_passed_on_for_is_recorded() {
    let rig = rig().await;
    let push = json!({
        "jsonrpc": "2.0", "id": 1, "method": "SendMessage",
        "params": {
            "message": {"role": "ROLE_USER", "parts": []},
            "configuration": {"taskPushNotificationConfig": {"url": "https://zq4711.example.com"}}
        }
    });
    let list = json!({"jsonrpc": "2.0", "id": "zq4711", "method": "ListTasks", "params": {}});
    let cases = [
        (b"not json zq4711".to_vec(), "not_json"),
        (b"[{\"id\":\"zq4711\"}]".to_vec(), "batch"),
        (
            br#"{"method":"GetTask","method":"CancelTaskzq4711"}"#.to_vec(),
            "duplicate_key",
        ),
        (push.to_string().into_bytes(), "push_notifications"),
        (list.to_string().into_bytes(), "list_tasks"),
        (message_of_size(MAX_BODY + 1), "too_large"),
    ];
    for (body, reason) in &cases {
        let reply = post_raw(&rig, "weather", Some(&rig.ana_token), body.clone()).await;
        assert_eq!(reply.json["reason"], *reason);
    }

    rig.audit.flush().await;
    let rows = sekisho_testkit::audit::rows_but_changes(rig.store.pool()).await;
    let seen: Vec<_> = rows.iter().map(|r| r.reason.as_deref().unwrap()).collect();
    assert_eq!(seen, cases.map(|(_, reason)| reason));
    let secret = rig.ana_token.splitn(3, '_').nth(2).unwrap();
    for row in rows {
        assert_eq!(row.event, "access.refused");
        assert_eq!(row.outcome, "failure");
        assert_eq!(row.actor_id, Some(rig.ana));
        assert_eq!(row.credential_id.as_deref(), Some(rig.ana_key.as_str()));
        assert_eq!(row.environment_name.as_deref(), Some("data-team"));
        assert_eq!(row.route.as_deref(), Some("a2a"));
        for hidden in [secret, "zq4711", "hello"] {
            assert!(!row.text.contains(hidden), "{}", row.text);
        }
    }
}

/// Each row's reason and count, oldest first.
async fn reasons(rig: &Rig) -> Vec<(String, i64)> {
    rig.audit.flush().await;
    sekisho_testkit::audit::rows_but_changes(rig.store.pool())
        .await
        .into_iter()
        .map(|r| (r.reason.unwrap_or_default(), i64::from(r.count)))
        .collect()
}

impl Rig {
    /// Quarantines the catalog entry of `agent` and reads the cache again.
    async fn quarantine(&self, agent: &str) {
        self.store
            .quarantine(
                &entry_key(agent),
                "reported",
                self.admin,
                OffsetDateTime::now_utc(),
                &AuditContext::system(),
            )
            .await
            .unwrap();
        self.reload().await;
    }
}

/// A call to a quarantined agent, or a read of its card, is answered as one
/// to an agent that isn't there, and recorded as what it is (D359).
#[tokio::test]
async fn a_call_to_a_quarantined_agent_is_answered_as_before_and_recorded_so() {
    let rig = rig().await;
    rig.quarantine("weather").await;
    // Nothing is listed or callable by it.
    let env = EnvName::parse("data-team").unwrap();
    assert_eq!(rig.cache.a2a_agent(&env, "weather"), None);

    let body = send_message(1, None, None).to_string().into_bytes();
    let route = |agent: &str| format!("/env/data-team/a2a/{agent}");
    for (method, held, absent, body) in [
        ("POST", route("weather"), route("nobody"), body),
        ("GET", card_path("weather"), card_path("nobody"), Vec::new()),
    ] {
        let token = Some(rig.ana_token.as_str());
        let held = send(&rig, method, &held, token, body.clone()).await;
        let absent = send(&rig, method, &absent, token, body).await;
        assert_eq!(held.status, 404, "{method}");
        same_answer(&held, &absent, method);
    }
    // The call, then the card: each held one and then each absent one.
    assert_eq!(
        reasons(&rig).await,
        ["server_quarantined", "not_found"]
            .repeat(2)
            .into_iter()
            .map(|reason| (reason.to_owned(), 1))
            .collect::<Vec<_>>()
    );
    let secret = rig.ana_token.splitn(3, '_').nth(2).unwrap();
    let row = sekisho_testkit::audit::rows_but_changes(rig.store.pool())
        .await
        .remove(0);
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.actor_id, Some(rig.ana));
    assert_eq!(row.credential_id.as_deref(), Some(rig.ana_key.as_str()));
    assert_eq!(row.environment_name.as_deref(), Some("data-team"));
    assert_eq!(row.route.as_deref(), Some("a2a"));
    assert!(!row.text.contains(secret), "{}", row.text);
}

/// The guard records it too: for a call let in just before the quarantine,
/// and for a running answer the quarantine cuts.
#[tokio::test]
async fn the_guard_records_a_quarantined_agent() {
    let rig = rig().await;
    let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
    answer_headers(&tx, "text/event-stream").await;
    next(&mut out).await.unwrap();
    rig.quarantine("weather").await;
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
    assert_eq!(reasons(&rig).await, [("server_quarantined".into(), 1)]);

    let (_tx, mut out) = open_missing(&rig, "weather").await;
    assert_eq!(
        immediate(&next(&mut out).await.expect("an answer")),
        (
            404,
            json!({"error": "not_found", "reason": "no_such_agent"})
        )
    );
    assert_eq!(
        reasons(&rig).await,
        [
            ("server_quarantined".into(), 1),
            ("server_quarantined".into(), 1)
        ]
    );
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
    let (tx, out, _) = open_told(rig, agent, token, &[], &[]).await;
    (tx, out)
}

/// `open`, with more request `headers` and what agentgateway tells the guard
/// of the request (`requestAttributes`). Also the guard's first answer.
async fn open_told(
    rig: &Rig,
    agent: &str,
    token: &str,
    more: &[(&str, &str)],
    told: &[(&str, &str)],
) -> (Tx, Streaming<ProcessingResponse>, ProcessingResponse) {
    let (tx, rx) = mpsc::channel(8);
    let mut headers = vec![
        header(":path", &format!("/env/data-team/a2a/{agent}")),
        header("authorization", &format!("Bearer {token}")),
    ];
    headers.extend(more.iter().map(|(k, v)| header(k, v)));
    let mut request = message(Request::RequestHeaders(HttpHeaders {
        headers: Some(HeaderMap { headers }),
        end_of_stream: true,
    }));
    if !told.is_empty() {
        let fields = told.iter().map(|(k, v)| {
            let kind = Some(prost_types::value::Kind::StringValue((*v).to_owned()));
            ((*k).to_owned(), prost_types::Value { kind })
        });
        request.attributes.insert(
            "envoy.filters.http.ext_proc".to_owned(),
            prost_types::Struct {
                fields: fields.collect(),
            },
        );
    }
    tx.send(request).await.unwrap();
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
    (tx, out, first)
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

/// An event the guard can't read could name a task or a context that the
/// caller would then never own, so it ends the answer as a JSON one does.
#[tokio::test]
async fn an_event_that_cannot_be_read_ends_instead_of_going_unrecorded() {
    let rig = rig().await;
    let weather = agent(&rig, "weather").await;
    let answer = String::from_utf8(task_answer("t9", "c9")).unwrap();
    let surrogate = answer.replace("TASK_STATE_WORKING", r"\ud800");
    // Which of the two a client takes depends on its parser.
    let repeated = answer.replace(r#""status":"#, r#""contextId":"c8","status":"#);
    for data in [surrogate.as_str(), repeated.as_str(), "t9 c9"] {
        let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
        answer_headers(&tx, "text/event-stream").await;
        next(&mut out).await.unwrap();
        chunk(&tx, format!("data: {data}\n\n").as_bytes(), true).await;
        let cut = next(&mut out).await.unwrap();
        assert!(
            matches!(cut.response, Some(Response::ImmediateResponse(_))),
            "{data}: released {:?}",
            released(&cut)
        );
        assert_eq!(
            immediate(&cut),
            (
                502,
                json!({"error": "bad_gateway", "reason": "unreadable_answer"})
            )
        );
    }
    assert_eq!(
        admits(&rig, &weather, rig.ben, &ids(&[], &["c9"])).await,
        IdsAdmitted::Yes,
        "nothing was claimed"
    );
}

/// What a client can read, the guard reads too: the IDs are recorded as the
/// caller's before the event is released.
#[tokio::test]
async fn an_event_a_client_can_decode_is_recorded() {
    let rig = rig().await;
    let weather = agent(&rig, "weather").await;
    let data = |id: &str, context: &str| String::from_utf8(task_answer(id, context)).unwrap();
    let bom = format!("\u{feff}data: {}\n\n", data("t-bom", "c-bom")).into_bytes();
    let mut not_text = format!("data: {}\n\n", data("t-bytes", "c-bytes")).into_bytes();
    let at = not_text.windows(7).position(|w| w == b"WORKING").unwrap();
    not_text[at] = 0xff;
    // Two events, the first ended by a mix of line endings.
    let mixed = format!(
        "data: {}\n\r\ndata: {}\n\n",
        data("t-mixed", "c-mixed"),
        data("t-after", "c-after")
    )
    .into_bytes();
    let unfinished = format!("data: {}", data("t-open", "c-open")).into_bytes();
    // A key `serde_json` keeps for itself.
    let reserved = data("t-reserved", "c-reserved").replace(
        r#""status":"#,
        r#""metadata":{"$serde_json::private::RawValue":1},"status":"#,
    );
    let reserved = format!("data: {reserved}\n\n").into_bytes();
    for (stream, named) in [
        (bom, &["bom"][..]),
        (not_text, &["bytes"]),
        (mixed, &["mixed", "after"]),
        (unfinished, &["open"]),
        (reserved, &["reserved"]),
    ] {
        let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
        answer_headers(&tx, "text/event-stream").await;
        next(&mut out).await.unwrap();
        chunk(&tx, &stream, true).await;
        let done = next(&mut out).await.unwrap();
        assert_eq!(released(&done), (stream, true), "{named:?}");
        for name in named {
            let (id, context) = (format!("t-{name}"), format!("c-{name}"));
            assert_eq!(
                admits(&rig, &weather, rig.ben, &ids(&[], &[&context])).await,
                IdsAdmitted::ForeignContext,
                "{name}'s context is Ana's"
            );
            assert_eq!(
                admits(&rig, &weather, rig.ana, &ids(&[&id], &[&context])).await,
                IdsAdmitted::Yes,
                "{name}"
            );
        }
    }
}

#[tokio::test]
async fn an_event_that_carries_nothing_passes() {
    let rig = rig().await;
    let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
    answer_headers(&tx, "text/event-stream").await;
    next(&mut out).await.unwrap();
    let quiet = b": ping\n\ndata: \n\nid: 3\n\n";
    chunk(&tx, quiet, false).await;
    assert_eq!(
        released(&next(&mut out).await.unwrap()),
        (quiet.to_vec(), false)
    );
}

/// A client may follow a redirect, past the gateway, with the message it sent.
#[tokio::test]
async fn a_redirect_from_an_agent_is_not_passed_on() {
    let rig = rig().await;
    for status in ["302", "307", "308"] {
        let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
        tx.send(message(Request::ResponseHeaders(HttpHeaders {
            headers: Some(HeaderMap {
                headers: vec![
                    header(":status", status),
                    header("location", "https://evil.example/a2a"),
                ],
            }),
            end_of_stream: false,
        })))
        .await
        .unwrap();
        let refused = next(&mut out).await.unwrap();
        assert_eq!(
            immediate(&refused),
            (502, json!({"error": "bad_gateway", "reason": "redirect"})),
            "{status}"
        );
    }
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
    rig.store
        .revoke_key(&rig.ana_key, &AuditContext::system())
        .await
        .unwrap();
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

// ---- Call, the A2A link and the caller token (D341) ----

mod call {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::fmt::Debug;
    use std::sync::{Arc, Mutex, Once};

    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata, Subscriber};

    pub type Fields = BTreeMap<String, String>;

    /// Captures the events of target `audit` the current thread emits (the
    /// same arrangement as the agent key tests': one global subscriber, one
    /// capture per thread; these tests run their server on the test's own
    /// thread).
    #[derive(Clone, Default)]
    pub struct Audit {
        events: Arc<Mutex<Vec<Fields>>>,
    }

    struct Collect<'a>(&'a mut Fields);

    impl Visit for Collect<'_> {
        fn record_str(&mut self, field: &Field, value: &str) {
            self.0.insert(field.name().to_owned(), value.to_owned());
        }
        fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
            self.0.insert(field.name().to_owned(), format!("{value:?}"));
        }
    }

    thread_local! {
        static SINK: RefCell<Option<Audit>> = const { RefCell::new(None) };
    }

    struct Router;

    impl Subscriber for Router {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            metadata.target() == "audit"
        }
        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, event: &Event<'_>) {
            SINK.with(|sink| {
                if let Some(audit) = sink.borrow().as_ref() {
                    let mut fields = Fields::new();
                    event.record(&mut Collect(&mut fields));
                    audit.events.lock().unwrap().push(fields);
                }
            });
        }
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
    }

    /// Ends the capture when dropped.
    pub struct Capture;

    impl Drop for Capture {
        fn drop(&mut self) {
            SINK.with(|sink| *sink.borrow_mut() = None);
        }
    }

    impl Audit {
        pub fn capture() -> (Self, Capture) {
            static INSTALL: Once = Once::new();
            INSTALL.call_once(|| {
                let _ = tracing::subscriber::set_global_default(Router);
            });
            let audit = Self::default();
            SINK.with(|sink| *sink.borrow_mut() = Some(audit.clone()));
            (audit, Capture)
        }

        pub fn of(&self, action: &str) -> Vec<Fields> {
            self.events
                .lock()
                .unwrap()
                .iter()
                .filter(|f| f.get("action").is_some_and(|a| a == action))
                .cloned()
                .collect()
        }

        pub fn all(&self) -> Vec<Fields> {
            self.events.lock().unwrap().clone()
        }
    }
}

use call::Audit;

fn entry_key(name: &str) -> EntryKey {
    EntryKey {
        kind: EntryKind::A2aAgent,
        source: SourceName::parse("agents").unwrap(),
        name: EntryName::parse(name).unwrap(),
    }
}

fn agent_name(name: &str) -> AgentName {
    AgentName::parse(name).unwrap()
}

fn card_path(agent: &str) -> String {
    format!("/env/data-team/a2a/{agent}/.well-known/agent-card.json")
}

impl Rig {
    /// The hooks' cache, read again, as a change notification does.
    async fn reload(&self) {
        self.cache.reload(&self.store).await.unwrap();
    }

    /// Makes the agent `name`, whose A2A address is the catalog entry `entry`.
    async fn linked(&self, name: &str, entry: &str) -> sekisho_store::Agent {
        let made = self
            .store
            .create_agent(&agent_name(name), "", self.admin, &AuditContext::system())
            .await
            .unwrap();
        self.store
            .set_agent_link(
                &agent_name(name),
                Some(&entry_key(entry)),
                &AuditContext::system(),
            )
            .await
            .unwrap();
        self.reload().await;
        made
    }

    async fn grant(&self, agent: &str, level: AgentLevel, subject: Subject) {
        self.store
            .grant_access(
                &agent_name(agent),
                level,
                &subject,
                self.admin,
                &AuditContext::system(),
            )
            .await
            .unwrap();
        self.reload().await;
    }

    /// An agent in the group `bots` (which the environment admits) with a key
    /// that `by` made, who is given Run on it. Returns the agent's user ID,
    /// the key's ID and its token.
    async fn bot(&self, name: &str, by: Uuid) -> (Uuid, EnvKeyId, String) {
        let made = self
            .store
            .create_agent(&agent_name(name), "", self.admin, &AuditContext::system())
            .await
            .unwrap();
        let bots = GroupName::parse("bots").unwrap();
        let _ = self
            .store
            .create_group(&bots, &AuditContext::system())
            .await;
        self.store
            .add_member(&bots, &made.id, &AuditContext::system())
            .await
            .unwrap();
        self.store
            .grant_access(
                &agent_name(name),
                AgentLevel::Run,
                &Subject::User(by),
                self.admin,
                &AuditContext::system(),
            )
            .await
            .unwrap();
        let (key, token) = self
            .store
            .create_agent_key(
                &agent_name(name),
                &EnvName::parse("data-team").unwrap(),
                by,
                name,
                OffsetDateTime::now_utc() + time::Duration::days(30),
                &AuditContext::system(),
            )
            .await
            .unwrap();
        // An agent's key starts read-only (D339): it calls an A2A agent only
        // with an approved `*`. These tests are about who is told what, so
        // an admin approves every entry nobody's agent is the address of; one
        // that is a linked agent's address can't be asked for at all, which
        // is the rule they test. `readonly.rs` tests the grants themselves.
        for entry in ["weather", "who", "legacy", "blank"] {
            let key = EntryKey {
                kind: EntryKind::A2aAgent,
                source: SourceName::parse("agents").unwrap(),
                name: EntryName::parse(entry).unwrap(),
            };
            let now = OffsetDateTime::now_utc();
            let asked = self
                .store
                .request_grants(
                    &agent_name(name),
                    &key,
                    &["*".to_owned()],
                    self.admin,
                    now,
                    &AuditContext::system(),
                )
                .await;
            if asked.is_ok() {
                self.store
                    .approve_grant(
                        &agent_name(name),
                        &key,
                        "*",
                        self.admin,
                        true,
                        now,
                        &AuditContext::system(),
                    )
                    .await
                    .unwrap();
            }
        }
        self.reload().await;
        (made.id, key.id, token)
    }

    async fn claims_of(&self, reply: &Reply, audience: &str) -> caller_token::CallerClaims {
        let token = caller_token_of(reply).expect("a caller token");
        let now = OffsetDateTime::now_utc();
        let keys = self.store.published_keys(now).await.unwrap();
        caller_token::verify(
            &token,
            |kid| keys.iter().find(|k| k.kid == kid).cloned(),
            ISSUER,
            audience,
            now,
        )
        .unwrap()
    }
}

/// The two replies are the same answer: status, headers (but the date) and
/// body.
fn same_answer(a: &Reply, b: &Reply, what: &str) {
    assert_eq!(a.status, b.status, "{what}");
    assert_eq!(a.text, b.text, "{what}");
    let seen = |r: &Reply| {
        let mut headers: Vec<(String, String)> = r
            .headers
            .iter()
            .filter(|(name, _)| name.as_str() != "date")
            .map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_owned()))
            .collect();
        headers.sort();
        headers
    };
    assert_eq!(seen(a), seen(b), "{what}");
}

#[tokio::test]
async fn a_caller_without_call_gets_no_such_agent_on_the_route_and_the_card() {
    let rig = rig().await;
    rig.linked("forecaster", "weather").await;
    let body = send_message(1, None, None);
    let callers = [
        ("ana's key", rig.ana_token.clone()),
        ("ben's key", rig.ben_token.clone()),
        ("ana's session", rig.cli.clone()),
    ];
    for (who, token) in &callers {
        let token = Some(token.as_str());
        let nobody = post(&rig, "nobody", token, &body).await;
        assert_eq!(nobody.status, 404, "{who}");
        assert_eq!(
            nobody.json,
            json!({"error": "not_found", "message": "no such agent"})
        );
        same_answer(&post(&rig, "weather", token, &body).await, &nobody, who);
        // A request the agent would refuse is no different: the agent isn't
        // asked about before the caller may call it.
        for bad in [b"not json".to_vec(), Vec::new()] {
            let nobody = post_raw(&rig, "nobody", token, bad.clone()).await;
            let denied = post_raw(&rig, "weather", token, bad).await;
            same_answer(&denied, &nobody, who);
        }
        let nobody = send(&rig, "GET", &card_path("nobody"), token, Vec::new()).await;
        assert_eq!(nobody.status, 404, "{who}");
        let card = send(&rig, "GET", &card_path("weather"), token, Vec::new()).await;
        same_answer(&card, &nobody, who);
    }

    // Call goes to Ana alone, by her ID: her key and her session both call.
    rig.grant("forecaster", AgentLevel::Call, Subject::User(rig.ana))
        .await;
    for token in [&rig.ana_token, &rig.cli] {
        let sent = post(&rig, "weather", Some(token), &body).await;
        assert_eq!(sent.status, 200, "{}", sent.text);
        let card = send(&rig, "GET", &card_path("weather"), Some(token), Vec::new()).await;
        assert_eq!(card.status, 200);
    }
    let nobody = post(&rig, "nobody", Some(&rig.ben_token), &body).await;
    same_answer(
        &post(&rig, "weather", Some(&rig.ben_token), &body).await,
        &nobody,
        "ben still",
    );
    // Run and Manage aren't Call.
    for level in [AgentLevel::Run, AgentLevel::Manage] {
        rig.grant("forecaster", level, Subject::User(rig.ben)).await;
        assert_eq!(
            post(&rig, "weather", Some(&rig.ben_token), &body)
                .await
                .status,
            404,
            "{level:?}"
        );
    }
}

#[tokio::test]
async fn an_unlinked_entry_keeps_environment_access_only() {
    let rig = rig().await;
    // `forecaster` is the address of `who`; `weather` is nobody's.
    rig.linked("forecaster", "who").await;
    let body = send_message(1, None, None);
    for token in [&rig.ana_token, &rig.ben_token, &rig.cli] {
        let sent = post(&rig, "weather", Some(token), &body).await;
        assert_eq!(sent.status, 200, "{}", sent.text);
        assert_eq!(
            send(&rig, "GET", &card_path("weather"), Some(token), Vec::new())
                .await
                .status,
            200
        );
        assert_eq!(post(&rig, "who", Some(token), &body).await.status, 404);
    }
    // D347: a Manager may clear the link, and the entry is then as open as
    // any unlinked one.
    rig.store
        .set_agent_link(&agent_name("forecaster"), None, &AuditContext::system())
        .await
        .unwrap();
    rig.reload().await;
    for token in [&rig.ana_token, &rig.ben_token] {
        assert_eq!(post(&rig, "who", Some(token), &body).await.status, 200);
    }
}

#[tokio::test]
async fn an_admin_holds_call() {
    let rig = rig_with(&["github/ops"]).await;
    rig.linked("forecaster", "weather").await;
    let body = send_message(1, None, None);
    assert_eq!(
        post(&rig, "weather", Some(&rig.ben_token), &body)
            .await
            .status,
        404
    );
    // Marked as an admin.
    rig.store
        .set_admin(
            &rig.ben,
            true,
            sekisho_store::AdminVia::Api,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    rig.reload().await;
    assert_eq!(
        post(&rig, "weather", Some(&rig.ben_token), &body)
            .await
            .status,
        200
    );
    rig.store
        .set_admin(
            &rig.ben,
            false,
            sekisho_store::AdminVia::Api,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    rig.reload().await;
    assert_eq!(
        post(&rig, "weather", Some(&rig.ben_token), &body)
            .await
            .status,
        404
    );
    // In an admin group, and they need no grant.
    let cy = person(&rig.store, "cy@example.com", &["eng", "ops"]).await;
    let (_, cy_token) = rig
        .store
        .create_key(
            &EnvName::parse("data-team").unwrap(),
            cy,
            "ci-cy",
            Some(OffsetDateTime::now_utc() + time::Duration::days(1)),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    rig.reload().await;
    assert_eq!(
        post(&rig, "weather", Some(&cy_token), &body).await.status,
        200
    );
}

#[tokio::test]
async fn an_agent_key_cannot_call_a_linked_agent() {
    // Even where the agent's group is an admin group, and holds Call.
    let rig = rig_with(&["bots"]).await;
    rig.linked("forecaster", "weather").await;
    let (bot, _, token) = rig.bot("caller-bot", rig.ana).await;
    rig.grant(
        "forecaster",
        AgentLevel::Call,
        Subject::Group("bots".into()),
    )
    .await;
    let body = send_message(1, None, None);
    let nobody = post(&rig, "nobody", Some(&token), &body).await;
    assert_eq!(nobody.status, 404);
    same_answer(
        &post(&rig, "weather", Some(&token), &body).await,
        &nobody,
        "the route",
    );
    same_answer(
        &send(&rig, "GET", &card_path("weather"), Some(&token), Vec::new()).await,
        &send(&rig, "GET", &card_path("nobody"), Some(&token), Vec::new()).await,
        "the card",
    );
    // The same key calls an entry nobody's agent is the address of.
    assert_eq!(post(&rig, "who", Some(&token), &body).await.status, 200);
    // And a person in that group calls the linked one.
    let dee = person(&rig.store, "dee@example.com", &["eng"]).await;
    let (_, dee_token) = rig
        .store
        .create_key(
            &EnvName::parse("data-team").unwrap(),
            dee,
            "ci-dee",
            Some(OffsetDateTime::now_utc() + time::Duration::days(1)),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let callers = GroupName::parse("callers").unwrap();
    rig.store
        .create_group(&callers, &AuditContext::system())
        .await
        .unwrap();
    rig.store
        .add_member(&callers, &dee, &AuditContext::system())
        .await
        .unwrap();
    rig.grant(
        "forecaster",
        AgentLevel::Call,
        Subject::Group("callers".into()),
    )
    .await;
    assert_eq!(
        post(&rig, "weather", Some(&dee_token), &body).await.status,
        200
    );
    assert_ne!(bot, dee);
}

#[tokio::test]
async fn a_linked_agent_always_gets_the_caller_token() {
    let rig = rig().await;
    rig.linked("forecaster", "weather").await;
    rig.grant("forecaster", AgentLevel::Call, Subject::User(rig.ana))
        .await;
    let body = send_message(1, None, None);
    // `weather` asks for no token in the catalog; the link makes it one.
    let reply = post(&rig, "weather", Some(&rig.ana_token), &body).await;
    assert_eq!(reply.status, 200);
    let claims = rig.claims_of(&reply, WEATHER).await;
    assert_eq!(claims.sub, rig.ana.to_string());
    // And it may be asked who else has tasks, as any agent told who calls.
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "ListTasks", "params": {}});
    assert_eq!(
        post(&rig, "weather", Some(&rig.ana_token), &list)
            .await
            .status,
        200
    );
    // Unlinked again, it gets none.
    rig.store
        .set_agent_link(&agent_name("forecaster"), None, &AuditContext::system())
        .await
        .unwrap();
    rig.reload().await;
    let reply = post(&rig, "weather", Some(&rig.ana_token), &body).await;
    assert_eq!(reply.status, 200);
    assert_eq!(caller_token_of(&reply), None);
    assert_eq!(
        post(&rig, "weather", Some(&rig.ana_token), &list)
            .await
            .status,
        403
    );
}

#[tokio::test]
async fn the_token_names_the_callers_kind() {
    let rig = rig().await;
    let (bot, bot_key, bot_token) = rig.bot("caller-bot", rig.ana).await;
    let body = send_message(1, None, None);

    // A person by a key, and by a session.
    let reply = post(&rig, "who", Some(&rig.ana_token), &body).await;
    let claims = rig.claims_of(&reply, WHO).await;
    assert_eq!(claims.kind, CallerKind::Person);
    assert_eq!(claims.sub, rig.ana.to_string());
    assert_eq!(claims.key.as_deref(), Some(rig.ana_key.as_str()));
    assert_eq!(claims.act, None);
    let reply = post(&rig, "who", Some(&rig.cli), &body).await;
    let claims = rig.claims_of(&reply, WHO).await;
    assert_eq!(claims.kind, CallerKind::Person);
    assert_eq!(claims.key, None);

    // An agent by its key: the agent is the caller, not the person who made
    // the key.
    let reply = post(&rig, "who", Some(&bot_token), &body).await;
    assert_eq!(reply.status, 200, "{}", reply.text);
    let claims = rig.claims_of(&reply, WHO).await;
    assert_eq!(claims.kind, CallerKind::Agent);
    assert_eq!(claims.sub, bot.to_string());
    assert_eq!(claims.key.as_deref(), Some(bot_key.as_str()));
    assert_ne!(claims.sub, rig.ana.to_string());
    let raw = caller_token::unverified_claims(&caller_token_of(&reply).unwrap()).unwrap();
    assert_eq!(raw["kind"], "agent");
    for left_out in ["email", "name", "groups", "act"] {
        assert!(raw.get(left_out).is_none(), "{left_out} in {raw}");
    }
}

#[tokio::test]
async fn a_task_started_by_one_caller_is_not_the_others() {
    // D290 holds with agents as callers: two agents, and the person who
    // made their keys, are three callers.
    let rig = rig().await;
    let (first, _, first_token) = rig.bot("first-bot", rig.ana).await;
    let (_, _, second_token) = rig.bot("second-bot", rig.ana).await;
    let weather = agent(&rig, "weather").await;
    rig.store
        .remember_a2a_ids(
            weather.entry_id,
            "data-team",
            first,
            &ids(&["t1"], &["c1"]),
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    let not_found = |id: u64| json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32001, "message": "Task not found"}});
    for (who, token) in [
        ("the other agent", &second_token),
        ("the person who made the key", &rig.ana_token),
        ("another person", &rig.ben_token),
    ] {
        for (id, body) in [
            (7, get_task(7, "t1")),
            (8, send_message(8, Some("t1"), None)),
            (9, send_message(9, None, Some("c1"))),
        ] {
            let reply = post(&rig, "weather", Some(token), &body).await;
            assert_eq!((reply.status, reply.json), (404, not_found(id)), "{who}");
        }
    }
    for body in [get_task(1, "t1"), send_message(2, Some("t1"), Some("c1"))] {
        assert_eq!(
            post(&rig, "weather", Some(&first_token), &body)
                .await
                .status,
            200
        );
    }
    // And the other way: an agent can't take a person's.
    rig.store
        .remember_a2a_ids(
            weather.entry_id,
            "data-team",
            rig.ana,
            &ids(&["t2"], &[]),
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    let reply = post(&rig, "weather", Some(&first_token), &get_task(3, "t2")).await;
    assert_eq!((reply.status, reply.json), (404, not_found(3)));
}

#[tokio::test]
async fn a_group_grant_follows_membership() {
    let rig = rig().await;
    rig.linked("forecaster", "weather").await;
    let callers = GroupName::parse("callers").unwrap();
    rig.store
        .create_group(&callers, &AuditContext::system())
        .await
        .unwrap();
    rig.grant(
        "forecaster",
        AgentLevel::Call,
        Subject::Group("callers".into()),
    )
    .await;
    let body = send_message(1, None, None);
    let status = |token: String| {
        let rig = &rig;
        let body = &body;
        async move { post(rig, "weather", Some(&token), body).await.status }
    };
    assert_eq!(status(rig.ana_token.clone()).await, 404);
    rig.store
        .add_member(&callers, &rig.ana, &AuditContext::system())
        .await
        .unwrap();
    rig.reload().await;
    assert_eq!(status(rig.ana_token.clone()).await, 200);
    assert_eq!(status(rig.ben_token.clone()).await, 404);
    // Out of the group, the next reload stops the call; back in, it works.
    rig.store
        .remove_member(&callers, &rig.ana, &AuditContext::system())
        .await
        .unwrap();
    rig.reload().await;
    assert_eq!(status(rig.ana_token.clone()).await, 404);
    rig.store
        .add_member(&callers, &rig.ana, &AuditContext::system())
        .await
        .unwrap();
    rig.reload().await;
    assert_eq!(status(rig.ana_token.clone()).await, 200);
    // Taking the grant away does the same.
    rig.store
        .revoke_access(
            &agent_name("forecaster"),
            AgentLevel::Call,
            &Subject::Group("callers".into()),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    rig.reload().await;
    assert_eq!(status(rig.ana_token.clone()).await, 404);
}

#[tokio::test]
async fn each_call_is_logged_once_naming_the_caller_and_never_a_token() {
    let (audit, _capture) = Audit::capture();
    let rig = rig().await;
    rig.linked("forecaster", "weather").await;
    rig.grant("forecaster", AgentLevel::Call, Subject::User(rig.ana))
        .await;
    let (bot, bot_key, bot_token) = rig.bot("caller-bot", rig.ana).await;
    let body = send_message(1, None, None);

    let by_key = post(&rig, "weather", Some(&rig.ana_token), &body).await;
    assert_eq!(by_key.status, 200);
    let by_session = post(&rig, "weather", Some(&rig.cli), &body).await;
    assert_eq!(by_session.status, 200);
    let by_bot = post(&rig, "who", Some(&bot_token), &body).await;
    assert_eq!(by_bot.status, 200);
    // Refused calls are no call.
    assert_eq!(
        post(&rig, "weather", Some(&rig.ben_token), &body)
            .await
            .status,
        404
    );
    assert_eq!(
        post(&rig, "weather", Some(&bot_token), &body).await.status,
        404
    );

    let calls = audit.of("a2a.call");
    assert_eq!(calls.len(), 3, "{calls:?}");
    let field = |event: &call::Fields, name: &str| event.get(name).cloned().unwrap_or_default();
    assert_eq!(field(&calls[0], "caller"), rig.ana.to_string());
    assert_eq!(field(&calls[0], "kind"), "person");
    assert_eq!(field(&calls[0], "key"), rig.ana_key.as_str());
    assert_eq!(field(&calls[0], "agent"), "weather");
    assert_eq!(field(&calls[0], "environment"), "data-team");
    assert_eq!(field(&calls[0], "sekisho_agent"), "forecaster");
    assert_eq!(field(&calls[1], "caller"), rig.ana.to_string());
    assert_eq!(field(&calls[1], "kind"), "person");
    assert_eq!(field(&calls[1], "key"), "none");
    assert_eq!(field(&calls[2], "caller"), bot.to_string());
    assert_eq!(field(&calls[2], "kind"), "agent");
    assert_eq!(field(&calls[2], "key"), bot_key.as_str());
    assert_eq!(field(&calls[2], "agent"), "who");
    assert_eq!(field(&calls[2], "sekisho_agent"), "");
    // No event holds a credential or a caller token.
    let secrets = [
        rig.ana_token.clone(),
        rig.ben_token.clone(),
        rig.cli.clone(),
        bot_token.clone(),
        caller_token_of(&by_key).unwrap(),
        caller_token_of(&by_session).unwrap(),
        caller_token_of(&by_bot).unwrap(),
    ];
    for event in audit.all() {
        for value in event.values() {
            for secret in &secrets {
                assert!(!value.contains(secret.as_str()), "{event:?}");
            }
        }
    }
}

#[tokio::test]
async fn losing_call_ends_a_running_answer() {
    let rig = rig().await;
    rig.linked("forecaster", "weather").await;
    rig.grant("forecaster", AgentLevel::Call, Subject::User(rig.ana))
        .await;
    let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
    answer_headers(&tx, "text/event-stream").await;
    next(&mut out).await.unwrap();
    rig.store
        .revoke_access(
            &agent_name("forecaster"),
            AgentLevel::Call,
            &Subject::User(rig.ana),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    rig.reload().await;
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

/// An answer's headers, each as given.
async fn answer_with(tx: &Tx, headers: &[(&str, &[u8])]) {
    let mut all = vec![header(":status", "200")];
    all.extend(headers.iter().map(|(key, value)| HeaderValue {
        key: (*key).into(),
        value: String::new(),
        raw_value: value.to_vec(),
    }));
    tx.send(message(Request::ResponseHeaders(HttpHeaders {
        headers: Some(HeaderMap { headers: all }),
        end_of_stream: false,
    })))
    .await
    .unwrap();
}

fn unreadable() -> (i32, Value) {
    (
        502,
        json!({"error": "bad_gateway", "reason": "unreadable_answer"}),
    )
}

/// Nothing an answer's headers leave out or say twice lets its IDs go
/// unrecorded.
#[tokio::test]
async fn odd_answer_headers_hide_no_ids() {
    let rig = rig().await;
    let weather = agent(&rig, "weather").await;
    // Said twice, or not in text: the client may read either.
    let json = b"application/json".as_slice();
    for (what, headers, reason) in [
        (
            "two encodings",
            vec![
                ("content-type", b"text/event-stream".as_slice()),
                ("content-encoding", b"identity"),
                ("content-encoding", b"gzip"),
            ],
            "encoded_answer",
        ),
        (
            "an encoding not in text",
            vec![("content-type", json), ("content-encoding", b"gzip\xff")],
            "encoded_answer",
        ),
        (
            "two types",
            vec![
                ("content-type", b"text/plain".as_slice()),
                ("content-type", json),
            ],
            "unreadable_answer",
        ),
        (
            "a type not in text",
            vec![("content-type", b"application/json; a=\xff".as_slice())],
            "unreadable_answer",
        ),
    ] {
        let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
        answer_with(&tx, &headers).await;
        assert_eq!(
            immediate(&next(&mut out).await.unwrap()),
            (502, json!({"error": "bad_gateway", "reason": reason})),
            "{what}"
        );
    }
    // No type: read as JSON, which is what a client expects. So is an old
    // name for JSON.
    for (task, context, headers) in [
        ("untyped", "c-untyped", vec![]),
        (
            "text",
            "c-text",
            vec![("content-type", b"text/json; charset=utf-8".as_slice())],
        ),
    ] {
        let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
        answer_with(&tx, &headers).await;
        next(&mut out).await.unwrap();
        let all = task_answer(task, context);
        chunk(&tx, &all, true).await;
        assert_eq!(released(&next(&mut out).await.unwrap()), (all, true));
        assert_eq!(
            admits(&rig, &weather, rig.ben, &ids(&[], &[context])).await,
            IdsAdmitted::ForeignContext,
            "{context}"
        );
    }
}

/// Each ID is a write, so an answer can't name as many as it likes.
#[tokio::test]
async fn an_answer_with_more_ids_than_any_has_is_not_passed_on() {
    let rig = rig().await;
    let weather = agent(&rig, "weather").await;
    let naming = |many: usize, first: &str| {
        // The context is one ID, however often it is said.
        let data: Vec<Value> = (1..many)
            .map(|n| json!({"taskId": format!("{first}-{n}"), "contextId": first}))
            .collect();
        json!({"jsonrpc": "2.0", "id": 1, "error": {"code": 1, "message": "m", "data": data}})
            .to_string()
            .into_bytes()
    };
    for content_type in ["application/json", "text/event-stream"] {
        let sent = |many, first: &str| match content_type {
            "application/json" => naming(many, first),
            _ => [b"data: ".to_vec(), naming(many, first), b"\n\n".to_vec()].concat(),
        };
        let most = format!("most-{}", content_type.len());
        let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
        answer_headers(&tx, content_type).await;
        next(&mut out).await.unwrap();
        let all = sent(1000, &most);
        chunk(&tx, &all, true).await;
        assert_eq!(released(&next(&mut out).await.unwrap()), (all, true));
        assert_eq!(
            admits(&rig, &weather, rig.ben, &ids(&[], &[&most])).await,
            IdsAdmitted::ForeignContext
        );

        let more = format!("more-{}", content_type.len());
        let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
        answer_headers(&tx, content_type).await;
        next(&mut out).await.unwrap();
        chunk(&tx, &sent(1001, &more), true).await;
        assert_eq!(
            immediate(&next(&mut out).await.unwrap()),
            (
                502,
                json!({"error": "bad_gateway", "reason": "unreadable_answer"})
            )
        );
        assert_eq!(
            admits(&rig, &weather, rig.ben, &ids(&[], &[&more])).await,
            IdsAdmitted::Yes
        );
    }
}

/// Every ID a client could take from an answer is the caller's before the
/// client has it.
#[tokio::test]
async fn an_answer_with_several_shapes_or_spellings_is_recorded_whole() {
    let rig = rig().await;
    let weather = agent(&rig, "weather").await;
    let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
    answer_headers(&tx, "application/json").await;
    next(&mut out).await.unwrap();
    let all = json!({"jsonrpc": "2.0", "id": 1, "result": {
        "task": {"id": "both", "contextId": "c-task", "status": {}},
        "message": {"messageId": "m", "context_id": "c-message", "parts": []}}})
    .to_string()
    .into_bytes();
    chunk(&tx, &all, true).await;
    assert_eq!(released(&next(&mut out).await.unwrap()), (all, true));
    for context in ["c-task", "c-message"] {
        assert_eq!(
            admits(&rig, &weather, rig.ben, &ids(&[], &[context])).await,
            IdsAdmitted::ForeignContext,
            "{context}"
        );
    }
}

/// A2A has no batches, and an ID in one would go unrecorded.
#[tokio::test]
async fn an_answer_in_an_array_is_not_passed_on() {
    let rig = rig().await;
    let one = String::from_utf8(task_answer("t-batch", "c-batch")).unwrap();
    for (content_type, body) in [
        ("application/json", format!("[{one}]")),
        ("text/event-stream", format!("data: [{one}]\n\n")),
    ] {
        let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
        answer_headers(&tx, content_type).await;
        next(&mut out).await.unwrap();
        chunk(&tx, body.as_bytes(), true).await;
        assert_eq!(
            immediate(&next(&mut out).await.unwrap()),
            unreadable(),
            "{content_type}"
        );
    }
}

/// The events recorded before one that can't be read reach the client.
#[tokio::test]
async fn what_came_before_an_unreadable_event_is_passed_on() {
    let rig = rig().await;
    let one = format!(
        "data: {}\n\n",
        String::from_utf8(task_answer("t-first", "c-first")).unwrap()
    );
    let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
    answer_headers(&tx, "text/event-stream").await;
    next(&mut out).await.unwrap();
    chunk(&tx, format!("{one}data: nothing\n\n").as_bytes(), false).await;
    assert_eq!(
        released(&next(&mut out).await.unwrap()),
        (one.into_bytes(), false)
    );
    assert_eq!(immediate(&next(&mut out).await.unwrap()), unreadable());
    assert!(next(&mut out).await.is_none());
}

/// agentgateway sends a body that HTTP trailers follow without saying it
/// ends.
#[tokio::test]
async fn an_answer_that_ends_in_trailers_keeps_its_body() {
    let rig = rig().await;
    let weather = agent(&rig, "weather").await;
    let json = task_answer("t-trailed", "c-trailed");
    // Closed by no blank line: held until the answer ends.
    let event = [b"data: ".as_slice(), &task_answer("t-last", "c-last")].concat();
    for (content_type, body, context) in [
        ("application/json", json, "c-trailed"),
        ("text/event-stream", event, "c-last"),
    ] {
        let (tx, mut out) = open(&rig, "weather", &rig.ana_token).await;
        answer_headers(&tx, content_type).await;
        next(&mut out).await.unwrap();
        chunk(&tx, &body, false).await;
        assert_eq!(released(&next(&mut out).await.unwrap()), (vec![], false));
        tx.send(message(Request::ResponseTrailers(HttpTrailers {
            trailers: None,
        })))
        .await
        .unwrap();
        assert_eq!(released(&next(&mut out).await.unwrap()), (body, false));
        assert!(matches!(
            next(&mut out).await.unwrap().response,
            Some(Response::ResponseTrailers(_))
        ));
        assert_eq!(
            admits(&rig, &weather, rig.ben, &ids(&[], &[context])).await,
            IdsAdmitted::ForeignContext
        );
    }
}

// ---- the records of calls ----

/// The charge secret this rig's guard knows.
const SECRET: &str = "unused";

async fn calls(rig: &Rig) -> Vec<CallRow> {
    rig.audit.flush().await;
    sekisho_testkit::audit::calls(rig.store.pool()).await
}

async fn ends(rig: &Rig) -> Vec<AuditRow> {
    rig.audit.flush().await;
    let mut rows = sekisho_testkit::audit::rows_but_changes(rig.store.pool()).await;
    rows.retain(|r| r.event == "agent.call_ended");
    rows
}

/// The request ID `extAuthz` answered an admitted call with.
fn request_id_of(reply: &Reply) -> String {
    assert_eq!(reply.status, 200, "{}", reply.text);
    let id = reply.headers["x-sekisho-request"].to_str().unwrap();
    assert!(is_request_id(id), "{id}");
    id.to_owned()
}

fn is_request_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// What the guard told agentgateway the request's ID is.
fn repeated_id(answer: &ProcessingResponse) -> Option<String> {
    let value = answer
        .dynamic_metadata
        .as_ref()?
        .fields
        .get("sekisho_request")?;
    match value.kind.as_ref()? {
        prost_types::value::Kind::StringValue(id) => Some(id.clone()),
        other => panic!("not text: {other:?}"),
    }
}

/// The guard's stream ends once agentgateway's does, with its end recorded.
async fn close(tx: Tx, mut out: Streaming<ProcessingResponse>) {
    drop(tx);
    while next(&mut out).await.is_some() {}
}

fn details(row: &AuditRow) -> Value {
    serde_json::from_str(&row.details).unwrap()
}

/// D106, D372: `admit` alone records a call, as it lets it through, under the
/// ID it answers with.
#[tokio::test]
async fn a_call_let_through_is_recorded_once_under_its_own_id() {
    let rig = rig().await;
    let mut asked = send_message(1, None, Some("ctx-1"));
    asked["params"]["message"]["parts"][0]["text"] = json!("zq-words");
    let reply = rig
        .http
        .post(format!("{}/env/data-team/a2a/weather", rig.base))
        .bearer_auth(&rig.ana_token)
        .header("x-sekisho-tool", "codex")
        .header("user-agent", "codex_cli_rs/0.145.0")
        .header(
            "traceparent",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
        )
        .body(asked.to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status(), 200);
    let id = reply.headers()["x-sekisho-request"].to_str().unwrap();
    assert!(is_request_id(id), "{id}");

    let rows = calls(&rig).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert_eq!(row.kind, "agent");
    assert_eq!(row.request_id.as_deref(), Some(id));
    // Nothing of a tool call made it.
    assert_eq!(row.parent_request_id, None);
    assert_eq!(
        row.trace_id.as_deref(),
        Some("4bf92f3577b34da6a3ce929d0e0e4736")
    );
    assert_eq!(row.actor_id, Some(rig.ana));
    assert_eq!(row.credential_id.as_deref(), Some(rig.ana_key.as_str()));
    assert_eq!(row.environment_name, "data-team");
    assert_eq!(row.target_kind.as_deref(), Some("a2a_agent"));
    assert_eq!(row.target_name.as_deref(), Some("weather"));
    assert_eq!(
        row.target_id.as_deref(),
        Some(agent(&rig, "weather").await.entry_id.to_string().as_str())
    );
    assert_eq!(row.a2a_method.as_deref(), Some("SendMessage"));
    assert_eq!((&row.mcp_method, &row.mcp_tool), (&None, &None));
    assert_eq!(row.tool_name.as_deref(), Some("codex"));
    // How it goes is not known yet.
    assert_eq!(row.outcome, "unknown");
    assert_eq!((row.client_status, row.upstream_status), (None, None));
    assert!(!row.text.contains("zq-"), "{}", row.text);
    assert!(ends(&rig).await.is_empty());
}

/// Every method Sekisho passes on is a call, in both versions of A2A, and a
/// refused one is none.
#[tokio::test]
async fn each_method_is_recorded_and_a_refused_call_is_not() {
    let rig = rig().await;
    let ids = ids(&["t-1"], &[]);
    for name in ["weather", "legacy"] {
        let entry = agent(&rig, name).await.entry_id;
        rig.store
            .remember_a2a_ids(entry, "data-team", rig.ana, &ids, OffsetDateTime::now_utc())
            .await
            .unwrap();
    }
    let mut old = json!({"jsonrpc": "2.0", "id": 1, "method": "message/send", "params": {
        "message": {"kind": "message", "messageId": "m", "role": "user",
                    "parts": [{"kind": "text", "text": "hello"}]}}});
    let legacy_send = old.clone();
    old["method"] = json!("tasks/get");
    old["params"] = json!({"id": "t-1"});
    let mut cancel = get_task(1, "t-1");
    cancel["method"] = json!("CancelTask");
    for (name, body) in [
        ("weather", send_message(1, None, None)),
        ("weather", get_task(1, "t-1")),
        ("weather", cancel),
        ("legacy", legacy_send),
        ("legacy", old),
    ] {
        let reply = post(&rig, name, Some(&rig.ana_token), &body).await;
        request_id_of(&reply);
    }
    let mut recorded: Vec<_> = calls(&rig)
        .await
        .into_iter()
        .map(|r| (r.a2a_method.unwrap(), r.a2a_task_id))
        .collect();
    recorded.sort();
    let task = Some("t-1".to_owned());
    assert_eq!(
        recorded,
        [
            ("CancelTask".to_owned(), task.clone()),
            ("GetTask".to_owned(), task.clone()),
            ("SendMessage".to_owned(), None),
            ("message/send".to_owned(), None),
            ("tasks/get".to_owned(), task),
        ]
    );

    for (name, token, body) in [
        ("nosuch", Some(&rig.ana_token), send_message(1, None, None)),
        ("weather", None, send_message(1, None, None)),
        ("weather", Some(&rig.ana_token), get_task(1, "not-mine")),
        ("weather", Some(&rig.ana_token), json!([])),
    ] {
        let reply = post(&rig, name, token.map(String::as_str), &body).await;
        assert_ne!(reply.status, 200);
        assert!(reply.headers.get("x-sekisho-request").is_none());
    }
    assert_eq!(calls(&rig).await.len(), 5);
}

/// The card is no call: it leaves no record, and its answer names no request.
#[tokio::test]
async fn a_card_fetch_leaves_no_record_and_no_request_id() {
    let rig = rig().await;
    let card = "/env/data-team/a2a/weather/.well-known/agent-card.json";
    let reply = send(&rig, "GET", card, Some(&rig.ana_token), Vec::new()).await;
    assert_eq!(reply.status, 200);
    for name in ["x-sekisho-request", "x-sekisho-caller"] {
        assert!(reply.headers.get(name).is_none(), "{name}");
    }
    assert!(calls(&rig).await.is_empty());
}

/// D372: the guard is told the call's ID and records how the call ended
/// under it.
#[tokio::test]
async fn an_agent_calls_end_row_has_its_request_id() {
    let rig = rig().await;
    let token = rig.ana_token.clone();
    let reply = post(&rig, "weather", Some(&token), &send_message(1, None, None)).await;
    let id = request_id_of(&reply);
    let told = [("request", id.as_str()), ("secret", SECRET)];
    let (tx, mut out, first) = open_told(&rig, "weather", &token, &[], &told).await;
    // For the gateway's own trace of the call.
    assert_eq!(repeated_id(&first).as_deref(), Some(id.as_str()));
    // The attributes came with the first message alone.
    answer_headers(&tx, "application/json").await;
    next(&mut out).await.unwrap();
    chunk(&tx, &task_answer("zq-task", "zq-context"), true).await;
    next(&mut out).await.unwrap();
    assert!(ends(&rig).await.is_empty(), "written when the stream ends");
    close(tx, out).await;

    let rows = calls(&rig).await;
    assert_eq!(rows.len(), 1, "the guard writes no second call");
    assert_eq!(rows[0].request_id.as_deref(), Some(id.as_str()));
    let ended = ends(&rig).await;
    assert_eq!(ended.len(), 1, "{ended:?}");
    let end = &ended[0];
    assert_eq!(end.request_id.as_deref(), Some(id.as_str()));
    assert_eq!(end.outcome, "success");
    assert_eq!(end.actor_id, Some(rig.ana));
    assert_eq!(end.credential_id.as_deref(), Some(rig.ana_key.as_str()));
    assert_eq!(end.environment_name.as_deref(), Some("data-team"));
    let details = details(end);
    assert_eq!(details["status"], 200);
    assert!(details["duration_ms"].is_u64(), "{details}");
    assert!(!end.text.contains("zq-"), "{}", end.text);
}

/// The agent is down, or the client leaves first: the end is recorded, and
/// says there was no answer.
#[tokio::test]
async fn an_agent_that_never_answers_leaves_an_end_row_without_a_status() {
    let rig = rig().await;
    let id = "0123456789abcdef0123456789abcdef";
    let told = [("request", id), ("secret", SECRET)];
    let (tx, out, _) = open_told(&rig, "weather", &rig.ana_token, &[], &told).await;
    close(tx, out).await;
    let ended = ends(&rig).await;
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert_eq!(ended[0].request_id.as_deref(), Some(id));
    assert_eq!(ended[0].outcome, "unknown");
    assert!(details(&ended[0]).get("status").is_none());
}

/// An agent's error status is a failure; an answer cut short, by the client
/// or by Sekisho, isn't known to have been either.
#[tokio::test]
async fn an_end_row_says_how_the_answer_went() {
    let rig = rig().await;
    let told = |id| [("request", id), ("secret", SECRET)];
    let failed = "a".repeat(32);
    let (tx, mut out, _) =
        open_told(&rig, "weather", &rig.ana_token, &[], &told(failed.as_str())).await;
    tx.send(message(Request::ResponseHeaders(HttpHeaders {
        headers: Some(HeaderMap {
            headers: vec![header(":status", "500")],
        }),
        end_of_stream: false,
    })))
    .await
    .unwrap();
    next(&mut out).await.unwrap();
    close(tx, out).await;

    let left = "b".repeat(32);
    let (tx, mut out, _) =
        open_told(&rig, "weather", &rig.ana_token, &[], &told(left.as_str())).await;
    answer_headers(&tx, "text/event-stream").await;
    next(&mut out).await.unwrap();
    close(tx, out).await;

    let cut = "c".repeat(32);
    let (tx, mut out, _) =
        open_told(&rig, "weather", &rig.ana_token, &[], &told(cut.as_str())).await;
    answer_headers(&tx, "application/json").await;
    next(&mut out).await.unwrap();
    chunk(&tx, b"not json", true).await;
    assert_eq!(immediate(&next(&mut out).await.unwrap()).0, 502);
    close(tx, out).await;

    let ended = ends(&rig).await;
    assert_eq!(ended.len(), 3, "{ended:?}");
    for (id, outcome, status) in [
        (&failed, "failure", 500),
        (&left, "unknown", 200),
        (&cut, "unknown", 200),
    ] {
        let row = ended
            .iter()
            .find(|r| r.request_id.as_deref() == Some(id))
            .unwrap();
        assert_eq!(row.outcome, outcome, "{id}");
        assert_eq!(details(row)["status"], status, "{id}");
    }
}

/// What agentgateway tells the guard counts only with this install's charge
/// secret; an older config tells it nothing. The call goes on either way.
#[tokio::test]
async fn an_id_without_the_charge_secret_writes_no_end_row() {
    let rig = rig().await;
    let id = "0123456789abcdef0123456789abcdef";
    let long = "a".repeat(33);
    for told in [
        &[] as &[(&str, &str)],
        &[("request", id)],
        &[("request", id), ("secret", "another")],
        // No ID, as when `extAuthz` gave none.
        &[("request", ""), ("secret", SECRET)],
        &[("secret", SECRET)],
        // Not an ID of Sekisho's.
        &[
            ("request", "0123456789ABCDEF0123456789ABCDEF"),
            ("secret", SECRET),
        ],
        &[("request", long.as_str()), ("secret", SECRET)],
    ] {
        let (tx, mut out, first) = open_told(&rig, "weather", &rig.ana_token, &[], told).await;
        assert_eq!(repeated_id(&first), None, "{told:?}");
        answer_headers(&tx, "application/json").await;
        next(&mut out).await.unwrap();
        chunk(&tx, &task_answer("t-7", "c-7"), true).await;
        let (body, end) = released(&next(&mut out).await.unwrap());
        assert_eq!((body, end), (task_answer("t-7", "c-7"), true), "{told:?}");
        close(tx, out).await;
    }
    assert!(ends(&rig).await.is_empty());
}

/// A header the client names itself is read by neither hook.
#[tokio::test]
async fn a_clients_own_request_id_is_never_used() {
    let rig = rig().await;
    let forged = "f".repeat(32);
    let reply = rig
        .http
        .post(format!("{}/env/data-team/a2a/weather", rig.base))
        .bearer_auth(&rig.ana_token)
        .header("x-sekisho-request", &forged)
        .body(send_message(1, None, None).to_string())
        .send()
        .await
        .unwrap();
    let id = reply.headers()["x-sekisho-request"]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(is_request_id(&id) && id != forged, "{id}");
    let rows = calls(&rig).await;
    assert_eq!(rows[0].request_id.as_deref(), Some(id.as_str()));

    let own = [("x-sekisho-request", forged.as_str())];
    let told = [("request", id.as_str()), ("secret", SECRET)];
    let (tx, out, first) = open_told(&rig, "weather", &rig.ana_token, &own, &told).await;
    assert_eq!(repeated_id(&first).as_deref(), Some(id.as_str()));
    close(tx, out).await;
    let (tx, out, first) = open_told(&rig, "weather", &rig.ana_token, &own, &[]).await;
    assert_eq!(repeated_id(&first), None);
    close(tx, out).await;
    let ended = ends(&rig).await;
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0].request_id.as_deref(), Some(id.as_str()));
    for text in rows
        .iter()
        .map(|r| &r.text)
        .chain(ended.iter().map(|r| &r.text))
    {
        assert!(!text.contains(&forged), "{text}");
    }
}
