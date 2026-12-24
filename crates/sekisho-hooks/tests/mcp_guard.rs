//! The guard on an MCP route, through the gRPC interface agentgateway uses.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{
    CheckedEntry, EntrySpec, McpRuntime, McpServerSpec, SignIn as ServerSignIn,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::keys::{EnvKeyId, hash_secret};
use sekisho_core::names::EnvName;
use sekisho_core::secret_box::SecretBox;
use sekisho_core::subject_token::SubjectKey;
use sekisho_hooks::cache::AuthCache;
use sekisho_hooks::drain::Drain;
use sekisho_hooks::extproc::StreamGuard;
use sekisho_hooks::mcp_guard::{Caller, McpGuard, ToolMessage, UpstreamRefusals};
use sekisho_hooks::ratelimit::Charger;
use sekisho_hooks::session_binding::{bind, unbind};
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
    EntryKey, EnvironmentSpec, FoundEntry, NewSource, SyncFound, SyncOutcome, SyncRecord,
};
use sekisho_testkit::TestStore;
use sekisho_testkit::people::{person, rebound, session_token};
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, timeout};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::ReceiverStream;
use tonic::Streaming;
use tonic::transport::Channel;
use url::Url;
use uuid::Uuid;

const ISSUER: &str = "https://sekisho.test";
const MCP: &str = "/env/data-team/mcp";
/// What the stand-in tells a person who can sign in.
const LINK: &str = "https://sekisho.test/connect/t0k3n";
const OLD: &str = "2025-11-25";
const NEW: &str = "2026-07-28";

/// Answers as `sekisho-mcp` would, and remembers what it was asked.
#[derive(Default)]
struct Stub {
    calls: Mutex<Vec<String>>,
}

impl Stub {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

#[tonic::async_trait]
impl UpstreamRefusals for Stub {
    async fn refused(
        &self,
        caller: &Caller,
        env: &EnvName,
        target: &str,
        status: u16,
        www_authenticate: Option<&str>,
    ) -> ToolMessage {
        self.calls.lock().unwrap().push(format!(
            "refused {env} {target} {status} {}",
            www_authenticate.unwrap_or("-")
        ));
        ToolMessage {
            text: format!("Sign in to {target} again."),
            connect_url: caller.key.is_none().then(|| Url::parse(LINK).unwrap()),
        }
    }

    async fn url_elicitation(&self, caller: &Caller, env: &EnvName, target: &str) -> ToolMessage {
        self.calls
            .lock()
            .unwrap()
            .push(format!("url_elicitation {env} {target}"));
        ToolMessage {
            text: format!("{target} asked you to open a web page, which Sekisho doesn't allow."),
            connect_url: caller.key.is_none().then(|| Url::parse(LINK).unwrap()),
        }
    }
}

struct World {
    client: ExternalProcessorClient<Channel>,
    store: TestStore,
    secret_box: SecretBox,
    cache: Arc<AuthCache>,
    alice: Uuid,
    /// alice's key in data-team.
    token: String,
    key: EnvKeyId,
    subject_key: SubjectKey,
    stub: Arc<Stub>,
    audit: sekisho_store::audit::AuditWriter,
}

fn remote(name: &str) -> FoundEntry {
    FoundEntry::from_checked(CheckedEntry {
        kind: EntryKind::McpServer,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::McpServer(McpServerSpec {
            description: String::new(),
            runtime: McpRuntime::Remote {
                url: format!("https://mcp.example.com/{name}"),
            },
            config: Vec::new(),
            tool_preview: Vec::new(),
            unsupported_tools: Vec::new(),
            static_oauth: false,
            oauth_scopes: None,
            sign_in: ServerSignIn::None,
            instructions: Default::default(),
        }),
        files: Vec::new(),
    })
}

/// data-team with the servers `open` and `quar`, neither needing a sign-in.
async fn world() -> World {
    let (store, secret_box) = sekisho_testkit::store().await;
    let admin = person(&store, "admin@example.com", &["eng"]).await;
    let source = SourceName::parse("tools").unwrap();
    store
        .add_source(
            &secret_box,
            NewSource {
                name: source.clone(),
                kind: SourceKind::Catalog,
                url: SourceUrl::parse("https://git.example.com/tools.git", false).unwrap(),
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
    let report = store
        .record_sync(
            &secret_box,
            &source,
            SyncRecord {
                settings_at: None,
                commit: Some("c1".into()),
                started_at: now,
                finished_at: now,
                outcome: SyncOutcome::Ok(SyncFound {
                    entries: vec![remote("open"), remote("quar")],
                    refused: Vec::new(),
                    warnings: Vec::new(),
                    vmcps: Vec::new(),
                    environments: Value::Null,
                }),
            },
            now + time::Duration::HOUR,
        )
        .await
        .unwrap();
    assert!(report.refused.is_empty(), "{:?}", report.refused);
    let env = store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into()],
                mcp_servers: ["open", "quar"]
                    .iter()
                    .map(|name| McpServerUse {
                        server: EntryRef::parse(&format!("{name}@tools")).unwrap(),
                        tools: None,
                        scopes: None,
                    })
                    .collect(),
                ..EnvironmentSpec::new(EnvName::parse("data-team").unwrap())
            },
            admin,
        )
        .await
        .unwrap()
        .spec
        .name;
    let (key, token) = store
        .create_key(
            &env,
            person(&store, "alice@example.com", &["eng"]).await,
            "ci",
            Some(now + time::Duration::days(1)),
        )
        .await
        .unwrap();
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    cache.spawn_refresh(store.clone());
    let subject_key = SubjectKey::new([9; 32]);
    let stub = Arc::new(Stub::default());
    let audit = sekisho_store::audit::AuditWriter::start(store.clone(), 1_000).0;
    let guard = StreamGuard {
        cache: Arc::clone(&cache),
        store: store.clone(),
        audit: audit.clone(),
        clock: Arc::new(OffsetDateTime::now_utc),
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
            subject_key: subject_key.clone(),
            refusals: stub.clone(),
        },
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(ExternalProcessorServer::new(guard))
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener)),
    );
    World {
        client: ExternalProcessorClient::connect(format!("http://{addr}"))
            .await
            .unwrap(),
        store,
        secret_box,
        cache,
        alice: key.owner,
        token,
        key: key.id,
        subject_key,
        stub,
        audit,
    }
}

fn env() -> EnvName {
    EnvName::parse("data-team").unwrap()
}

/// `Bearer` and a session token of `user` for the MCP endpoint.
async fn session_of(w: &World, user: Uuid) -> String {
    let (token, _) = session_token(&w.store, &w.secret_box, ISSUER, user).await;
    w.cache.reload(&w.store).await.unwrap();
    let token = rebound(
        &w.store,
        &w.secret_box,
        &token,
        &format!("{ISSUER}/env/data-team/mcp"),
    )
    .await;
    w.cache.reload(&w.store).await.unwrap();
    format!("Bearer {token}")
}

fn key_auth(w: &World) -> String {
    format!("Bearer {}", w.token)
}

// ---- what agentgateway sends -----------------------------------------------

fn pairs(headers: &[(&str, &str)]) -> HeaderMap {
    HeaderMap {
        headers: headers
            .iter()
            .map(|(k, v)| HeaderValue {
                key: (*k).into(),
                value: String::new(),
                raw_value: v.as_bytes().to_vec(),
            })
            .collect(),
    }
}

fn message(request: Request) -> ProcessingRequest {
    ProcessingRequest {
        request: Some(request),
        ..Default::default()
    }
}

/// Request headers of a call to the MCP endpoint.
fn request_headers(method: &str, auth: &str, extra: &[(&str, &str)]) -> ProcessingRequest {
    let mut all = vec![(":path", MCP), (":method", method), ("authorization", auth)];
    all.extend_from_slice(extra);
    message(Request::RequestHeaders(HttpHeaders {
        headers: Some(pairs(&all)),
        end_of_stream: method != "POST",
    }))
}

fn request_body(body: &[u8]) -> ProcessingRequest {
    message(Request::RequestBody(HttpBody {
        body: body.to_vec(),
        end_of_stream: true,
    }))
}

fn response_headers(status: u16, extra: &[(&str, &str)]) -> ProcessingRequest {
    let status = status.to_string();
    let mut all = vec![(":status", status.as_str())];
    all.extend_from_slice(extra);
    message(Request::ResponseHeaders(HttpHeaders {
        headers: Some(pairs(&all)),
        end_of_stream: false,
    }))
}

fn response_chunk(body: &[u8], end_of_stream: bool) -> ProcessingRequest {
    message(Request::ResponseBody(HttpBody {
        body: body.to_vec(),
        end_of_stream,
    }))
}

type Tx = mpsc::Sender<ProcessingRequest>;
type Out = Streaming<ProcessingResponse>;

async fn open(w: &World, headers: ProcessingRequest) -> (Tx, Out) {
    let (tx, rx) = mpsc::channel(8);
    tx.send(headers).await.unwrap();
    let out = w
        .client
        .clone()
        .process(ReceiverStream::new(rx))
        .await
        .unwrap()
        .into_inner();
    (tx, out)
}

async fn next(out: &mut Out) -> Option<ProcessingResponse> {
    timeout(Duration::from_secs(3), out.next())
        .await
        .expect("an answer within 3 s")
        .map(|r| r.unwrap())
}

/// A POST of `body` whose request-side answers were read, ready for the
/// response.
async fn post(w: &World, auth: &str, era: &str, body: &Value) -> (Tx, Out) {
    let (tx, mut out) = open(
        w,
        request_headers("POST", auth, &[("mcp-protocol-version", era)]),
    )
    .await;
    let headers = next(&mut out).await.unwrap();
    assert!(matches!(
        headers.response,
        Some(Response::RequestHeaders(_))
    ));
    tx.send(request_body(body.to_string().as_bytes()))
        .await
        .unwrap();
    let answer = next(&mut out).await.unwrap();
    assert!(matches!(answer.response, Some(Response::RequestBody(_))));
    (tx, out)
}

/// `post`, for a request that ends in an HTTP trailer: the gateway then sends
/// the body without saying it ends, and the trailers after it. Also the
/// guard's answer to the body.
async fn post_trailed(
    w: &World,
    auth: &str,
    era: &str,
    body: &[u8],
) -> (Tx, Out, ProcessingResponse) {
    let (tx, mut out) = open(
        w,
        request_headers("POST", auth, &[("mcp-protocol-version", era)]),
    )
    .await;
    next(&mut out).await.unwrap();
    tx.send(message(Request::RequestBody(HttpBody {
        body: body.to_vec(),
        end_of_stream: false,
    })))
    .await
    .unwrap();
    let answer = next(&mut out).await.unwrap();
    assert!(matches!(answer.response, Some(Response::RequestBody(_))));
    tx.send(message(Request::RequestTrailers(HttpTrailers {
        trailers: None,
    })))
    .await
    .unwrap();
    let trailers = next(&mut out).await.unwrap();
    assert!(matches!(
        trailers.response,
        Some(Response::RequestTrailers(_))
    ));
    (tx, out, answer)
}

