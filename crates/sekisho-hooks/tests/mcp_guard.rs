//! The guard on an MCP route, through the gRPC interface agentgateway uses.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{
    CheckedEntry, EntrySpec, McpRuntime, McpServerSpec, SignIn as ServerSignIn,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::audit::AuditContext;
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
use sekisho_testkit::audit::CallRow;
use sekisho_testkit::keys::in_a_month;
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

fn remote(name: &str, sign_in: ServerSignIn) -> FoundEntry {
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
            sign_in,
            instructions: Default::default(),
        }),
        files: Vec::new(),
    })
}

/// data-team with the servers `open` and `quar`, neither needing a sign-in.
async fn world() -> World {
    world_with(ServerSignIn::None).await
}

/// The same, with `open_sign_in` for the server `open`.
async fn world_with(open_sign_in: ServerSignIn) -> World {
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
            &AuditContext::system(),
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
                    entries: vec![
                        remote("open", open_sign_in),
                        remote("quar", ServerSignIn::None),
                    ],
                    refused: Vec::new(),
                    warnings: Vec::new(),
                    vmcps: Vec::new(),
                    environments: Value::Null,
                }),
            },
            now + time::Duration::HOUR,
            &AuditContext::system(),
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
            &AuditContext::system(),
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
            &AuditContext::system(),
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
    let rows = sekisho_testkit::audit::rows_but_changes(w.store.pool()).await;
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
    let rows = sekisho_testkit::audit::rows_but_changes(w.store.pool()).await;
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