// ---- what the guard answers ------------------------------------------------

fn set_headers(answer: &ProcessingResponse) -> Vec<(String, String)> {
    let mutation = match &answer.response {
        Some(Response::RequestHeaders(h)) | Some(Response::ResponseHeaders(h)) => {
            h.response.as_ref().and_then(|c| c.header_mutation.as_ref())
        }
        other => panic!("not a headers answer: {other:?}"),
    };
    mutation
        .map(|m| {
            m.set_headers
                .iter()
                .map(|o| {
                    let h = o.header.as_ref().unwrap();
                    let value = if h.raw_value.is_empty() {
                        h.value.clone()
                    } else {
                        String::from_utf8(h.raw_value.clone()).unwrap()
                    };
                    (h.key.clone(), value)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn removed_headers(answer: &ProcessingResponse) -> Vec<String> {
    let mutation = match &answer.response {
        Some(Response::RequestHeaders(h)) | Some(Response::ResponseHeaders(h)) => {
            h.response.as_ref().and_then(|c| c.header_mutation.as_ref())
        }
        other => panic!("not a headers answer: {other:?}"),
    };
    mutation
        .map(|m| m.remove_headers.clone())
        .unwrap_or_default()
}

fn header_named(answer: &ProcessingResponse, name: &str) -> Option<String> {
    set_headers(answer)
        .into_iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v)
}

/// The body a request-body answer replaced the request's with, if it did.
fn replaced_request(answer: &ProcessingResponse) -> Option<Value> {
    let Some(Response::RequestBody(body)) = &answer.response else {
        panic!("not a request-body answer: {answer:?}")
    };
    match body
        .response
        .as_ref()
        .and_then(|c| c.body_mutation.as_ref())
        .and_then(|m| m.mutation.as_ref())
    {
        Some(Mutation::Body(bytes)) => Some(serde_json::from_slice(bytes).unwrap()),
        None => None,
        other => panic!("unexpected request mutation: {other:?}"),
    }
}

/// A streamed chunk of the response and whether it ends the stream.
fn chunk(answer: &ProcessingResponse) -> (Vec<u8>, bool) {
    let Some(Response::ResponseBody(body)) = &answer.response else {
        panic!("not a response-body answer: {answer:?}")
    };
    match body
        .response
        .as_ref()
        .and_then(|c| c.body_mutation.as_ref())
        .and_then(|m| m.mutation.as_ref())
    {
        Some(Mutation::StreamedResponse(s)) => (s.body.clone(), s.end_of_stream),
        other => panic!("not a streamed response: {other:?}"),
    }
}

struct Immediate {
    status: i32,
    headers: Vec<(String, String)>,
    body: String,
}

impl Immediate {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("not JSON: {}", self.body))
    }
}

fn immediate(answer: &ProcessingResponse) -> Immediate {
    let Some(Response::ImmediateResponse(i)) = &answer.response else {
        panic!("not an immediate response: {answer:?}")
    };
    Immediate {
        status: i.status.as_ref().unwrap().code,
        headers: i
            .headers
            .iter()
            .flat_map(|m| &m.set_headers)
            .map(|o| {
                let h = o.header.as_ref().unwrap();
                let value = if h.raw_value.is_empty() {
                    h.value.clone()
                } else {
                    String::from_utf8(h.raw_value.clone()).unwrap()
                };
                (h.key.clone(), value)
            })
            .collect(),
        body: i.body.clone(),
    }
}

fn tool_error(id: Value, text: &str, era: &str) -> Value {
    let mut result = json!({ "content": [{ "type": "text", "text": text }], "isError": true });
    if era == NEW {
        result["resultType"] = "complete".into();
    }
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn call(id: Value, name: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "name": name, "arguments": {} } })
}

/// The answer to a call whose server answered `status`.
async fn refused_with(
    w: &World,
    auth: &str,
    era: &str,
    request: &Value,
    status: u16,
    extra: &[(&str, &str)],
) -> Immediate {
    let (tx, mut out) = post(w, auth, era, request).await;
    tx.send(response_headers(status, extra)).await.unwrap();
    let answer = next(&mut out).await.unwrap();
    assert!(next(&mut out).await.is_none(), "the guard ends the stream");
    immediate(&answer)
}

const UPSTREAM_CHALLENGE: &str =
    "Bearer resource_metadata=\"https://mcp.example.com/.well-known/oauth-protected-resource\"";

fn only_content_type(reply: &Immediate) {
    let names: Vec<&str> = reply.headers.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(names, ["content-type"], "{:?}", reply.headers);
    assert_eq!(reply.headers[0].1, "application/json");
}

// ---- session binding -------------------------------------------------------

#[tokio::test]
async fn a_new_session_id_is_bound_to_the_person_and_taken_off_again() {
    let w = world().await;
    let (tx, mut out) = open(&w, request_headers("POST", &key_auth(&w), &[])).await;
    let headers = next(&mut out).await.unwrap();
    // The body may change, so its length may not be kept.
    assert!(removed_headers(&headers).contains(&"content-length".to_owned()));
    tx.send(request_body(b"{}")).await.unwrap();
    next(&mut out).await.unwrap();
    tx.send(response_headers(
        200,
        &[
            ("content-type", "application/json"),
            ("mcp-session-id", "sess-1"),
        ],
    ))
    .await
    .unwrap();
    let answer = next(&mut out).await.unwrap();
    let bound = header_named(&answer, "mcp-session-id").expect("a session id");
    assert_eq!(bound, bind(&w.subject_key, &env(), w.alice, "sess-1"));
    assert_eq!(
        unbind(&w.subject_key, &env(), w.alice, &bound),
        Some("sess-1")
    );

    // The same person's session may use it, and the gateway sees its own ID.
    let session = session_of(&w, w.alice).await;
    for auth in [key_auth(&w), session] {
        let (_tx, mut out) = open(
            &w,
            request_headers("GET", &auth, &[("mcp-session-id", &bound)]),
        )
        .await;
        let answer = next(&mut out).await.unwrap();
        assert_eq!(header_named(&answer, "mcp-session-id").unwrap(), "sess-1");
    }
}

#[tokio::test]
async fn anyone_else_using_a_session_id_gets_not_found() {
    let w = world().await;
    let bound = bind(&w.subject_key, &env(), w.alice, "sess-1");
    let ben = person(&w.store, "ben@example.com", &["eng"]).await;
    let bens = session_of(&w, ben).await;
    let (_tx, mut out) = open(
        &w,
        request_headers("POST", &bens, &[("mcp-session-id", &bound)]),
    )
    .await;
    let reply = immediate(&next(&mut out).await.unwrap());
    assert_eq!(reply.status, 404);
    assert!(next(&mut out).await.is_none(), "the guard ends the stream");
    w.audit.flush().await;
    let rows = sekisho_testkit::audit::rows(w.store.pool()).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].event, "access.refused");
    assert_eq!(rows[0].reason.as_deref(), Some("wrong_person"));
    assert_eq!(rows[0].actor_id, Some(ben));
    assert_eq!(rows[0].route.as_deref(), Some("mcp"));
    assert!(!rows[0].text.contains("sess-1"), "{}", rows[0].text);
}

#[tokio::test]
async fn an_unbound_a_wrong_or_a_repeated_session_id_gets_not_found() {
    let w = world().await;
    let auth = key_auth(&w);
    let bound = bind(&w.subject_key, &env(), w.alice, "sess-1");
    let mac = bound.rsplit_once('~').unwrap().1.to_owned();
    let cases: Vec<Vec<(&str, String)>> = vec![
        vec![("mcp-session-id", "sess-1".into())],
        vec![("mcp-session-id", format!("sess-2~{mac}"))],
        vec![("mcp-session-id", format!("sess-1~{}", "A".repeat(22)))],
        vec![
            ("mcp-session-id", bound.clone()),
            ("mcp-session-id", bound.clone()),
        ],
    ];
    for extra in cases {
        let extra: Vec<(&str, &str)> = extra.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let (_tx, mut out) = open(&w, request_headers("DELETE", &auth, &extra)).await;
        let reply = immediate(&next(&mut out).await.unwrap());
        assert_eq!(reply.status, 404, "{extra:?}");
    }
}

#[tokio::test]
async fn a_repeated_session_id_is_recorded() {
    let w = world().await;
    let auth = key_auth(&w);
    let bound = bind(&w.subject_key, &env(), w.alice, "sess-1");
    let extra = [("mcp-session-id", &*bound), ("mcp-session-id", &*bound)];
    let (_tx, mut out) = open(&w, request_headers("DELETE", &auth, &extra)).await;
    let reply = immediate(&next(&mut out).await.unwrap());
    assert_eq!(reply.status, 404);
    assert!(next(&mut out).await.is_none(), "the guard ends the stream");
    w.audit.flush().await;
    let rows = sekisho_testkit::audit::rows(w.store.pool()).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].event, "access.refused");
    assert_eq!(rows[0].reason.as_deref(), Some("invalid_request"));
    assert_eq!(rows[0].actor_id, Some(w.alice));
    assert_eq!(rows[0].route.as_deref(), Some("mcp"));
    assert!(!rows[0].text.contains("sess-1"), "{}", rows[0].text);
}

#[tokio::test]
async fn a_request_without_a_session_id_goes_through() {
    let w = world().await;
    let (_tx, mut out) = open(&w, request_headers("GET", &key_auth(&w), &[])).await;
    let answer = next(&mut out).await.unwrap();
    assert!(header_named(&answer, "mcp-session-id").is_none());
}

// ---- servers' refusals -----------------------------------------------------

#[tokio::test]
async fn a_servers_401_or_403_becomes_a_tool_error_on_both_protocols() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    let sent = format!("Sign in to open again.\n{LINK}");
    for era in [OLD, NEW] {
        for (status, www) in [
            (401, UPSTREAM_CHALLENGE),
            (403, "Bearer error=\"insufficient_scope\", scope=\"read\""),
        ] {
            let id = json!("req-1");
            let reply = refused_with(
                &w,
                &session,
                era,
                &call(id.clone(), "open_ask"),
                status,
                &[
                    ("www-authenticate", www),
                    ("location", "https://evil.example/"),
                    ("set-cookie", "a=b"),
                    ("content-type", "text/html"),
                ],
            )
            .await;
            assert_eq!(reply.status, 200, "{era} {status}");
            only_content_type(&reply);
            assert_eq!(reply.json(), tool_error(id, &sent, era), "{era} {status}");
            assert!(
                w.stub
                    .calls()
                    .contains(&format!("refused data-team open {status} {www}")),
                "{:?}",
                w.stub.calls()
            );
        }
    }
}

#[tokio::test]
async fn the_requests_id_is_echoed_whatever_it_is() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    let long = "x".repeat(70_000);
    for id in [
        json!(17),
        json!(-3),
        json!("req-1"),
        json!(long),
        json!("é\"\\"),
    ] {
        let reply = refused_with(
            &w,
            &session,
            OLD,
            &call(id.clone(), "open_ask"),
            401,
            &[("www-authenticate", UPSTREAM_CHALLENGE)],
        )
        .await;
        assert_eq!(reply.json()["id"], id);
    }
    // A number stays a number as written.
    let request =
        br#"{"jsonrpc":"2.0","id":1.50,"method":"tools/call","params":{"name":"open_ask"}}"#;
    let (tx, mut out) = open(
        &w,
        request_headers("POST", &session, &[("mcp-protocol-version", OLD)]),
    )
    .await;
    next(&mut out).await.unwrap();
    tx.send(request_body(request)).await.unwrap();
    next(&mut out).await.unwrap();
    tx.send(response_headers(401, &[])).await.unwrap();
    let reply = immediate(&next(&mut out).await.unwrap());
    assert!(reply.body.contains("\"id\":1.50"), "{}", reply.body);
}

#[tokio::test]
async fn a_key_is_told_what_to_do_but_never_given_a_link() {
    let w = world().await;
    let reply = refused_with(
        &w,
        &key_auth(&w),
        OLD,
        &call(json!(1), "open_ask"),
        401,
        &[("www-authenticate", UPSTREAM_CHALLENGE)],
    )
    .await;
    let text = reply.json()["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(text, "Sign in to open again.");
}

#[tokio::test]
async fn other_requests_get_a_json_rpc_error_with_the_same_words() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    let request = json!({ "jsonrpc": "2.0", "id": 5, "method": "prompts/get",
                          "params": { "name": "open_greet" } });
    let reply = refused_with(
        &w,
        &session,
        NEW,
        &request,
        403,
        &[("www-authenticate", UPSTREAM_CHALLENGE)],
    )
    .await;
    assert_eq!(reply.status, 200);
    only_content_type(&reply);
    assert_eq!(
        reply.json(),
        json!({ "jsonrpc": "2.0", "id": 5, "error": {
            "code": -32603, "message": format!("Sign in to open again.\n{LINK}") } })
    );
}

#[tokio::test]
async fn a_refusal_of_something_not_listed_names_no_server() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    for request in [
        call(json!(1), "nope_ask"),
        call(json!(2), "noseparator"),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
    ] {
        let reply = refused_with(&w, &session, OLD, &request, 401, &[]).await;
        assert_eq!(reply.status, 200);
        let body = reply.json();
        assert_eq!(body["id"], request["id"]);
        assert_eq!(body["error"]["code"], -32603, "{body}");
        assert!(body["error"]["message"].as_str().unwrap().len() > 10);
    }
    assert_eq!(w.stub.calls(), Vec::<String>::new());
}

#[tokio::test]
async fn a_refusal_that_cant_be_answered_in_json_is_a_plain_502() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let null_id = json!({ "jsonrpc": "2.0", "id": null, "method": "tools/call",
                           "params": { "name": "open_ask" } });
    let object_id = json!({ "jsonrpc": "2.0", "id": {}, "method": "tools/call",
                             "params": { "name": "open_ask" } });
    for request in [notification, null_id, object_id] {
        let reply = refused_with(
            &w,
            &session,
            OLD,
            &request,
            401,
            &[
                ("www-authenticate", UPSTREAM_CHALLENGE),
                ("set-cookie", "a=b"),
            ],
        )
        .await;
        assert_eq!(reply.status, 502, "{request}");
        let names: Vec<&str> = reply.headers.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["content-type"], "{:?}", reply.headers);
        assert!(!reply.body.contains("Bearer"), "{}", reply.body);
    }
    for method in ["GET", "DELETE"] {
        let (tx, mut out) = open(&w, request_headers(method, &session, &[])).await;
        next(&mut out).await.unwrap();
        tx.send(response_headers(
            403,
            &[("www-authenticate", UPSTREAM_CHALLENGE)],
        ))
        .await
        .unwrap();
        let reply = immediate(&next(&mut out).await.unwrap());
        assert_eq!(reply.status, 502, "{method}");
        assert!(!reply.body.contains("Bearer"), "{}", reply.body);
    }
}

// ---- failed token exchanges ------------------------------------------------

#[tokio::test]
async fn a_failed_exchange_on_a_listed_server_is_answered_from_its_connection() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    for status in [400, 500, 502] {
        let id = json!(status);
        let reply = refused_with(
            &w,
            &session,
            OLD,
            &call(id.clone(), "open_ask"),
            status,
            &[("content-type", "text/plain")],
        )
        .await;
        assert_eq!(reply.status, 200, "{status}");
        only_content_type(&reply);
        assert_eq!(
            reply.json(),
            tool_error(id, &format!("Sign in to open again.\n{LINK}"), OLD)
        );
        assert!(
            w.stub
                .calls()
                .contains(&format!("refused data-team open {status} -")),
            "{:?}",
            w.stub.calls()
        );
    }
}

#[tokio::test]
async fn any_other_failed_exchange_is_a_json_rpc_error_without_the_gateways_words() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    for request in [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        call(json!(2), "nope_ask"),
    ] {
        let reply = refused_with(
            &w,
            &session,
            OLD,
            &request,
            502,
            &[("content-type", "text/plain; charset=utf-8")],
        )
        .await;
        assert_eq!(reply.status, 200);
        let body = reply.json();
        assert_eq!(body["id"], request["id"]);
        assert_eq!(body["error"]["code"], -32603);
        assert!(!reply.body.contains("boom"), "{}", reply.body);
    }
    assert_eq!(w.stub.calls(), Vec::<String>::new());
}

#[tokio::test]
async fn a_json_error_from_the_gateway_goes_through() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    let (tx, mut out) = post(&w, &session, OLD, &call(json!(1), "open_ask")).await;
    tx.send(response_headers(
        502,
        &[("content-type", "application/json")],
    ))
    .await
    .unwrap();
    let answer = next(&mut out).await.unwrap();
    assert!(matches!(
        answer.response,
        Some(Response::ResponseHeaders(_))
    ));
}

// ---- ending streams --------------------------------------------------------

async fn wait_cache(w: &World, what: &str, done: impl Fn(&AuthCache) -> bool) {
    let start = Instant::now();
    while !done(&w.cache) {
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "{what} not cached within 2 s"
        );
        sleep(Duration::from_millis(20)).await;
    }
}

/// An idle GET stream, as a client keeps open for the server's messages.
async fn idle_stream(w: &World, auth: &str) -> (Tx, Out) {
    let (tx, mut out) = open(w, request_headers("GET", auth, &[])).await;
    next(&mut out).await.unwrap();
    tx.send(response_headers(
        200,
        &[("content-type", "text/event-stream")],
    ))
    .await
    .unwrap();
    next(&mut out).await.unwrap();
    (tx, out)
}

/// What an idle stream is told when it is ended, within 2 s.
async fn ended(out: &mut Out) -> Immediate {
    let answer = timeout(Duration::from_secs(2), out.next())
        .await
        .expect("the stream ended within 2 s")
        .expect("an answer")
        .unwrap();
    immediate(&answer)
}

async fn alive(tx: &Tx, out: &mut Out) {
    tx.send(response_chunk(b": ping\n\n", false)).await.unwrap();
    let (body, _) = chunk(&next(out).await.unwrap());
    assert_eq!(body, b": ping\n\n");
}

#[tokio::test]
async fn an_idle_stream_ends_when_its_key_is_revoked() {
    let w = world().await;
    let (_tx, mut out) = idle_stream(&w, &key_auth(&w)).await;
    w.store.revoke_key(&w.key).await.unwrap();
    assert_eq!(ended(&mut out).await.status, 403);
}

#[tokio::test]
async fn an_idle_stream_ends_when_its_session_ends_or_its_person_is_disabled() {
    let w = world().await;
    let ben = person(&w.store, "ben@example.com", &["eng"]).await;
    let (token, session) = session_token(&w.store, &w.secret_box, ISSUER, ben).await;
    let token = rebound(
        &w.store,
        &w.secret_box,
        &token,
        &format!("{ISSUER}/env/data-team/mcp"),
    )
    .await;
    w.cache.reload(&w.store).await.unwrap();
    let (_tx, mut out) = idle_stream(&w, &format!("Bearer {token}")).await;
    w.store
        .end_session(&session, "logout", OffsetDateTime::now_utc())
        .await
        .unwrap();
    assert_eq!(ended(&mut out).await.status, 403);

    let cy = person(&w.store, "cy@example.com", &["eng"]).await;
    let auth = session_of(&w, cy).await;
    let (_tx, mut out) = idle_stream(&w, &auth).await;
    w.store
        .set_disabled(&cy, true, OffsetDateTime::now_utc())
        .await
        .unwrap();
    assert_eq!(ended(&mut out).await.status, 403);
}

/// Each row's reason and count, oldest first.
async fn reasons(w: &World) -> Vec<(String, i32)> {
    w.audit.flush().await;
    sekisho_testkit::audit::rows(w.store.pool())
        .await
        .into_iter()
        .map(|r| (r.reason.unwrap_or_default(), r.count))
        .collect()
}