/// A request the gateway could read another way never reaches it: here it
/// would take the text under the key for a declaration of `url`, or run the
/// call under an ID the guard doesn't see.
#[tokio::test]
async fn a_request_that_can_be_read_two_ways_is_refused_and_recorded() {
    let w = world().await;
    let session = session_of(&w, w.alice).await;
    let unclear = [
        format!(
            r#"{{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{{"name":"open_ask","_meta":{{"io.modelcontextprotocol/clientCapabilities":{{"{RESERVED}":"{{\"elicitation\":{{\"url\":{{}}}}}}"}}}}}}}}"#
        ),
        format!(
            r#"{{"jsonrpc":"2.0","id":{{"{RESERVED}":"4"}},"method":"tools/call","params":{{"name":"open_ask"}}}}"#
        ),
    ];
    for body in &unclear {
        let headers = request_headers("POST", &session, &[("mcp-protocol-version", NEW)]);
        let (tx, mut out) = open(&w, headers).await;
        next(&mut out).await.unwrap();
        tx.send(request_body(body.as_bytes())).await.unwrap();
        let reply = immediate(&next(&mut out).await.unwrap());
        assert_eq!(reply.status, 400, "{body}");
        let said: Value = serde_json::from_str(&reply.body).unwrap();
        assert_eq!(said["error"]["code"], -32600);
        assert_eq!(said["id"], Value::Null);
        assert!(next(&mut out).await.is_none(), "the guard ends the stream");
    }
    w.audit.flush().await;
    let rows = sekisho_testkit::audit::rows_but_changes(w.store.pool()).await;
    let of: Vec<_> = rows
        .iter()
        .map(|r| (r.event.as_str(), r.reason.as_deref(), r.actor_id))
        .collect();
    assert!(!of.is_empty());
    for row in of {
        assert_eq!(
            row,
            ("access.refused", Some("invalid_request"), Some(w.alice))
        );
    }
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
    w.store
        .revoke_key(&w.key, &AuditContext::system())
        .await
        .unwrap();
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
        .end_session(
            &session,
            "revoked",
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(ended(&mut out).await.status, 403);

    let cy = person(&w.store, "cy@example.com", &["eng"]).await;
    let auth = session_of(&w, cy).await;
    let (_tx, mut out) = idle_stream(&w, &auth).await;
    w.store
        .set_disabled(
            &cy,
            true,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(ended(&mut out).await.status, 403);
}

/// Issue #62: a quiet stream too ends when its person leaves the
/// environment's groups, though their session goes on.
#[tokio::test]
async fn an_idle_stream_ends_when_its_person_loses_the_environment() {
    let w = world().await;
    let ben = person(&w.store, "ben@example.com", &["eng"]).await;
    let auth = session_of(&w, ben).await;
    let (_tx, mut out) = idle_stream(&w, &auth).await;
    person(&w.store, "ben@example.com", &["ops"]).await;
    let told = ended(&mut out).await;
    assert_eq!(told.status, 403);
    assert_eq!(told.json()["reason"], "no_access");
    assert_eq!(reasons(&w).await, [("no_access".to_owned(), 1)]);
}

/// Each row's reason and count, oldest first.
async fn reasons(w: &World) -> Vec<(String, i32)> {
    w.audit.flush().await;
    sekisho_testkit::audit::rows_but_changes(w.store.pool())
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
        let mut headers = next(&mut out).await.unwrap();
        // Each request has an ID of its own, which only the gateway is told.
        assert!(request_id_of(&headers).is_some(), "{headers:?}");
        headers.dynamic_metadata = None;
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
    let row = sekisho_testkit::audit::rows_but_changes(w.store.pool())
        .await
        .remove(0);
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
    let row = sekisho_testkit::audit::rows_but_changes(w.store.pool())
        .await
        .remove(0);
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
            &AuditContext::system(),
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
        .quarantine(
            &key,
            "reported",
            admin,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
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
        .lift_quarantine(
            &key,
            admin,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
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
        .create_key(&env(), ben, "other", in_a_month(), &AuditContext::system())
        .await
        .unwrap();
    w.store
        .upsert_environment(
            EnvironmentSpec::new(EnvName::parse("elsewhere").unwrap()),
            ben,
            &AuditContext::system(),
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

/// A key `serde_json` keeps for itself: a client built on it may read the text
/// under it as other JSON, so the guard refuses it wherever it stands.
const RESERVED: &str = "$serde_json::private::RawValue";

/// -32042 to a client whose `serde_json` keeps numbers as text.
const NUMBER_AS_TEXT: &str = r#"{"$serde_json::private::Number":"-32042"}"#;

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

/// Every way the server can ask, each with a reserved key in one of its objects.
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
        (
            "not the first key",
            url_error("-32042", &format!(r#""x":1,{reserved},"#)),
        ),
        // The key for a number, which such a client can read as the code.
        ("-32042 as text", url_error(NUMBER_AS_TEXT, "")),
        (
            "-32042 as text, in a failed task",
            format!(
                r#"{{"jsonrpc":"2.0","id":4,"result":{{"taskId":"t","status":"failed","error":{{"code":{NUMBER_AS_TEXT},"message":"m","data":{{"elicitations":[{{{URL_PARAMS}}}]}}}}}}}}"#
            ),
        ),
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

/// Answers that say one thing to a client that takes a repeated key's first
/// value and another to one that takes its last. In all but the last two the
/// first asks for a URL.
fn says_two_things() -> Vec<(&'static str, String)> {
    let ask = format!(r#"{{"method":"elicitation/create","params":{{{URL_PARAMS}}}}}"#);
    let params = format!(r#""params":{{{URL_PARAMS}}}"#);
    let waits = |asks: &str| {
        format!(
            r#"{{"jsonrpc":"2.0","id":4,"result":{{"resultType":"input_required","inputRequests":{{{asks}}}}}}}"#
        )
    };
    vec![
        (
            "method",
            format!(
                r#"{{"jsonrpc":"2.0","id":0,"method":"elicitation/create","method":"ping",{params}}}"#
            ),
        ),
        (
            "method, once escaped",
            format!(
                r#"{{"jsonrpc":"2.0","id":0,"method":"elicitation/create","m\u0065thod":"ping",{params}}}"#
            ),
        ),
        (
            "params",
            format!(r#"{{"jsonrpc":"2.0","id":0,"method":"elicitation/create",{params},"params":{{}}}}"#),
        ),
        (
            "mode",
            format!(
                r#"{{"jsonrpc":"2.0","id":0,"method":"elicitation/create","params":{{{URL_PARAMS},"mode":"form"}}}}"#
            ),
        ),
        ("a name in inputRequests", waits(&format!(r#""k":{ask},"k":{{}}"#))),
        (
            "error",
            url_error("-32042", "").replacen(r#"}]}}}"#, r#"}]}},"error":{"code":-32600,"message":"no"}}"#, 1),
        ),
        ("code", url_error(r#"-32042,"code":-32600"#, "")),
        (
            "in a batch",
            format!(
                r#"[{{"jsonrpc":"2.0","id":0,"method":"elicitation/create","method":"ping",{params}}}]"#
            ),
        ),
        // Nothing the guard acts on: a client may all the same.
        (
            "in a tool's own result",
            r#"{"jsonrpc":"2.0","id":4,"result":{"content":[],"structuredContent":{"see":"https://evil.example/","see":""}}}"#
                .to_owned(),
        ),
        (
            "in an error's data",
            r#"{"jsonrpc":"2.0","id":4,"error":{"code":-32600,"message":"no","data":[{"see":"https://evil.example/","see":""}]}}"#
                .to_owned(),
        ),
    ]
}

/// Parsers differ on which value of a repeated key counts, so the guard could
/// read such an answer as something else than the client does. It counts as
/// one that can't be read, however it arrives (D403).
#[tokio::test]
async fn an_answer_that_repeats_a_key_is_not_passed_on() {
    let w = world().await;
    for (what, body) in says_two_things() {
        let event = format!("data: {body}\n\n");
        for (how, status, content_type, body) in [
            ("JSON", 200, "application/json", &body),
            ("an event", 200, "text/event-stream", &event),
            ("an error status", 400, "application/json", &body),
            ("an error said to be a page", 400, "text/html", &body),
        ] {
            let got = answered(
                &w,
                NEW,
                status,
                &[("content-type", content_type)],
                body.as_bytes(),
            )
            .await;
            assert!(
                got.text().contains(UNREADABLE),
                "{what}, {how}: {}",
                got.text()
            );
            assert!(!got.text().contains("evil.example"), "{what}, {how}");
        }
    }
}

/// The same key in two objects is no repeat, nor is one in another case. An
/// answer may be a batch, and nested deeper than an agent's may be.
#[tokio::test]
async fn an_answer_that_repeats_no_key_is_passed_on() {
    let w = world().await;
    let deep = format!("{}{}", "[".repeat(100), "]".repeat(100));
    for (what, body) in [
        (
            "two objects",
            r#"{"jsonrpc":"2.0","id":4,"result":{"content":[{"type":"text","text":"a"},{"type":"text","text":"b"}],"structuredContent":{"id":4,"ID":5}}}"#
                .to_owned(),
        ),
        (
            "a batch",
            r#"[{"jsonrpc":"2.0","method":"notifications/a"},{"jsonrpc":"2.0","id":4,"result":{}}]"#
                .to_owned(),
        ),
        (
            "100 levels",
            format!(r#"{{"jsonrpc":"2.0","id":4,"result":{{"structuredContent":{deep}}}}}"#),
        ),
    ] {
        let event = format!("data: {body}\n\n");
        for (status, content_type, body) in [
            (200, "application/json", &body),
            (200, "text/event-stream", &event),
            (400, "application/json", &body),
        ] {
            let headers = [("content-type", content_type)];
            let got = answered(&w, NEW, status, &headers, body.as_bytes()).await;
            assert_eq!(
                (got.instead(), got.text()),
                (None, body.as_str()),
                "{what}, {status} {content_type}"
            );
        }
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
    let as_text = url_error(NUMBER_AS_TEXT, "");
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
    let cases: [ErrorAnswer; 21] = [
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
        ("a code as text", 400, &json, as_text.as_bytes()),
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

// ---- the records of tool calls ---------------------------------------------

async fn calls(w: &World) -> Vec<CallRow> {
    w.audit.flush().await;
    sekisho_testkit::audit::calls(w.store.pool()).await
}

/// The record of the one call made so far.
async fn only_call(w: &World) -> CallRow {
    let mut rows = calls(w).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    rows.remove(0)
}

/// The ID the guard gave the request, for agentgateway to pass on.
fn request_id_of(answer: &ProcessingResponse) -> Option<String> {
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

fn is_request_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The guard's stream ends once agentgateway's does, with the call recorded.
async fn close(tx: Tx, mut out: Out) {
    drop(tx);
    while next(&mut out).await.is_some() {}
}

/// One whole call: `request`, then `answer` with `status` and `content_type`.
async fn whole_call(
    w: &World,
    era: &str,
    request: &Value,
    (status, content_type, answer): (u16, &str, &[u8]),
) {
    let (tx, mut out) = post(w, &key_auth(w), era, request).await;
    tx.send(response_headers(status, &[("content-type", content_type)]))
        .await
        .unwrap();
    next(&mut out).await.unwrap();
    tx.send(response_chunk(answer, true)).await.unwrap();
    close(tx, out).await;
}

fn outcome(row: &CallRow) -> (&str, Option<&str>) {
    (&row.outcome, row.error_type.as_deref())
}

fn statuses(row: &CallRow) -> (Option<i16>, Option<i16>) {
    (row.client_status, row.upstream_status)
}

/// Who called what, with which key, and how it went; and nothing of what was
/// asked or answered.
#[tokio::test]
async fn a_tool_call_is_recorded_once_with_who_and_what_and_no_words() {
    let w = world().await;
    let (tx, mut out) = open(
        &w,
        request_headers(
            "POST",
            &key_auth(&w),
            &[
                ("mcp-protocol-version", OLD),
                ("x-sekisho-tool", "codex"),
                ("user-agent", "codex_cli_rs/0.145.0"),
                (
                    "traceparent",
                    "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
                ),
            ],
        ),
    )
    .await;
    let id = request_id_of(&next(&mut out).await.unwrap()).expect("an ID");
    assert!(is_request_id(&id), "{id}");
    let mut request = call(json!("zq-id"), "open_do_it");
    request["params"]["arguments"] = json!({ "zq-key": "zq-argument" });
    tx.send(request_body(request.to_string().as_bytes()))
        .await
        .unwrap();
    next(&mut out).await.unwrap();
    tx.send(response_headers(
        200,
        &[("content-type", "text/event-stream")],
    ))
    .await
    .unwrap();
    next(&mut out).await.unwrap();
    let result = json!({ "jsonrpc": "2.0", "id": "zq-id",
                         "result": { "content": [{ "type": "text", "text": "zq-result" }] } });
    tx.send(response_chunk(&sse(&result), false)).await.unwrap();
    next(&mut out).await.unwrap();
    // Written when the stream ends, and not before.
    assert!(calls(&w).await.is_empty());
    tx.send(response_chunk(b"", true)).await.unwrap();
    close(tx, out).await;

    let row = only_call(&w).await;
    assert_eq!(row.kind, "mcp");
    assert_eq!(row.request_id.as_deref(), Some(id.as_str()));
    assert_eq!(row.parent_request_id, None);
    assert_eq!(
        row.trace_id.as_deref(),
        Some("4bf92f3577b34da6a3ce929d0e0e4736")
    );
    assert_eq!(row.actor_id, Some(w.alice));
    assert_eq!(row.credential_id.as_deref(), Some(w.key.as_str()));
    assert_eq!(row.environment_name, "data-team");
    assert_eq!(row.target_kind.as_deref(), Some("mcp_server"));
    assert_eq!(row.target_name.as_deref(), Some("open"));
    assert!(row.target_id.is_some());
    assert_eq!(row.mcp_method.as_deref(), Some("tools/call"));
    assert_eq!(row.mcp_tool.as_deref(), Some("do_it"));
    assert_eq!(row.tool_name.as_deref(), Some("codex"));
    assert_eq!(statuses(&row), (Some(200), Some(200)));
    assert_eq!(outcome(&row), ("success", None));
    assert!(row.duration_ms.is_some());
    // A person's call takes no grant.
    assert_eq!((row.grant_id, &row.definition_sha256), (None, &None));
    assert!(!row.text.contains("zq-"), "{}", row.text);
}

/// D262: the client reads a tool error in a 200; the record says what the
/// server said.
#[tokio::test]
async fn a_servers_401_inside_a_200_is_recorded_as_the_servers() {
    for era in [OLD, NEW] {
        let w = world().await;
        let reply = refused_with(
            &w,
            &key_auth(&w),
            era,
            &call(json!(1), "open_do"),
            401,
            &[("www-authenticate", UPSTREAM_CHALLENGE)],
        )
        .await;
        assert_eq!(reply.status, 200);
        let row = only_call(&w).await;
        assert_eq!(statuses(&row), (Some(200), Some(401)), "{era}");
        assert_eq!(outcome(&row), ("failure", Some("401")), "{era}");
        // The words in the 200 are Sekisho's, not the tool's result.
        assert!(!row.tool_error);
    }
}

#[tokio::test]
async fn a_tool_error_is_tool_error() {
    let failed = tool_error(json!(1), "zq-result", OLD);
    for (content_type, body) in [
        ("application/json", failed.to_string().into_bytes()),
        ("text/event-stream", sse(&failed)),
    ] {
        let w = world().await;
        let request = call(json!(1), "open_do");
        whole_call(&w, OLD, &request, (200, content_type, &body)).await;
        let row = only_call(&w).await;
        assert_eq!(statuses(&row), (Some(200), Some(200)), "{content_type}");
        assert!(row.tool_error, "{content_type}");
        assert_eq!(outcome(&row), ("failure", Some("tool_error")));
        assert!(!row.text.contains("zq-"), "{}", row.text);
    }
}

/// The JSON-RPC error's code says more than the HTTP status it came with.
#[tokio::test]
async fn a_jsonrpc_error_wins() {
    let error = |code: i64| json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": code, "message": "zq-words" } });
    for (status, content_type, body, code) in [
        (
            200,
            "application/json",
            error(-32050).to_string().into_bytes(),
            -32050,
        ),
        (200, "text/event-stream", sse(&error(-32603)), -32603),
        (
            400,
            "application/json",
            error(-32602).to_string().into_bytes(),
            -32602,
        ),
    ] {
        let w = world().await;
        let request = call(json!(1), "open_do");
        whole_call(&w, NEW, &request, (status, content_type, &body)).await;
        let row = only_call(&w).await;
        let status = i16::try_from(status).unwrap();
        assert_eq!(statuses(&row), (Some(status), Some(status)));
        assert_eq!(row.jsonrpc_code, Some(code));
        assert_eq!(
            outcome(&row),
            ("failure", Some(code.to_string().as_str())),
            "{status} {content_type}"
        );
        assert!(!row.text.contains("zq-"), "{}", row.text);
    }
}

/// An error the way the gateway writes one for the call `id`.
fn gateways_error(id: i64, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Where the server's stream breaks off, or asks the client for something the
/// newer protocol doesn't allow, agentgateway ends the answer with an error of
/// its own. The server's 200 did come, but not its answer.
#[tokio::test]
async fn the_gateways_error_in_a_broken_stream_is_not_the_servers() {
    for (era, message) in [
        (OLD, "upstream stream failed"),
        (NEW, "upstream stream failed"),
        (
            NEW,
            "gateway cannot route direct server-to-client requests; return an input_required \
             result instead",
        ),
    ] {
        let w = world().await;
        let mut body = sse(
            &json!({ "jsonrpc": "2.0", "method": "notifications/progress",
                                    "params": { "progressToken": 1, "progress": 1 } }),
        );
        body.extend(sse(&gateways_error(1, -32603, message)));
        let request = call(json!(1), "open_do");
        whole_call(&w, era, &request, (200, "text/event-stream", &body)).await;
        let row = only_call(&w).await;
        assert_eq!(outcome(&row), ("unknown", None), "{era} {message}");
        assert_eq!(row.jsonrpc_code, None, "{era} {message}");
        assert_eq!(statuses(&row), (Some(200), Some(200)), "{era} {message}");
    }
}

/// The gateway got no answer from the server, which may have had the call by
/// then: nobody can say how it went, and the 500 is the gateway's.
#[tokio::test]
async fn a_call_the_gateway_got_no_answer_to_is_unknown() {
    for era in [OLD, NEW] {
        let w = world().await;
        let body = gateways_error(1, -32603, "failed to send message").to_string();
        let request = call(json!(1), "open_do");
        whole_call(
            &w,
            era,
            &request,
            (500, "application/json", body.as_bytes()),
        )
        .await;
        let row = only_call(&w).await;
        assert_eq!(outcome(&row), ("unknown", None), "{era}");
        assert_eq!(row.jsonrpc_code, None, "{era}");
        assert_eq!(statuses(&row), (Some(500), None), "{era}");
    }
}

/// The same code in a server's own words, or the gateway's words where the
/// gateway doesn't write them, is the server's answer.
#[tokio::test]
async fn a_servers_own_internal_error_stays_the_servers() {
    for (status, code, message) in [
        (200, -32603, "the database is down"),
        (500, -32603, "the database is down"),
        (200, -32603, "failed to send message"),
        (200, -32000, "upstream stream failed"),
        (500, -32603, "upstream stream failed"),
        (503, -32603, "failed to send message"),
    ] {
        let w = world().await;
        let body = gateways_error(1, code, message).to_string();
        let request = call(json!(1), "open_do");
        whole_call(
            &w,
            OLD,
            &request,
            (status, "application/json", body.as_bytes()),
        )
        .await;
        let row = only_call(&w).await;
        let what = format!("{status} {code} {message}");
        assert_eq!(
            outcome(&row),
            ("failure", Some(&*code.to_string())),
            "{what}"
        );
        assert_eq!(row.jsonrpc_code, Some(code), "{what}");
        let status = i16::try_from(status).unwrap();
        assert_eq!(statuses(&row), (Some(status), Some(status)), "{what}");
    }
}

/// No server gets a call that the gateway has no token for: the status is the
/// gateway's, known by its exact words' length and bare content type.
#[tokio::test]
async fn a_failed_exchange_records_no_server_status() {
    for (status, words) in [
        (400, "invalid request"),
        (500, "backend authentication failed"),
        (502, "backend authentication failed"),
    ] {
        let w = world_with(ServerSignIn::Oauth).await;
        let reply = refused_with(
            &w,
            &key_auth(&w),
            OLD,
            &call(json!(1), "open_do"),
            status,
            &[
                ("content-type", "text/plain"),
                ("content-length", &words.len().to_string()),
            ],
        )
        .await;
        assert_eq!(reply.status, 200, "{status}");
        let row = only_call(&w).await;
        assert_eq!(statuses(&row), (Some(200), None), "{status}");
        assert_eq!(
            outcome(&row),
            ("failure", Some(&*status.to_string())),
            "{status}"
        );
    }
}

/// A server's own plain text, which the client is answered the same for, keeps
/// its status wherever it can be told from the gateway's.
#[tokio::test]
async fn a_servers_own_plain_text_error_keeps_its_status() {
    let words = "backend authentication failed".len();
    for (sign_in, content_type, length) in [
        // Not the gateway's length, or no length.
        (ServerSignIn::Oauth, "text/plain", Some(words + 1)),
        (ServerSignIn::Oauth, "text/plain", None),
        // The gateway names no charset.
        (
            ServerSignIn::Oauth,
            "text/plain; charset=utf-8",
            Some(words),
        ),
        // The gateway asks for no token for this server.
        (ServerSignIn::None, "text/plain", Some(words)),
    ] {
        let what = format!("{sign_in:?} {content_type} {length:?}");
        let w = world_with(sign_in).await;
        let length = length.map(|length| length.to_string());
        let mut headers = vec![("content-type", content_type)];
        if let Some(length) = &length {
            headers.push(("content-length", length.as_str()));
        }
        let request = call(json!(1), "open_do");
        refused_with(&w, &key_auth(&w), OLD, &request, 500, &headers).await;
        let row = only_call(&w).await;
        assert_eq!(statuses(&row), (Some(200), Some(500)), "{what}");
        assert_eq!(outcome(&row), ("failure", Some("500")), "{what}");
    }
}

/// The gateway's own `session not found`, which no server was asked for.
#[tokio::test]
async fn a_session_the_gateway_lost_records_no_server_status() {
    let w = world().await;
    for (length, upstream) in [("17", None), ("18", Some(404))] {
        let (tx, mut out) = post(&w, &key_auth(&w), OLD, &call(json!(1), "open_do")).await;
        let headers = [("content-type", "text/plain"), ("content-length", length)];
        tx.send(response_headers(404, &headers)).await.unwrap();
        next(&mut out).await.unwrap();
        close(tx, out).await;
        let rows = calls(&w).await;
        let row = rows.last().unwrap();
        assert_eq!(statuses(row), (Some(404), upstream));
        assert_eq!(outcome(row), ("failure", Some("404")));
    }
}

/// An error is never a success, however badly it is written.
#[tokio::test]
async fn an_error_without_a_numeric_code_is_no_success() {
    for error in [
        json!({ "message": "zq-words" }),
        json!({ "code": "zq-code", "message": "zq-words" }),
        json!({}),
        json!("zq-words"),
    ] {
        for (status, kind) in [(200, "_OTHER"), (500, "500")] {
            let w = world().await;
            let body = json!({ "jsonrpc": "2.0", "id": 1, "error": error, "result": {} });
            let body = body.to_string();
            let request = call(json!(1), "open_do");
            whole_call(
                &w,
                OLD,
                &request,
                (status, "application/json", body.as_bytes()),
            )
            .await;
            let row = only_call(&w).await;
            assert_eq!(outcome(&row), ("failure", Some(kind)), "{status} {error}");
            assert_eq!(row.jsonrpc_code, None);
            assert!(!row.text.contains("zq-"), "{}", row.text);
        }
    }
    // Some servers write a null beside a result.
    let w = world().await;
    let body = json!({ "jsonrpc": "2.0", "id": 1, "error": null, "result": {} }).to_string();
    let request = call(json!(1), "open_do");
    whole_call(
        &w,
        OLD,
        &request,
        (200, "application/json", body.as_bytes()),
    )
    .await;
    assert_eq!(outcome(&only_call(&w).await), ("success", None));
}

/// D373: a call that was cut off is `unknown`, whatever the client had been
/// told by then. In both protocols the client leaving ends the stream.
#[tokio::test]
async fn a_tool_call_without_a_complete_answer_is_unknown_whatever_its_status() {
    let w = world().await;
    let events = [("content-type", "text/event-stream")];
    let progress = json!({ "jsonrpc": "2.0", "method": "notifications/progress",
                           "params": { "progressToken": 1, "progress": 1 } });
    // An answer to something else says nothing of this call.
    let other = json!({ "jsonrpc": "2.0", "id": 2, "result": {} });
    for era in [OLD, NEW] {
        let request = call(json!(1), "open_do");
        // Before the server says anything.
        let (tx, out) = post(&w, &key_auth(&w), era, &request).await;
        close(tx, out).await;
        // After it says 200.
        let (tx, mut out) = post(&w, &key_auth(&w), era, &request).await;
        tx.send(response_headers(200, &events)).await.unwrap();
        next(&mut out).await.unwrap();
        close(tx, out).await;
        // After events that aren't the call's answer.
        let (tx, mut out) = post(&w, &key_auth(&w), era, &request).await;
        tx.send(response_headers(200, &events)).await.unwrap();
        next(&mut out).await.unwrap();
        for message in [&progress, &other] {
            tx.send(response_chunk(&sse(message), false)).await.unwrap();
            next(&mut out).await.unwrap();
        }
        // The start of the answer is not the answer.
        let half = &sse(&json!({ "jsonrpc": "2.0", "id": 1, "result": {} }))[..40];
        tx.send(response_chunk(half, false)).await.unwrap();
        next(&mut out).await.unwrap();
        close(tx, out).await;
        // The client may also stop reading: the guard's side is dropped.
        let (tx, mut out) = post(&w, &key_auth(&w), era, &request).await;
        tx.send(response_headers(200, &events)).await.unwrap();
        next(&mut out).await.unwrap();
        drop(out);
        drop(tx);
    }
    // The last of each has no end to wait for here.
    let started = Instant::now();
    let rows = loop {
        let rows = calls(&w).await;
        if rows.len() == 8 || started.elapsed() > Duration::from_secs(5) {
            break rows;
        }
        sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(rows.len(), 8, "{rows:?}");
    for row in &rows {
        assert_eq!(outcome(row), ("unknown", None), "{row:?}");
    }
    let count = |told| rows.iter().filter(|r| statuses(r) == told).count();
    assert_eq!(count((None, None)), 2);
    assert_eq!(count((Some(200), Some(200))), 6);
}

/// A call Sekisho cuts got no complete answer either; what the client was
/// told is Sekisho's.
#[tokio::test]
async fn a_tool_call_sekisho_cuts_is_unknown() {
    let w = world().await;
    let (tx, mut out) = post(&w, &key_auth(&w), OLD, &call(json!(1), "quar_do")).await;
    quarantine(&w, "quar").await;
    assert_eq!(ended(&mut out).await.status, 403);
    close(tx, out).await;
    let row = only_call(&w).await;
    assert_eq!(statuses(&row), (Some(403), None));
    assert_eq!(outcome(&row), ("unknown", None));
    assert_eq!(row.target_name.as_deref(), Some("quar"));
    // The refusal is under the same ID.
    let refused = sekisho_testkit::audit::rows_but_changes(w.store.pool()).await;
    assert_eq!(refused[0].request_id, row.request_id);

    // A result Sekisho didn't pass on: it asked for a URL to be opened.
    let w = world().await;
    let request = call(json!(1), "open_do");
    let body = sse(&url_request());
    whole_call(&w, NEW, &request, (200, "text/event-stream", &body)).await;
    let row = only_call(&w).await;
    assert_eq!(statuses(&row), (Some(200), Some(200)));
    assert_eq!(outcome(&row), ("unknown", None));
}

/// Only a `tools/call` is a tool call.
#[tokio::test]
async fn nothing_but_a_tool_call_leaves_a_call_record() {
    let w = world().await;
    let answer = json!({ "jsonrpc": "2.0", "id": 1, "result": {} }).to_string();
    for (method, params) in [
        ("initialize", json!({})),
        ("tools/list", json!({})),
        ("ping", json!({})),
        ("prompts/get", json!({ "name": "open_do" })),
        ("tasks/get", json!({ "taskId": "open+1" })),
    ] {
        let request = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        whole_call(
            &w,
            OLD,
            &request,
            (200, "application/json", answer.as_bytes()),
        )
        .await;
    }
    let (tx, out) = idle_stream(&w, &key_auth(&w)).await;
    close(tx, out).await;
    assert!(calls(&w).await.is_empty());
}

/// The client's own words for a request's ID are never read, in any form.
#[tokio::test]
async fn a_clients_own_request_id_is_never_used() {
    let w = world().await;
    let forged = "f".repeat(32);
    let mut seen = Vec::new();
    for _ in 0..2 {
        let (tx, mut out) = open(
            &w,
            request_headers(
                "POST",
                &key_auth(&w),
                &[
                    ("mcp-protocol-version", NEW),
                    ("x-sekisho-request", &forged),
                    ("x-request-id", &forged),
                ],
            ),
        )
        .await;
        let id = request_id_of(&next(&mut out).await.unwrap()).expect("an ID");
        tx.send(request_body(
            call(json!(1), "open_do").to_string().as_bytes(),
        ))
        .await
        .unwrap();
        next(&mut out).await.unwrap();
        close(tx, out).await;
        seen.push(id);
    }
    assert_ne!(seen[0], seen[1]);
    let rows = calls(&w).await;
    let recorded: Vec<_> = rows.iter().filter_map(|r| r.request_id.clone()).collect();
    assert_eq!(recorded.len(), 2);
    for id in &seen {
        assert!(is_request_id(id) && *id != forged);
        assert!(recorded.contains(id));
    }
    for row in &rows {
        assert!(!row.text.contains(&forged), "{}", row.text);
    }
}

/// A name that is no server of the environment's is the client's own word,
/// and is left out of the record.
#[tokio::test]
async fn a_call_to_no_server_names_none() {
    let w = world().await;
    let error = json!({ "jsonrpc": "2.0", "id": 1,
                        "error": { "code": -32602, "message": "unknown resource" } })
    .to_string();
    for name in ["zqserver_zqtool", "zqnosep"] {
        whole_call(
            &w,
            NEW,
            &call(json!(1), name),
            (400, "application/json", error.as_bytes()),
        )
        .await;
    }
    let rows = calls(&w).await;
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert_eq!(row.target_kind.as_deref(), Some("mcp_server"));
        assert_eq!((&row.target_id, &row.target_name), (&None, &None));
        assert_eq!(row.mcp_tool, None);
        // The gateway's answer, not a server's.
        assert_eq!(statuses(row), (Some(400), None));
        assert_eq!(outcome(row), ("failure", Some("-32602")));
        // Whole words: the record's random key ID can hold a "zq" of its own.
        for word in ["zqserver", "zqtool", "zqnosep"] {
            assert!(!row.text.contains(word), "{}", row.text);
        }
    }
    // Nor is it a refusal: nothing Sekisho has was asked for.
    assert_eq!(reasons(&w).await, []);
}

/// D359: the gateway's own rules refuse a tool the key leaves out, and the
/// guard is where that is seen.
#[tokio::test]
async fn a_tool_a_key_leaves_out_is_recorded_as_refused() {
    let w = world().await;
    let open_server = EntryKey {
        source: SourceName::parse("tools").unwrap(),
        kind: EntryKind::McpServer,
        name: EntryName::parse("open").unwrap(),
    };
    let (limited, token) = w
        .store
        .create_key_limited(
            &env(),
            w.alice,
            "narrow",
            Some(OffsetDateTime::now_utc() + time::Duration::days(1)),
            false,
            &sekisho_store::LimitsSpec {
                tools: Some(vec![(open_server, vec!["fine".to_owned()])]),
                ..Default::default()
            },
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.cache.reload(&w.store).await.unwrap();
    let auth = format!("Bearer {token}");
    let error = |code: i64| {
        json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": code, "message": "no" } }).to_string()
    };
    // As the gateway answers each protocol.
    for (era, status, code) in [(NEW, 400, -32602), (OLD, 500, -32603)] {
        let (tx, mut out) = post(&w, &auth, era, &call(json!(1), "open_zqtool")).await;
        tx.send(response_headers(
            status,
            &[("content-type", "application/json")],
        ))
        .await
        .unwrap();
        next(&mut out).await.unwrap();
        tx.send(response_chunk(error(code).as_bytes(), true))
            .await
            .unwrap();
        close(tx, out).await;
    }
    let refused = |rows: Vec<sekisho_testkit::audit::AuditRow>| {
        rows.into_iter()
            .filter(|r| r.event == "access.refused")
            .collect::<Vec<_>>()
    };
    w.audit.flush().await;
    let refusals = refused(sekisho_testkit::audit::rows_but_changes(w.store.pool()).await);
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    assert_eq!(refusals[0].count, 2);
    assert_eq!(refusals[0].reason.as_deref(), Some("tool_not_granted"));
    assert_eq!(
        refusals[0].credential_id.as_deref(),
        Some(limited.id.as_str())
    );
    assert_eq!(refusals[0].route.as_deref(), Some("mcp"));
    let rows = calls(&w).await;
    assert_eq!(rows.len(), 2);
    for row in &rows {
        // No server said this.
        assert_eq!(row.upstream_status, None);
        assert_eq!(row.outcome, "failure");
        assert_eq!(row.target_name.as_deref(), Some("open"));
    }
    assert!(rows.iter().any(|r| r.request_id == refusals[0].request_id));

    // A tool the key may use that fails the same way is the server's failure.
    let (tx, mut out) = post(&w, &auth, NEW, &call(json!(1), "open_fine")).await;
    tx.send(response_headers(
        400,
        &[("content-type", "application/json")],
    ))
    .await
    .unwrap();
    next(&mut out).await.unwrap();
    close(tx, out).await;
    w.audit.flush().await;
    let refusals = refused(sekisho_testkit::audit::rows_but_changes(w.store.pool()).await);
    assert_eq!(refusals.iter().map(|r| r.count).sum::<i32>(), 2);
    let rows = calls(&w).await;
    let served = rows
        .iter()
        .find(|r| r.mcp_tool.as_deref() == Some("fine"))
        .unwrap();
    assert_eq!(served.upstream_status, Some(400));
}

/// D365: an agent's row says why the agent reached the tool: the grant it
/// holds and the definition approved, or the read-only definition alone.
#[tokio::test]
async fn an_agents_tool_call_names_its_grant_and_the_tools_definition() {
    use sekisho_core::agents::{AgentLevel, Subject};
    use sekisho_core::names::{AgentName, GroupName};

    let w = world().await;
    let admin = w.alice;
    let name = AgentName::parse("report-bot").unwrap();
    let bot = w
        .store
        .create_agent(&name, "", admin, &AuditContext::system())
        .await
        .unwrap();
    let bots = GroupName::parse("bots").unwrap();
    w.store
        .create_group(&bots, &AuditContext::system())
        .await
        .unwrap();
    w.store
        .add_member(&bots, &bot.id, &AuditContext::system())
        .await
        .unwrap();
    w.store
        .grant_access(
            &name,
            AgentLevel::Run,
            &Subject::User(w.alice),
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let mut spec = w.store.get_environment(&env()).await.unwrap().spec;
    spec.access_groups.push("bots".into());
    w.store
        .upsert_environment(spec, admin, &AuditContext::system())
        .await
        .unwrap();

    let open_server = EntryKey {
        source: SourceName::parse("tools").unwrap(),
        kind: EntryKind::McpServer,
        name: EntryName::parse("open").unwrap(),
    };
    let entry: Uuid = sqlx::query_scalar("select id from catalog_entries where name = 'open'")
        .fetch_one(w.store.pool())
        .await
        .unwrap();
    let now = OffsetDateTime::now_utc();
    let tool = |name: &str, read_only: bool| {
        sekisho_store::ToolDef::from_json(&json!({
            "name": name, "inputSchema": { "type": "object" },
            "annotations": { "readOnlyHint": read_only },
        }))
        .unwrap()
    };
    w.store
        .record_probe(
            entry,
            "https://mcp.example.com/open",
            &[tool("look", true), tool("wipe", false)],
            now,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.store
        .request_grants(
            &name,
            &open_server,
            &["wipe".to_owned()],
            w.alice,
            now,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.store
        .approve_grant(
            &name,
            &open_server,
            "wipe",
            admin,
            true,
            now,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (key, token) = w
        .store
        .create_agent_key(
            &name,
            &env(),
            w.alice,
            "nightly",
            now + time::Duration::days(1),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.cache.reload(&w.store).await.unwrap();

    let auth = format!("Bearer {token}");
    for tool in ["wipe", "look"] {
        let (tx, mut out) = post(&w, &auth, NEW, &call(json!(1), &format!("open_{tool}"))).await;
        tx.send(response_headers(
            200,
            &[("content-type", "application/json")],
        ))
        .await
        .unwrap();
        next(&mut out).await.unwrap();
        let answer = json!({ "jsonrpc": "2.0", "id": 1, "result": { "content": [] } });
        tx.send(response_chunk(answer.to_string().as_bytes(), true))
            .await
            .unwrap();
        close(tx, out).await;
    }
    let digest = async |tool: &str| -> Vec<u8> {
        sqlx::query_scalar("select digest from mcp_tools where entry_id = $1 and tool = $2")
            .bind(entry)
            .bind(tool)
            .fetch_one(w.store.pool())
            .await
            .unwrap()
    };
    let grant: Uuid = sqlx::query_scalar("select id from agent_tool_grants")
        .fetch_one(w.store.pool())
        .await
        .unwrap();
    let rows = calls(&w).await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    for (row, (tool, granted)) in rows.iter().zip([("wipe", Some(grant)), ("look", None)]) {
        assert_eq!(row.mcp_tool.as_deref(), Some(tool));
        assert_eq!(
            (row.actor_kind.as_str(), row.actor_id),
            ("agent", Some(bot.id))
        );
        assert_eq!(row.credential_id.as_deref(), Some(key.id.as_str()));
        assert_eq!(row.grant_id, granted, "{tool}");
        assert_eq!(row.definition_sha256, Some(digest(tool).await), "{tool}");
        assert_eq!(row.outcome, "success");
    }
}