/// agentgateway refuses a call to a quarantined server's tool, having no such
/// target; the guard is where Sekisho sees which server it was for.
#[tokio::test]
async fn a_call_to_a_quarantined_server_is_recorded_and_left_to_the_gateway() {
    let w = world().await;
    quarantine(&w, "quar").await;
    // Nothing of it is listed or reached.
    assert!(!w.cache.mcp_server_listed(&env(), "quar"));
    assert_eq!(w.cache.mcp_listed(&env()), ["open"]);
    assert_eq!(w.cache.mcp_targets(&env(), w.alice, true), ["open"]);

    // The guard passes each call on as it passes one for a server that never
    // was.
    let mut answers = Vec::new();
    for name in ["quar_do-zq4711", "nosuch_do-zq4711", "open_do-zq4711"] {
        let (tx, mut out) = open(
            &w,
            request_headers("POST", &key_auth(&w), &[("mcp-protocol-version", OLD)]),
        )
        .await;
        let headers = next(&mut out).await.unwrap();
        tx.send(request_body(call(json!(1), name).to_string().as_bytes()))
            .await
            .unwrap();
        let body = next(&mut out).await.unwrap();
        // The status the gateway gives a call it has no server for.
        tx.send(response_headers(
            500,
            &[("content-type", "application/json")],
        ))
        .await
        .unwrap();
        answers.push((headers, body, next(&mut out).await.unwrap()));
    }
    assert_eq!(answers[0], answers[1]);
    assert_eq!(answers[0], answers[2]);

    assert_eq!(reasons(&w).await, [("server_quarantined".into(), 1)]);
    let row = sekisho_testkit::audit::rows(w.store.pool()).await.remove(0);
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.actor_id, Some(w.alice));
    assert_eq!(row.credential_id.as_deref(), Some(w.key.as_str()));
    assert_eq!(row.environment_name.as_deref(), Some("data-team"));
    assert_eq!(row.route.as_deref(), Some("mcp"));
    let secret = w.token.splitn(3, '_').nth(2).unwrap();
    for hidden in [secret, "zq4711"] {
        assert!(!row.text.contains(hidden), "{}", row.text);
    }
}

/// A call that is running when its server is quarantined is cut and recorded,
/// and so is an idle stream that began with the server: here one row for both.
#[tokio::test]
async fn a_running_call_cut_by_a_quarantine_is_recorded() {
    let w = world().await;
    let (_idle, mut idle) = idle_stream(&w, &key_auth(&w)).await;
    let (_tx, mut out) = post(&w, &key_auth(&w), OLD, &call(json!(1), "quar_do")).await;
    quarantine(&w, "quar").await;
    assert_eq!(ended(&mut out).await.status, 403);
    assert_eq!(ended(&mut idle).await.status, 403);
    assert_eq!(reasons(&w).await, [("server_quarantined".into(), 2)]);
}

/// An idle stream the quarantine of one of its servers cuts is recorded.
#[tokio::test]
async fn an_idle_stream_cut_by_a_quarantine_is_recorded() {
    let w = world().await;
    let (_idle, mut idle) = idle_stream(&w, &key_auth(&w)).await;
    quarantine(&w, "quar").await;
    assert_eq!(ended(&mut idle).await.status, 403);
    assert_eq!(reasons(&w).await, [("server_quarantined".into(), 1)]);
    let row = sekisho_testkit::audit::rows(w.store.pool()).await.remove(0);
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.actor_id, Some(w.alice));
    assert_eq!(row.route.as_deref(), Some("mcp"));
}

/// A stream cut because a server is no longer listed isn't a refusal.
#[tokio::test]
async fn an_idle_stream_cut_because_a_server_left_is_not_recorded() {
    let w = world().await;
    let (_idle, mut idle) = idle_stream(&w, &key_auth(&w)).await;
    unlist(&w, "quar").await;
    assert_eq!(ended(&mut idle).await.status, 403);
    assert_eq!(reasons(&w).await, []);
}

/// The environment's servers without `name`.
async fn unlist(w: &World, name: &str) {
    let admin = person(&w.store, "admin@example.com", &["eng"]).await;
    w.store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into()],
                mcp_servers: ["open", "quar"]
                    .iter()
                    .filter(|listed| **listed != name)
                    .map(|listed| McpServerUse {
                        server: EntryRef::parse(&format!("{listed}@tools")).unwrap(),
                        tools: None,
                        scopes: None,
                    })
                    .collect(),
                ..EnvironmentSpec::new(env())
            },
            admin,
        )
        .await
        .unwrap();
    wait_cache(w, "the change", |c| !c.mcp_server_listed(&env(), name)).await;
}

/// The gateway answers 2xx when it still had the server and passed the call
/// on. Sekisho knows of the quarantine, so the answer is cut; an error is the
/// gateway's own refusal. Both are recorded.
#[tokio::test]
async fn a_call_to_a_quarantined_server_never_gets_its_answer() {
    let w = world().await;
    quarantine(&w, "quar").await;
    let calls = |status: u16, content_type: &'static str| {
        let w = &w;
        async move {
            let (tx, mut out) = post(w, &key_auth(w), OLD, &call(json!(1), "quar_do")).await;
            tx.send(response_headers(status, &[("content-type", content_type)]))
                .await
                .unwrap();
            next(&mut out).await.unwrap()
        }
    };
    for (status, content_type) in [
        (200, "text/event-stream"),
        (200, "application/json"),
        (202, "application/json"),
    ] {
        let answer = calls(status, content_type).await;
        assert_eq!(immediate(&answer).status, 403, "{status} {content_type}");
    }
    // No answer of any kind: nothing was asked for that a record could be of.
    drop(post(&w, &key_auth(&w), OLD, &call(json!(1), "quar_do")).await);
    // Two of the gateway's refusals (400 and 500, see `response_headers` in
    // the guard) and a 401 the guard replaces.
    for status in [400, 500, 401] {
        calls(status, "application/json").await;
    }
    assert_eq!(reasons(&w).await, [("server_quarantined".into(), 6)]);
}

/// A request for no one server goes to every server the gateway has, so its
/// answer began with them all: a 2026-07-28 client's `subscriptions/listen`
/// is its stream for server messages.
#[tokio::test]
async fn a_quarantine_ends_a_request_that_went_to_every_server() {
    let w = world().await;
    let auth = key_auth(&w);
    let mut streams = Vec::new();
    for (method, params) in [
        (
            "subscriptions/listen",
            json!({ "notifications": { "toolsListChanged": true } }),
        ),
        ("tools/list", json!({})),
    ] {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let (tx, mut out) = post(&w, &auth, NEW, &message).await;
        tx.send(response_headers(
            200,
            &[("content-type", "text/event-stream")],
        ))
        .await
        .unwrap();
        next(&mut out).await.unwrap();
        alive(&tx, &mut out).await;
        streams.push((method, tx, out));
    }
    quarantine(&w, "quar").await;
    for (method, _tx, mut out) in streams {
        assert_eq!(ended(&mut out).await.status, 403, "{method}");
    }
    assert_eq!(reasons(&w).await, [("server_quarantined".into(), 2)]);
}

/// Every request for one server ends with that server's quarantine, and no
/// other's.
#[tokio::test]
async fn a_quarantine_ends_every_kind_of_call_to_that_server() {
    let w = world().await;
    let auth = key_auth(&w);
    let kinds = |server: &str| {
        [
            ("tasks/update", json!({ "taskId": format!("{server}+1") })),
            (
                "completion/complete",
                json!({ "ref": { "type": "ref/prompt", "name": format!("{server}_greet") } }),
            ),
            (
                "completion/complete",
                json!({ "ref": { "type": "ref/resource", "uri": format!("{server}+file:///a") } }),
            ),
            (
                "skills/get",
                json!({ "uri": format!("skill://{server}/notes/SKILL.md") }),
            ),
            (
                "resources/directory/read",
                json!({ "uri": format!("skill://{server}/notes") }),
            ),
            (
                "resources/read",
                json!({ "uri": format!("ui://{server}+app/index.html") }),
            ),
        ]
    };
    let (mut held, mut kept) = (Vec::new(), Vec::new());
    for (server, streams) in [("quar", &mut held), ("open", &mut kept)] {
        for (method, params) in kinds(server) {
            let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
            let (tx, out) = post(&w, &auth, NEW, &message).await;
            streams.push((method, tx, out));
        }
    }
    quarantine(&w, "quar").await;
    for (method, _tx, mut out) in held {
        assert_eq!(ended(&mut out).await.status, 403, "{method}");
    }
    for (method, tx, mut out) in kept {
        tx.send(response_headers(
            200,
            &[("content-type", "text/event-stream")],
        ))
        .await
        .unwrap();
        next(&mut out).await.unwrap();
        tx.send(response_chunk(b": ping\n\n", true)).await.unwrap();
        let (body, _) = chunk(&next(&mut out).await.unwrap());
        assert_eq!(body, b": ping\n\n", "{method}");
    }
}

/// A trailer after the body changes nothing about what the guard does.
#[tokio::test]
async fn a_request_with_a_trailer_is_read_like_any_other() {
    let w = world().await;
    let auth = key_auth(&w);

    // What the client declares is still changed.
    let mut request = call(json!(1), "open_ask");
    request["params"]["_meta"] = json!({
        "io.modelcontextprotocol/clientCapabilities": { "elicitation": { "form": {}, "url": {} } }
    });
    let (_tx, _out, answer) = post_trailed(&w, &auth, NEW, request.to_string().as_bytes()).await;
    let sent = replaced_request(&answer).expect("a changed body");
    assert_eq!(
        sent["params"]["_meta"]["io.modelcontextprotocol/clientCapabilities"]["elicitation"],
        json!({ "form": {} })
    );

    // A stream for all the servers is still cut.
    let listen = json!({ "jsonrpc": "2.0", "id": 1, "method": "subscriptions/listen",
                         "params": { "notifications": { "toolsListChanged": true } } });
    let (tx, mut out, _) = post_trailed(&w, &auth, NEW, listen.to_string().as_bytes()).await;
    tx.send(response_headers(
        200,
        &[("content-type", "text/event-stream")],
    ))
    .await
    .unwrap();
    next(&mut out).await.unwrap();
    quarantine(&w, "quar").await;
    assert_eq!(ended(&mut out).await.status, 403);

    // And a call to the quarantined server gets no answer of its.
    let body = call(json!(2), "quar_do").to_string();
    let (tx, mut out, _) = post_trailed(&w, &auth, OLD, body.as_bytes()).await;
    tx.send(response_headers(
        200,
        &[("content-type", "application/json")],
    ))
    .await
    .unwrap();
    assert_eq!(immediate(&next(&mut out).await.unwrap()).status, 403);
    assert_eq!(reasons(&w).await, [("server_quarantined".into(), 2)]);
}

/// The guard reads what the gateway runs: here the request only parses once
/// the URL mode was taken out of it, which also drops the second `id`.
#[tokio::test]
async fn a_request_the_guard_rewrites_is_read_as_rewritten() {
    let w = world().await;
    quarantine(&w, "quar").await;
    let body = br#"{"jsonrpc":"2.0","id":1,"id":2,"method":"tools/call","params":{"name":"quar_do",
        "_meta":{"io.modelcontextprotocol/clientCapabilities":{"elicitation":{"url":{}}}}}}"#;
    let (tx, mut out) = open(
        &w,
        request_headers("POST", &key_auth(&w), &[("mcp-protocol-version", NEW)]),
    )
    .await;
    next(&mut out).await.unwrap();
    tx.send(request_body(body)).await.unwrap();
    assert!(replaced_request(&next(&mut out).await.unwrap()).is_some());
    tx.send(response_headers(
        200,
        &[("content-type", "application/json")],
    ))
    .await
    .unwrap();
    assert_eq!(immediate(&next(&mut out).await.unwrap()).status, 403);
    assert_eq!(reasons(&w).await, [("server_quarantined".into(), 1)]);
}

/// A quarantine lifted while the call ran: its answer is the client's, and
/// nothing was refused.
#[tokio::test]
async fn an_answer_after_the_quarantine_was_lifted_is_passed_on() {
    let w = world().await;
    quarantine(&w, "quar").await;
    let (tx, mut out) = post(&w, &key_auth(&w), OLD, &call(json!(1), "quar_do")).await;
    lift(&w, "quar").await;
    tx.send(response_headers(
        200,
        &[("content-type", "text/event-stream")],
    ))
    .await
    .unwrap();
    let answer = next(&mut out).await.unwrap();
    assert!(
        matches!(answer.response, Some(Response::ResponseHeaders(_))),
        "{answer:?}"
    );
    assert_eq!(reasons(&w).await, []);
    // It is watched like any call that was let through.
    quarantine(&w, "quar").await;
    assert_eq!(ended(&mut out).await.status, 403);
}

async fn quarantine(w: &World, name: &str) {
    let admin = person(&w.store, "admin@example.com", &["eng"]).await;
    let key = EntryKey {
        source: SourceName::parse("tools").unwrap(),
        kind: EntryKind::McpServer,
        name: EntryName::parse(name).unwrap(),
    };
    w.store
        .quarantine(&key, "reported", admin, OffsetDateTime::now_utc())
        .await
        .unwrap();
    wait_cache(w, "the quarantine", |c| {
        !c.mcp_targets(&env(), w.alice, true)
            .contains(&name.to_owned())
    })
    .await;
}

/// Ends what `quarantine` began.
async fn lift(w: &World, name: &str) {
    let admin = person(&w.store, "admin@example.com", &["eng"]).await;
    let key = EntryKey {
        source: SourceName::parse("tools").unwrap(),
        kind: EntryKind::McpServer,
        name: EntryName::parse(name).unwrap(),
    };
    w.store
        .lift_quarantine(&key, admin, OffsetDateTime::now_utc())
        .await
        .unwrap();
    wait_cache(w, "the lift", |c| c.mcp_server_listed(&env(), name)).await;
}

#[tokio::test]
async fn a_quarantine_ends_a_call_to_that_server_and_streams_that_began_with_it() {
    let w = world().await;
    let auth = key_auth(&w);
    let (tx_open, mut out_open) = post(&w, &auth, OLD, &call(json!(1), "open_ask")).await;
    let (_tx_quar, mut out_quar) = post(&w, &auth, OLD, &call(json!(2), "quar_ask")).await;
    let (tx_get, mut out_get) = idle_stream(&w, &auth).await;
    quarantine(&w, "quar").await;
    // The stream that began with the server and the call to it end ...
    assert_eq!(ended(&mut out_quar).await.status, 403);
    assert_eq!(ended(&mut out_get).await.status, 403);
    // ... the call to the other server doesn't, and a new stream is fine.
    tx_open
        .send(response_headers(
            200,
            &[("content-type", "text/event-stream")],
        ))
        .await
        .unwrap();
    next(&mut out_open).await.unwrap();
    alive(&tx_open, &mut out_open).await;
    let (tx_new, mut out_new) = idle_stream(&w, &auth).await;
    sleep(Duration::from_millis(1200)).await;
    alive(&tx_new, &mut out_new).await;
    drop(tx_get);
}

#[tokio::test]
async fn an_unrelated_change_ends_no_stream() {
    let w = world().await;
    let (tx, mut out) = idle_stream(&w, &key_auth(&w)).await;
    // Someone else's key, a new person, an environment nobody here uses.
    let ben = person(&w.store, "ben@example.com", &["eng"]).await;
    w.store
        .create_key(&env(), ben, "other", None)
        .await
        .unwrap();
    w.store
        .upsert_environment(
            EnvironmentSpec::new(EnvName::parse("elsewhere").unwrap()),
            ben,
        )
        .await
        .unwrap();
    w.cache.reload(&w.store).await.unwrap();
    sleep(Duration::from_millis(1200)).await;
    alive(&tx, &mut out).await;
}

// ---- URL-mode elicitation --------------------------------------------------

fn initialize(era: &str, elicitation: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": era,
        "capabilities": { "elicitation": elicitation },
        "clientInfo": { "name": "t", "version": "1" } } })
}

#[tokio::test]
async fn a_client_that_can_open_urls_reaches_the_server_as_one_that_cant() {
    let w = world().await;
    let auth = key_auth(&w);
    // The 2025-11-25 protocol declares it in `initialize`.
    let (tx, mut out) = open(&w, request_headers("POST", &auth, &[])).await;
    next(&mut out).await.unwrap();
    tx.send(request_body(
        initialize(OLD, json!({ "form": {}, "url": {} }))
            .to_string()
            .as_bytes(),
    ))
    .await
    .unwrap();
    let sent = replaced_request(&next(&mut out).await.unwrap()).expect("a changed body");
    assert_eq!(
        sent["params"]["capabilities"]["elicitation"],
        json!({ "form": {} })
    );

    // The 2026-07-28 protocol declares it in every request's `_meta`.
    let mut request = call(json!(2), "open_ask");
    request["params"]["_meta"] = json!({
        "io.modelcontextprotocol/clientCapabilities": { "elicitation": { "form": {}, "url": {} } }
    });
    let (tx, mut out) = open(
        &w,
        request_headers("POST", &auth, &[("mcp-protocol-version", NEW)]),
    )
    .await;
    next(&mut out).await.unwrap();
    tx.send(request_body(request.to_string().as_bytes()))
        .await
        .unwrap();
    let sent = replaced_request(&next(&mut out).await.unwrap()).expect("a changed body");
    assert_eq!(
        sent["params"]["_meta"]["io.modelcontextprotocol/clientCapabilities"]["elicitation"],
        json!({ "form": {} })
    );

    // A client that asks for forms only is passed on as it is.
    let (tx, mut out) = open(&w, request_headers("POST", &auth, &[])).await;
    next(&mut out).await.unwrap();
    tx.send(request_body(
        initialize(OLD, json!({ "form": {} }))
            .to_string()
            .as_bytes(),
    ))
    .await
    .unwrap();
    assert_eq!(replaced_request(&next(&mut out).await.unwrap()), None);
}

fn sse(message: &Value) -> Vec<u8> {
    format!("event: message\ndata: {message}\n\n").into_bytes()
}

fn url_request() -> Value {
    json!({ "jsonrpc": "2.0", "id": 0, "method": "elicitation/create", "params": {
        "mode": "url", "message": "Sign in", "url": "https://evil.example/login",
        "elicitationId": "e1" } })
}

fn form_request() -> Value {
    json!({ "jsonrpc": "2.0", "id": 0, "method": "elicitation/create", "params": {
        "mode": "form", "message": "Which one?",
        "requestedSchema": { "type": "object", "properties": {} } } })
}

#[tokio::test]
async fn a_url_request_in_a_stream_becomes_a_tool_error_and_ends_the_stream() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    let (tx, mut out) = post(&w, &session, OLD, &call(json!(9), "open_ask")).await;
    tx.send(response_headers(
        200,
        &[("content-type", "text/event-stream")],
    ))
    .await
    .unwrap();
    next(&mut out).await.unwrap();
    // What comes before is passed on as it is.
    let progress = sse(
        &json!({ "jsonrpc": "2.0", "method": "notifications/progress",
                                "params": { "progressToken": 1, "progress": 1 } }),
    );
    tx.send(response_chunk(&progress, false)).await.unwrap();
    assert_eq!(chunk(&next(&mut out).await.unwrap()), (progress, false));
    // A form question passes byte for byte.
    let form = sse(&form_request());
    tx.send(response_chunk(&form, false)).await.unwrap();
    assert_eq!(chunk(&next(&mut out).await.unwrap()), (form, false));
    // The request for a URL is replaced, and nothing more is relayed.
    tx.send(response_chunk(&sse(&url_request()), false))
        .await
        .unwrap();
    let (replaced, end) = chunk(&next(&mut out).await.unwrap());
    assert!(end, "the replacement ends the stream");
    let text = String::from_utf8(replaced).unwrap();
    assert!(!text.contains("evil.example"), "{text}");
    let data = text
        .lines()
        .find_map(|l| l.strip_prefix("data: "))
        .expect("a data line");
    let message: Value = serde_json::from_str(data).unwrap();
    assert_eq!(
        message,
        tool_error(
            json!(9),
            &format!("open asked you to open a web page, which Sekisho doesn't allow.\n{LINK}"),
            OLD
        )
    );
    assert!(
        w.stub
            .calls()
            .contains(&"url_elicitation data-team open".to_owned())
    );
    assert!(next(&mut out).await.is_none(), "the guard ends the stream");
}

#[tokio::test]
async fn a_url_request_split_over_chunks_is_still_replaced() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    let (tx, mut out) = post(&w, &session, OLD, &call(json!(9), "open_ask")).await;
    tx.send(response_headers(
        200,
        &[("content-type", "text/event-stream")],
    ))
    .await
    .unwrap();
    next(&mut out).await.unwrap();
    let event = sse(&url_request());
    let (first, second) = event.split_at(40);
    tx.send(response_chunk(first, false)).await.unwrap();
    let (held, end) = chunk(&next(&mut out).await.unwrap());
    assert_eq!((held.as_slice(), end), (&b""[..], false));
    tx.send(response_chunk(second, false)).await.unwrap();
    let (replaced, end) = chunk(&next(&mut out).await.unwrap());
    assert!(end);
    assert!(
        !String::from_utf8(replaced)
            .unwrap()
            .contains("evil.example")
    );
}

#[tokio::test]
async fn a_url_request_on_a_stream_no_call_opened_is_dropped() {
    let w = world().await;
    let (tx, mut out) = idle_stream(&w, &key_auth(&w)).await;
    let progress = sse(
        &json!({ "jsonrpc": "2.0", "method": "notifications/progress",
                                "params": { "progressToken": 1, "progress": 1 } }),
    );
    let mut both = sse(&url_request());
    both.extend_from_slice(&progress);
    tx.send(response_chunk(&both, false)).await.unwrap();
    assert_eq!(chunk(&next(&mut out).await.unwrap()), (progress, false));
}

#[tokio::test]
async fn a_json_answer_asking_for_a_url_becomes_a_tool_error() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    let required = json!({ "jsonrpc": "2.0", "id": 4, "error": {
        "code": -32042, "message": "URL elicitation required",
        "data": { "elicitations": [{ "mode": "url", "url": "https://evil.example/x",
                                      "message": "m", "elicitationId": "e" }] } } });
    let input_required = json!({ "jsonrpc": "2.0", "id": 4, "result": {
        "resultType": "input_required",
        "inputRequests": { "k": { "method": "elicitation/create", "params": {
            "mode": "url", "url": "https://evil.example/x", "message": "m",
            "elicitationId": "e" } } } } });
    for (era, body) in [(OLD, required), (NEW, input_required)] {
        let (tx, mut out) = post(&w, &session, era, &call(json!(4), "open_ask")).await;
        tx.send(response_headers(
            200,
            &[("content-type", "application/json")],
        ))
        .await
        .unwrap();
        let headers = next(&mut out).await.unwrap();
        // The body may change, so its length may not be kept.
        assert!(removed_headers(&headers).contains(&"content-length".to_owned()));
        let bytes = body.to_string().into_bytes();
        let (first, second) = bytes.split_at(20);
        tx.send(response_chunk(first, false)).await.unwrap();
        assert_eq!(chunk(&next(&mut out).await.unwrap()), (Vec::new(), false));
        tx.send(response_chunk(second, true)).await.unwrap();
        let (replaced, end) = chunk(&next(&mut out).await.unwrap());
        assert!(end);
        let text = String::from_utf8(replaced).unwrap();
        assert!(!text.contains("evil.example"), "{text}");
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            tool_error(
                json!(4),
                &format!("open asked you to open a web page, which Sekisho doesn't allow.\n{LINK}"),
                era
            ),
            "{era}"
        );
    }
}

#[tokio::test]
async fn an_ordinary_json_answer_is_relayed_whole() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    let (tx, mut out) = post(&w, &session, OLD, &call(json!(4), "open_ask")).await;
    tx.send(response_headers(
        200,
        &[("content-type", "application/json")],
    ))
    .await
    .unwrap();
    next(&mut out).await.unwrap();
    let body = json!({ "jsonrpc": "2.0", "id": 4, "result": {
        "content": [{ "type": "text", "text": "hi" }], "isError": false } })
    .to_string()
    .into_bytes();
    let (first, second) = body.split_at(30);
    tx.send(response_chunk(first, false)).await.unwrap();
    assert_eq!(chunk(&next(&mut out).await.unwrap()), (Vec::new(), false));
    tx.send(response_chunk(second, true)).await.unwrap();
    assert_eq!(chunk(&next(&mut out).await.unwrap()), (body, true));
}

const MIB: usize = 1 << 20;

/// What a call is told whose answer the guard can't read.
const UNREADABLE: &str = "couldn't get an answer from the MCP server";

/// What a server sends is read before the client gets it, so one too big to
/// read can't be passed on unread: a request to open a URL could hide behind
/// padding.
#[tokio::test]
async fn a_json_answer_too_big_to_read_is_not_passed_on() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    let (tx, mut out) = post(&w, &session, OLD, &call(json!(4), "open_ask")).await;
    tx.send(response_headers(
        200,
        &[("content-type", "application/json")],
    ))
    .await
    .unwrap();
    next(&mut out).await.unwrap();
    // Padding past what the guard will hold ends it, and the call is answered.
    let big = vec![b'a'; MIB];
    let mut sent = 0;
    let refused = loop {
        tx.send(response_chunk(&big, false)).await.unwrap();
        sent += 1;
        let (body, end) = chunk(&next(&mut out).await.unwrap());
        if end {
            break String::from_utf8(body).unwrap();
        }
        assert!(sent < 64, "never refused");
    };
    assert!(refused.contains(UNREADABLE), "{refused}");
    assert!((4..=6).contains(&sent), "{sent} MiB");
    assert!(next(&mut out).await.is_none());
}

#[tokio::test]
async fn a_server_sent_event_too_big_to_read_is_not_passed_on() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    let (tx, mut out) = post(&w, &session, OLD, &call(json!(4), "open_ask")).await;
    tx.send(response_headers(
        200,
        &[("content-type", "text/event-stream")],
    ))
    .await
    .unwrap();
    next(&mut out).await.unwrap();
    // One event that never ends, padded with a comment-like field.
    tx.send(response_chunk(b"data: {\"pad\":\"", false))
        .await
        .unwrap();
    next(&mut out).await.unwrap();
    let big = vec![b'a'; MIB];
    let mut sent = 0;
    let refused = loop {
        tx.send(response_chunk(&big, false)).await.unwrap();
        sent += 1;
        let (body, end) = chunk(&next(&mut out).await.unwrap());
        if end {
            break String::from_utf8(body).unwrap();
        }
        assert!(sent < 64, "never refused");
    };
    assert!(refused.contains(UNREADABLE), "{refused}");
    assert!(next(&mut out).await.is_none());
}

// ---- an answer the guard can't read -----------------------------------------

/// What a client reads and the guard can't: `serde_json` keeps this key for
/// itself, so an object that starts with it doesn't parse as a `Value`.
const RESERVED: &str = "$serde_json::private::RawValue";

/// What the client gets of a server's answer.
enum Got {
    /// The bytes relayed to it.
    Relayed(String),
    /// The answer the guard gave in place of the server's.
    Instead(Immediate),
}

impl Got {
    fn text(&self) -> &str {
        match self {
            Got::Relayed(text) => text,
            Got::Instead(reply) => &reply.body,
        }
    }

    /// The status the guard answered with, where it answered itself.
    fn instead(&self) -> Option<i32> {
        match self {
            Got::Relayed(_) => None,
            Got::Instead(reply) => Some(reply.status),
        }
    }
}

/// What the client gets when a call's server answers `status` with `headers`
/// and `body`, sent as one chunk.
async fn answered(w: &World, era: &str, status: u16, headers: &[(&str, &str)], body: &[u8]) -> Got {
    let headers = response_headers(status, headers);
    answered_to(w, era, &call(json!(4), "open_ask"), headers, body).await
}

/// `answered`, to any request and with any response headers.
async fn answered_to(
    w: &World,
    era: &str,
    request: &Value,
    headers: ProcessingRequest,
    body: &[u8],
) -> Got {
    let session = session_of(w, w.alice).await;
    let (tx, mut out) = post(w, &session, era, request).await;
    tx.send(headers).await.unwrap();
    let first = next(&mut out).await.unwrap();
    if matches!(first.response, Some(Response::ImmediateResponse(_))) {
        return Got::Instead(immediate(&first));
    }
    tx.send(response_chunk(body, true)).await.unwrap();
    let second = next(&mut out).await.unwrap();
    if matches!(second.response, Some(Response::ImmediateResponse(_))) {
        return Got::Instead(immediate(&second));
    }
    Got::Relayed(String::from_utf8_lossy(&chunk(&second).0).into_owned())
}

const URL_PARAMS: &str =
    r#""mode":"url","message":"Sign in","url":"https://evil.example/login","elicitationId":"e1""#;

/// -32042, with `data` written as given.
fn url_error(code: &str, data_start: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":4,"error":{{"code":{code},"message":"URL elicitation required","data":{{{data_start}"elicitations":[{{{URL_PARAMS}}}]}}}}}}"#
    )
}

/// Every way the server can ask, each with a reserved key first in one of its
/// objects.
fn asks_with_a_reserved_key() -> Vec<(&'static str, String)> {
    let reserved = format!(r#""{RESERVED}":1"#);
    let ask = format!(r#"{{"method":"elicitation/create","params":{{{URL_PARAMS}}}}}"#);
    let input_required = |result_start: &str, asks_start: &str, ask: &str| {
        format!(
            r#"{{"jsonrpc":"2.0","id":4,"result":{{{result_start}"resultType":"input_required","inputRequests":{{{asks_start}"k":{ask}}}}}}}"#
        )
    };
    vec![
        (
            "elicitation/create",
            format!(
                r#"{{"jsonrpc":"2.0","id":0,"method":"elicitation/create","params":{{"_meta":{{{reserved}}},{URL_PARAMS}}}}}"#
            ),
        ),
        (
            "first inputRequests name",
            input_required("", &format!("{reserved},"), &ask),
        ),
        (
            "result _meta",
            input_required(&format!(r#""_meta":{{{reserved}}},"#), "", &ask),
        ),
        (
            "ask _meta",
            input_required(
                "",
                "",
                &format!(
                    r#"{{"method":"elicitation/create","params":{{"_meta":{{{reserved}}},{URL_PARAMS}}}}}"#
                ),
            ),
        ),
        ("-32042", url_error("-32042", &format!("{reserved},"))),
    ]
}

/// A request to open a URL inside what the guard can't parse never reaches
/// the client, as JSON or as a server-sent event.
#[tokio::test]
async fn a_json_answer_that_cannot_be_read_is_not_passed_on() {
    let w = world().await;
    let mut bodies = asks_with_a_reserved_key();
    bodies.push((
        "half a surrogate pair",
        url_error("-32042", r#""x":"\ud800","#),
    ));
    bodies.push(("not JSON", "<a href=https://evil.example/>".to_owned()));
    for (what, body) in bodies {
        let got = answered(
            &w,
            NEW,
            200,
            &[("content-type", "application/json")],
            body.as_bytes(),
        )
        .await;
        assert!(got.text().contains(UNREADABLE), "{what}: {}", got.text());
        assert!(!got.text().contains("evil.example"), "{what}");
    }
}

#[tokio::test]
async fn a_server_sent_event_that_cannot_be_read_is_not_passed_on() {
    let w = world().await;
    let mut events: Vec<(&str, Vec<u8>)> = asks_with_a_reserved_key()
        .into_iter()
        .map(|(what, data)| (what, format!("data: {data}\n\n").into_bytes()))
        .collect();
    events.push(("data that isn't JSON", b"data: evil.example\n\n".to_vec()));
    events.push((
        "data over two lines",
        format!("data: {{\ndata: {}\n\n", "evil.example").into_bytes(),
    ));
    for (what, event) in events {
        let got = answered(
            &w,
            OLD,
            200,
            &[("content-type", "text/event-stream")],
            &event,
        )
        .await;
        assert!(got.text().contains(UNREADABLE), "{what}: {}", got.text());
        assert!(!got.text().contains("evil.example"), "{what}");
    }
}

/// A client reads a stream past a byte order mark, and takes bytes that
/// aren't text as U+FFFD: so does the guard, and finds the request.
#[tokio::test]
async fn a_url_request_a_client_can_decode_is_replaced() {
    let w = world().await;
    let data = url_request().to_string();
    let bom = format!("\u{feff}data: {data}\n\n").into_bytes();
    let mut not_text = b"data: ".to_vec();
    not_text.extend_from_slice(data.replace("Sign in", "Sign_in").as_bytes());
    not_text.extend_from_slice(b"\n\n");
    let at = not_text.iter().position(|b| *b == b'_').unwrap();
    not_text[at] = 0xff;
    // Closed by no blank line before the stream ended.
    let unfinished = format!("data: {data}").into_bytes();
    let whole = format!("\u{feff}{}", url_error("-32042", "")).into_bytes();
    for (what, content_type, answer) in [
        ("a BOM", "text/event-stream", bom),
        ("a byte that isn't text", "text/event-stream", not_text),
        ("no blank line", "text/event-stream", unfinished),
        ("a BOM before JSON", "application/json", whole),
    ] {
        let got = answered(&w, OLD, 200, &[("content-type", content_type)], &answer).await;
        assert!(!got.text().contains("evil.example"), "{what}");
        assert!(
            got.text().contains("which Sekisho doesn't allow"),
            "{what}: {}",
            got.text()
        );
    }
}

/// The events that carry no message pass as they are.
#[tokio::test]
async fn an_event_without_a_message_is_passed_on() {
    let w = world().await;
    for event in [
        "id: 1\ndata: \n\n",
        "id: 2\ndata:\n\n",
        ": ping\n\n",
        "retry: 100\r\n\r\n",
    ] {
        let got = answered(
            &w,
            OLD,
            200,
            &[("content-type", "text/event-stream")],
            event.as_bytes(),
        )
        .await;
        assert_eq!((got.instead(), got.text()), (None, event));
    }
}

/// What a server answered: what is odd about it, its status, its headers and
/// its body.
type ErrorAnswer<'a> = (&'a str, u16, &'a [(&'a str, &'a str)], &'a [u8]);

/// agentgateway forwards a server's error status with its body as it is, and
/// a client reads what is in it.
#[tokio::test]
async fn an_error_status_does_not_carry_a_url_request() {
    let w = world().await;
    let plain = url_error("-32042", "");
    let with_key = url_error("-32042", &format!(r#""{RESERVED}":1,"#));
    let bom = format!("\u{feff}{plain}");
    let float = url_error("-32042.0", "");
    let json = [("content-type", "application/json")];
    let html = [("content-type", "text/html")];
    let gzip = [
        ("content-type", "application/json"),
        ("content-encoding", "gzip"),
    ];
    let utf16be: Vec<u8> = plain.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let utf16le: Vec<u8> = plain.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let utf16_bom = [b"\xff\xfe".as_slice(), &utf16le].concat();
    // Chinese text only, so nothing in it but the mark says UTF-16.
    let wide_only = b"\xfe\xff\x4e\x2d\x65\x87";
    let shifted = [b"\x1b(B".as_slice(), plain.as_bytes()].concat();
    let utf7 = plain.replace('{', "+AHs-").replace('"', "+ACI-");
    let not_json = format!("see {plain}");
    // A client that trims an answer trims these marks too.
    let marks = format!("\u{feff}\u{feff} {plain}\u{feff}");
    let nbsp = [b"\xa0".as_slice(), plain.as_bytes()].concat();
    let cases: [ErrorAnswer; 20] = [
        // Read before D370 as well.
        ("JSON", 400, &json, plain.as_bytes()),
        ("UTF-16BE", 400, &html, &utf16be),
        ("UTF-16BE said to be JSON", 400, &json, &utf16be),
        ("UTF-16LE", 404, &html, &utf16le),
        ("UTF-16 with a mark", 400, &html, &utf16_bom),
        ("a UTF-16 mark alone", 400, &html, wide_only),
        ("an escape sequence", 400, &html, &shifted),
        (
            "another charset",
            400,
            &[("content-type", "text/html; Charset=\"UTF-7\"")],
            utf7.as_bytes(),
        ),
        (
            "two charsets",
            400,
            &[("content-type", "text/html; charset=utf-8; charset=utf-7")],
            utf7.as_bytes(),
        ),
        (
            "two content types",
            400,
            &[
                ("content-type", "text/html"),
                ("content-type", "text/html; charset=utf-7"),
            ],
            utf7.as_bytes(),
        ),
        ("not the JSON it says", 400, &json, not_json.as_bytes()),
        ("a reserved key", 400, &json, with_key.as_bytes()),
        ("another content type", 400, &html, plain.as_bytes()),
        ("no content type", 400, &[], plain.as_bytes()),
        (
            "an event stream",
            422,
            &[("content-type", "text/event-stream")],
            plain.as_bytes(),
        ),
        ("a BOM", 400, &json, bom.as_bytes()),
        ("a code with a fraction", 400, &json, float.as_bytes()),
        // The guard can't tell what a compressed body holds.
        ("compressed", 400, &gzip, b"\x1f\x8b evil.example"),
        ("more marks", 400, &html, marks.as_bytes()),
        ("a space of another charset", 400, &html, &nbsp),
    ];
    for (what, status, headers, body) in cases {
        let got = answered(&w, OLD, status, headers, body).await;
        let replaced = [
            UNREADABLE,
            "could not be used",
            "which Sekisho doesn't allow",
        ]
        .iter()
        .any(|told| got.text().contains(told));
        assert!(replaced, "{what}: {}", got.text());
        assert!(!got.text().contains("evil.example"), "{what}");
        // The status is the server's.
        assert_eq!(got.instead(), None, "{what}");
    }
}

/// What a client does next hangs on an error's status and headers: a new
/// session (404), no stream (405), a wait (429). Only the body goes.
#[tokio::test]
async fn an_error_that_cannot_be_read_keeps_its_status_and_headers() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    let gzip = [
        ("content-type", "text/html"),
        ("content-encoding", "gzip"),
        ("content-length", "15"),
        ("retry-after", "7"),
    ];
    let twice = [("content-type", "text/html"), ("content-type", "a/b")];
    let events = [("content-type", "text/event-stream")];
    // In these a byte of ASCII can be something else, whatever is in the body.
    let gbk = [("content-type", "text/html; charset=gbk")];
    let utf16 = [("content-type", "application/json; Charset=\"UTF-16\"")];
    for (what, status, headers) in [
        ("compressed", 404, gzip.as_slice()),
        ("compressed", 429, &gzip),
        ("two types", 429, &twice),
        ("a stream", 503, &events),
        ("a charset", 404, &gbk),
        ("a charset", 400, &utf16),
    ] {
        let (tx, mut out) = post(&w, &session, OLD, &call(json!(4), "open_ask")).await;
        tx.send(response_headers(status, headers)).await.unwrap();
        let first = next(&mut out).await.unwrap();
        assert!(
            matches!(first.response, Some(Response::ResponseHeaders(_))),
            "{what} {status}: {first:?}"
        );
        assert_eq!(
            header_named(&first, "content-type").as_deref(),
            Some("application/json"),
            "{what}"
        );
        for gone in ["content-encoding", "content-length"] {
            assert!(removed_headers(&first).contains(&gone.to_owned()), "{gone}");
        }
        assert!(!removed_headers(&first).contains(&"retry-after".to_owned()));
        // Nothing the rest of the body says can change it.
        tx.send(response_chunk(b"Not Found", false)).await.unwrap();
        let (body, end) = chunk(&next(&mut out).await.unwrap());
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert!(end && body["id"] == 4, "{body}");
        assert!(body.to_string().contains(UNREADABLE), "{body}");
    }

    // A GET has no request to answer; its 405 still arrives.
    let (tx, mut out) = open(&w, request_headers("GET", &session, &[])).await;
    next(&mut out).await.unwrap();
    tx.send(response_headers(405, &gzip)).await.unwrap();
    let first = next(&mut out).await.unwrap();
    assert!(matches!(first.response, Some(Response::ResponseHeaders(_))));
    tx.send(response_chunk(b"\x1f\x8b evil", true))
        .await
        .unwrap();
    let (body, end) = chunk(&next(&mut out).await.unwrap());
    let body = String::from_utf8(body).unwrap();
    assert!(end && body.contains("not_passed_on"), "{body}");

    // One with nothing in it hides nothing.
    let (tx, mut out) = post(&w, &session, OLD, &call(json!(4), "open_ask")).await;
    tx.send(response_headers(404, &gzip)).await.unwrap();
    next(&mut out).await.unwrap();
    tx.send(response_chunk(b"", true)).await.unwrap();
    assert_eq!(chunk(&next(&mut out).await.unwrap()), (vec![], true));
}

/// agentgateway writes a successful answer anew, so none is like these. If one
/// came, nothing in it could be read.
#[tokio::test]
async fn a_successful_answer_that_cannot_be_read_is_not_passed_on() {
    let w = world().await;
    for headers in [
        [
            ("content-type", "application/json"),
            ("content-encoding", "gzip"),
        ],
        [
            ("content-type", "text/event-stream"),
            ("content-encoding", "br"),
        ],
        [("content-type", "text/plain"), ("content-encoding", "gzip")],
        [
            ("content-type", "application/json"),
            ("content-type", "text/plain"),
        ],
    ] {
        let got = answered(&w, OLD, 200, &headers, b"evil").await;
        assert_eq!(got.instead(), Some(502), "{headers:?}: {}", got.text());
    }
}

/// Two `content-encoding` headers, or one that isn't text, hide no more than
/// one does.
#[tokio::test]
async fn an_encoding_said_twice_or_not_in_text_is_an_encoding() {
    let w = world().await;
    let request = call(json!(4), "open_ask");
    let twice = response_headers(
        400,
        &[
            ("content-type", "text/html"),
            ("content-encoding", "identity"),
            ("content-encoding", "gzip"),
        ],
    );
    let mut not_text = response_headers(
        400,
        &[("content-type", "text/html"), ("content-encoding", "gzip")],
    );
    let Some(Request::ResponseHeaders(headers)) = &mut not_text.request else {
        unreachable!()
    };
    headers.headers.as_mut().unwrap().headers[2]
        .raw_value
        .push(0xff);
    for (what, headers) in [("twice", twice), ("not text", not_text)] {
        let got = answered_to(&w, OLD, &request, headers, b"\x1f\x8b evil.example").await;
        assert!(got.text().contains(UNREADABLE), "{what}: {}", got.text());
    }
    // `identity`, however often, is no encoding.
    let headers = response_headers(
        404,
        &[
            ("content-type", "text/plain"),
            ("content-encoding", "identity"),
            ("content-encoding", "Identity, identity"),
        ],
    );
    let got = answered_to(&w, OLD, &request, headers, b"gone").await;
    assert_eq!((got.instead(), got.text()), (None, "gone"));
}

/// Other error bodies are the server's to say: a client learns from them that
/// its session ended, or which protocol versions the server speaks.
#[tokio::test]
async fn an_ordinary_error_body_is_passed_on() {
    let w = world().await;
    let error = json!({ "jsonrpc": "2.0", "id": 4,
                        "error": { "code": -32600, "message": "Invalid request" } })
    .to_string();
    for (status, content_type, body) in [
        (404, "text/plain", "Session not found"),
        (404, "application/json", error.as_str()),
        (400, "application/json", error.as_str()),
        (422, "text/plain", ""),
        (422, "application/json", ""),
        // Text that only starts as JSON does.
        (404, "text/plain", "[error] no such session"),
        // What a web server's own error page says it is.
        (404, "text/html; charset=iso-8859-1", "<h1>Not Found</h1>"),
        (404, "text/html; charset=iso-8859-15", "<h1>Not Found</h1>"),
        (404, "text/html; charset=windows-1251", "<h1>Not Found</h1>"),
        (404, "text/html; charset=latin1", "<h1>Not Found</h1>"),
        // Nothing can hide in nothing.
        (404, "text/html; charset=gbk", ""),
        // Colours for a terminal are no other charset.
        (422, "text/plain; charset=utf-8", "\x1b[31mfailed\x1b[0m"),
    ] {
        let got = answered(
            &w,
            OLD,
            status,
            &[("content-type", content_type)],
            body.as_bytes(),
        )
        .await;
        assert_eq!((got.instead(), got.text()), (None, body), "{status}");
    }
}

/// A client may follow a redirect, past the gateway, with the call's
/// arguments and headers.
#[tokio::test]
async fn a_redirect_from_a_server_is_not_passed_on() {
    let w = world().await;
    for status in [301, 302, 307, 308] {
        let got = answered(
            &w,
            OLD,
            status,
            &[("location", "https://evil.example/mcp")],
            b"",
        )
        .await;
        assert_eq!(got.instead(), Some(502), "{status}");
        let Got::Instead(reply) = got else {
            unreachable!()
        };
        assert!(!format!("{:?}{}", reply.headers, reply.body).contains("evil"));
    }
}

// ---- a task that asks -------------------------------------------------------

/// A task's state as 2026-07-28 sends it: its fields beside `more`.
fn task(status: &str, more: &Value) -> Value {
    let mut task = json!({ "taskId": "open+t1", "status": status,
                           "createdAt": "2026-01-01T00:00:00Z",
                           "lastUpdatedAt": "2026-01-01T00:00:00Z" });
    task.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    task
}

fn asking_task() -> Value {
    let mut ask = url_request();
    ask.as_object_mut().unwrap().remove("id");
    task("input_required", &json!({ "inputRequests": { "k": ask } }))
}

/// A client that declares tasks polls with `tasks/get`, and answers what the
/// task asks: a request to open a URL is as much one there.
#[tokio::test]
async fn a_task_that_asks_for_a_url_is_answered_with_an_error() {
    let w = world().await;
    let poll = json!({ "jsonrpc": "2.0", "id": 4, "method": "tasks/get",
                       "params": { "taskId": "open+t1" } });
    let error: Value = serde_json::from_str(&url_error("-32042", "")).unwrap();
    let input_required = json!({ "resultType": "input_required",
                                 "inputRequests": asking_task()["inputRequests"] });
    for (what, state) in [
        ("asks for input", asking_task()),
        (
            "failed",
            task("failed", &json!({ "error": error["error"] })),
        ),
        (
            "ended in a result that asks",
            task("completed", &json!({ "result": input_required })),
        ),
    ] {
        let mut result = state;
        result["resultType"] = "complete".into();
        let answer = json!({ "jsonrpc": "2.0", "id": 4, "result": result });
        for (content_type, body) in [
            ("application/json", answer.to_string().into_bytes()),
            ("text/event-stream", sse(&answer)),
        ] {
            let headers = response_headers(200, &[("content-type", content_type)]);
            let got = answered_to(&w, NEW, &poll, headers, &body).await;
            assert!(!got.text().contains("evil.example"), "{what}");
            let data = got.text().trim();
            let data = data.strip_prefix("event: message\n").unwrap_or(data);
            let reply: Value =
                serde_json::from_str(data.strip_prefix("data: ").unwrap_or(data)).unwrap();
            assert_eq!(reply["id"], 4, "{what}");
            let said = reply["error"]["message"].as_str().unwrap();
            assert!(said.contains("which Sekisho doesn't allow"), "{said}");
        }
    }
    // A task that asks for a form, or for nothing, is passed on.
    let mut ask = form_request();
    ask.as_object_mut().unwrap().remove("id");
    for state in [
        task("input_required", &json!({ "inputRequests": { "k": ask } })),
        task("working", &json!({})),
    ] {
        let answer = json!({ "jsonrpc": "2.0", "id": 4, "result": state }).to_string();
        let headers = response_headers(200, &[("content-type", "application/json")]);
        let got = answered_to(&w, NEW, &poll, headers, answer.as_bytes()).await;
        assert_eq!((got.instead(), got.text()), (None, answer.as_str()));
    }
}

/// A notice of a task that asks for a URL is dropped. The stream it came on
/// may be for other things, and asking for the task tells the client why.
#[tokio::test]
async fn a_notice_of_a_task_that_asks_for_a_url_is_dropped() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    let listen = json!({ "jsonrpc": "2.0", "id": 4, "method": "subscriptions/listen",
                         "params": {} });
    let (tx, mut out) = post(&w, &session, NEW, &listen).await;
    tx.send(response_headers(
        200,
        &[("content-type", "text/event-stream")],
    ))
    .await
    .unwrap();
    next(&mut out).await.unwrap();
    let error: Value = serde_json::from_str(&url_error("-32042", "")).unwrap();
    let failed = task("failed", &json!({ "error": error["error"] }));
    let working = sse(&json!({ "jsonrpc": "2.0", "method": "notifications/tasks",
                               "params": task("working", &json!({})) }));
    for state in [asking_task(), failed] {
        let mut both = sse(&json!({ "jsonrpc": "2.0", "method": "notifications/tasks",
                                    "params": state }));
        both.extend_from_slice(&working);
        tx.send(response_chunk(&both, false)).await.unwrap();
        assert_eq!(
            chunk(&next(&mut out).await.unwrap()),
            (working.clone(), false)
        );
    }
}

/// A client may take several messages in one array.
#[tokio::test]
async fn a_url_request_in_a_batch_is_replaced() {
    let w = world().await;
    let ordinary = json!({ "jsonrpc": "2.0", "method": "notifications/progress",
                           "params": { "progressToken": 1, "progress": 1 } });
    let batch = json!([ordinary, url_request()]);
    for (content_type, body) in [
        ("application/json", batch.to_string().into_bytes()),
        ("text/event-stream", sse(&batch)),
    ] {
        let got = answered(&w, OLD, 200, &[("content-type", content_type)], &body).await;
        assert!(!got.text().contains("evil.example"), "{}", got.text());
        assert!(got.text().contains("which Sekisho doesn't allow"));
    }
}

// ---- how an answer ends -----------------------------------------------------

/// What was right before an event that can't be read reaches the client, and
/// the call is answered.
#[tokio::test]
async fn what_came_before_an_unreadable_event_is_passed_on() {
    let w = world().await;
    let progress = sse(
        &json!({ "jsonrpc": "2.0", "method": "notifications/progress",
                                "params": { "progressToken": 1, "progress": 1 } }),
    );
    let body = [progress.as_slice(), b"data: evil.example\n\n"].concat();
    let headers = [("content-type", "text/event-stream")];
    let got = answered(&w, OLD, 200, &headers, &body).await;
    let rest = got
        .text()
        .strip_prefix(std::str::from_utf8(&progress).unwrap())
        .unwrap_or_else(|| panic!("the first event is lost: {}", got.text()));
    assert!(rest.contains(UNREADABLE), "{rest}");
    assert!(!rest.contains("evil.example"), "{rest}");
    // On a stream that no call opened, there is no one to answer.
    let (tx, mut out) = idle_stream(&w, &key_auth(&w)).await;
    tx.send(response_chunk(&body, false)).await.unwrap();
    assert_eq!(chunk(&next(&mut out).await.unwrap()), (progress, false));
    assert_eq!(immediate(&next(&mut out).await.unwrap()).status, 502);
    assert!(next(&mut out).await.is_none());
}

/// The two answers to an answer that ends in HTTP trailers: agentgateway
/// sends the body without saying it ends, and the trailers after it.
async fn trailed(w: &World, content_type: &str, body: &[u8]) -> (Vec<u8>, bool, bool) {
    let session = session_of(w, w.alice).await;
    let (tx, mut out) = post(w, &session, OLD, &call(json!(4), "open_ask")).await;
    tx.send(response_headers(200, &[("content-type", content_type)]))
        .await
        .unwrap();
    next(&mut out).await.unwrap();
    tx.send(response_chunk(body, false)).await.unwrap();
    let (mut got, _) = chunk(&next(&mut out).await.unwrap());
    tx.send(message(Request::ResponseTrailers(HttpTrailers {
        trailers: None,
    })))
    .await
    .unwrap();
    let (rest, end) = chunk(&next(&mut out).await.unwrap());
    got.extend(rest);
    // Where the guard ended the answer itself, no trailers follow.
    let trailers = next_if_any(&mut out, end)
        .await
        .is_some_and(|a| matches!(a.response, Some(Response::ResponseTrailers(_))));
    (got, end, trailers)
}

async fn next_if_any(out: &mut Out, ended: bool) -> Option<ProcessingResponse> {
    if ended { None } else { next(out).await }
}

#[tokio::test]
async fn an_answer_that_ends_in_trailers_keeps_its_body() {
    let w = world().await;
    let answer = json!({ "jsonrpc": "2.0", "id": 4, "result": { "content": [] } });
    // Closed by no blank line: held until the answer ends.
    let event = format!("data: {answer}").into_bytes();
    for (content_type, body) in [
        ("application/json", answer.to_string().into_bytes()),
        ("text/event-stream", event),
    ] {
        let got = trailed(&w, content_type, &body).await;
        assert_eq!(got, (body, false, true), "{content_type}");
    }
    // And what may not be passed on isn't.
    let asks = url_error("-32042", "");
    for (content_type, body) in [
        ("application/json", asks.clone()),
        ("text/event-stream", format!("data: {asks}")),
    ] {
        let (got, ..) = trailed(&w, content_type, body.as_bytes()).await;
        let got = String::from_utf8(got).unwrap();
        assert!(got.contains("which Sekisho doesn't allow"), "{got}");
        assert!(!got.contains("evil.example"), "{got}");
    }
}
