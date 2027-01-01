use std::sync::{Arc, Mutex};
use std::time::Duration;

use prost_types::value::Kind;
use sekisho_core::audit::AuditContext;
use sekisho_core::keys::{EnvKeyId, hash_secret};
use sekisho_core::names::EnvName;
use sekisho_core::pricing::PromptTokens;
use sekisho_core::secret_box::SecretBox;
use sekisho_core::subject_token::SubjectKey;
use sekisho_hooks::cache::AuthCache;
use sekisho_hooks::drain::Drain;
use sekisho_hooks::extproc::StreamGuard;
use sekisho_hooks::mcp_guard::{Caller, McpGuard, ToolMessage, UpstreamRefusals};
use sekisho_hooks::ratelimit::Charger;
use sekisho_hooks::tally::{ProviderUsage, Tallies, Tally};
use sekisho_hooks::tokens::count_text;
use sekisho_proto::common::HeaderValue;
use sekisho_proto::ext_proc::body_mutation::Mutation;
use sekisho_proto::ext_proc::external_processor_client::ExternalProcessorClient;
use sekisho_proto::ext_proc::external_processor_server::ExternalProcessorServer;
use sekisho_proto::ext_proc::processing_request::Request;
use sekisho_proto::ext_proc::processing_response::Response;
use sekisho_proto::ext_proc::{
    HeaderMap, HttpBody, HttpHeaders, HttpTrailers, ProcessingRequest, ProcessingResponse,
};
use sekisho_store::EnvironmentSpec;
use sekisho_testkit::TestStore;
use sekisho_testkit::people::session_token;
use time::OffsetDateTime;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, timeout};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::ReceiverStream;
use tonic::Streaming;
use tonic::transport::Channel;
use uuid::Uuid;

const ISSUER: &str = "https://sekisho.test";

/// These tests don't reach a server, so nothing is refused.
struct NoRefusals;

#[tonic::async_trait]
impl UpstreamRefusals for NoRefusals {
    async fn refused(
        &self,
        _: &Caller,
        _: &sekisho_core::names::EnvName,
        _: &str,
        _: u16,
        _: Option<&str>,
    ) -> ToolMessage {
        unreachable!("no server answers here")
    }

    async fn url_elicitation(
        &self,
        _: &Caller,
        _: &sekisho_core::names::EnvName,
        _: &str,
    ) -> ToolMessage {
        unreachable!("no server answers here")
    }
}

struct Rig {
    client: ExternalProcessorClient<Channel>,
    store: TestStore,
    secret_box: SecretBox,
    cache: Arc<AuthCache>,
    /// The owner of `token`.
    alice: Uuid,
    /// Moves the guard's clock.
    now: Arc<Mutex<OffsetDateTime>>,
    token: String,
    key: EnvKeyId,
    /// What the guard tallied for each request.
    tallies: Tallies,
    /// The guard's streams, for a shutdown.
    drain: Drain,
    audit: sekisho_store::audit::AuditWriter,
}

async fn rig() -> Rig {
    let (store, secret_box) = sekisho_testkit::store().await;
    let spec = EnvironmentSpec {
        description: String::new(),
        notice: String::new(),
        access_groups: vec!["github/eng".into()],
        models: Vec::new(),
        owner: None,
        ..EnvironmentSpec::new(EnvName::parse("data-team").unwrap())
    };
    let env = store
        .upsert_environment(
            spec,
            sekisho_testkit::people::person(&store, "admin@example.com", &["eng"]).await,
            &AuditContext::system(),
        )
        .await
        .unwrap()
        .spec
        .name;
    let expires = OffsetDateTime::now_utc() + time::Duration::days(1);
    let (key, token) = store
        .create_key(
            &env,
            sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await,
            "ci",
            Some(expires),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    cache.spawn_refresh(store.clone());
    let now = Arc::new(Mutex::new(OffsetDateTime::now_utc()));
    let clock_now = Arc::clone(&now);
    let tallies = Tallies::new();
    let drain = Drain::new();
    let audit = sekisho_store::audit::AuditWriter::start(store.clone(), 1_000).0;
    let guard = StreamGuard {
        cache: Arc::clone(&cache),
        store: store.clone(),
        audit: audit.clone(),
        clock: Arc::new(move || *clock_now.lock().unwrap()),
        charger: Charger::new(
            Arc::clone(&cache),
            store.clone(),
            Arc::new(OffsetDateTime::now_utc),
            hash_secret("unused"),
            tallies.clone(),
            Drain::new(),
        ),
        drain: drain.clone(),
        mcp: McpGuard {
            subject_key: SubjectKey::new([9; 32]),
            refusals: Arc::new(NoRefusals),
        },
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(ExternalProcessorServer::new(guard))
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener)),
    );
    let client = ExternalProcessorClient::connect(format!("http://{addr}"))
        .await
        .unwrap();
    Rig {
        client,
        store,
        secret_box,
        cache,
        alice: key.owner,
        now,
        token,
        key: key.id,
        tallies,
        drain,
        audit,
    }
}

/// The same signed-in person's token, bound to `aud` instead.
async fn bound_to(rig: &Rig, token: &str, aud: &str) -> String {
    sekisho_testkit::people::rebound(&rig.store, &rig.secret_box, token, aud).await
}

/// Request headers as agentgateway sends them: ordinary headers as raw bytes.
fn request_headers(authorization: Option<&str>, raw: bool) -> ProcessingRequest {
    let mut headers = vec![HeaderValue {
        key: ":path".into(),
        value: "/env/data-team/openai/v1/chat/completions".into(),
        raw_value: vec![],
    }];
    if let Some(value) = authorization {
        headers.push(if raw {
            HeaderValue {
                key: "authorization".into(),
                value: String::new(),
                raw_value: value.as_bytes().to_vec(),
            }
        } else {
            HeaderValue {
                key: "authorization".into(),
                value: value.into(),
                raw_value: vec![],
            }
        });
    }
    message(Request::RequestHeaders(HttpHeaders {
        headers: Some(HeaderMap { headers }),
        end_of_stream: true,
    }))
}

fn message(request: Request) -> ProcessingRequest {
    ProcessingRequest {
        request: Some(request),
        ..Default::default()
    }
}

type Tx = mpsc::Sender<ProcessingRequest>;

/// Opens a processing stream and sends the request headers.
async fn open_stream(
    rig: &Rig,
    authorization: Option<&str>,
    raw: bool,
) -> (Tx, Streaming<ProcessingResponse>) {
    let (tx, rx) = mpsc::channel(8);
    tx.send(request_headers(authorization, raw)).await.unwrap();
    let out = rig
        .client
        .clone()
        .process(ReceiverStream::new(rx))
        .await
        .unwrap()
        .into_inner();
    (tx, out)
}

/// Response headers with the answer's status, as agentgateway sends them.
async fn send_response_status(tx: &Tx, status: &str) {
    tx.send(message(Request::ResponseHeaders(HttpHeaders {
        headers: Some(HeaderMap {
            headers: vec![HeaderValue {
                key: ":status".into(),
                value: String::new(),
                raw_value: status.as_bytes().to_vec(),
            }],
        }),
        end_of_stream: false,
    })))
    .await
    .unwrap();
}

/// An OpenAI chat chunk carrying `text`.
fn openai_chunk(text: &str) -> Vec<u8> {
    format!("data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{text}\"}}}}]}}\n\n")
        .into_bytes()
}

/// The request ID the guard put in its answer to the request headers.
fn request_id(answer: &ProcessingResponse) -> String {
    assert!(
        matches!(answer.response, Some(Response::RequestHeaders(_))),
        "not the request-headers answer: {answer:?}"
    );
    let metadata = answer.dynamic_metadata.as_ref().expect("dynamic metadata");
    match &metadata.fields["sekisho_request"].kind {
        Some(Kind::StringValue(id)) => id.clone(),
        other => panic!("sekisho_request is not a string: {other:?}"),
    }
}

async fn send_body_chunk(tx: &Tx, chunk: &[u8]) {
    tx.send(message(Request::ResponseBody(HttpBody {
        body: chunk.to_vec(),
        end_of_stream: false,
    })))
    .await
    .unwrap();
}

async fn next(out: &mut Streaming<ProcessingResponse>) -> Option<ProcessingResponse> {
    timeout(Duration::from_secs(2), out.next())
        .await
        .expect("an answer within 2 s")
        .map(|r| r.unwrap())
}

trait Answer {
    fn body(&self) -> Vec<u8>;
    fn immediate_status(&self) -> i32;
    fn immediate_body(&self) -> serde_json::Value;
}

impl Answer for ProcessingResponse {
    /// The echoed chunk of a streamed response-body mutation.
    fn body(&self) -> Vec<u8> {
        let Some(Response::ResponseBody(body)) = &self.response else {
            panic!("not a body answer: {self:?}")
        };
        match body
            .response
            .as_ref()
            .and_then(|c| c.body_mutation.as_ref())
            .and_then(|m| m.mutation.as_ref())
        {
            Some(Mutation::StreamedResponse(streamed)) => streamed.body.clone(),
            other => panic!("not a streamed_response mutation: {other:?}"),
        }
    }

    fn immediate_status(&self) -> i32 {
        let Some(Response::ImmediateResponse(immediate)) = &self.response else {
            panic!("not immediate: {self:?}")
        };
        immediate.status.as_ref().unwrap().code
    }

    fn immediate_body(&self) -> serde_json::Value {
        let Some(Response::ImmediateResponse(immediate)) = &self.response else {
            panic!("not immediate: {self:?}")
        };
        serde_json::from_str(&immediate.body).unwrap()
    }
}

async fn wait_cache(rig: &Rig, what: &str, done: impl Fn(&AuthCache) -> bool) {
    let start = Instant::now();
    while !done(&rig.cache) {
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "{what} not cached within 1 s"
        );
        sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn stream_cut_after_revocation() {
    let rig = rig().await;
    let token = format!("Bearer {}", rig.token);
    let (tx, mut out) = open_stream(&rig, Some(&token), true).await;
    assert!(matches!(
        next(&mut out).await.unwrap().response,
        Some(Response::RequestHeaders(_))
    ));
    send_body_chunk(&tx, b"data: a\n\n").await;
    assert_eq!(next(&mut out).await.unwrap().body(), b"data: a\n\n");
    rig.store
        .revoke_key(&rig.key, &AuditContext::system())
        .await
        .unwrap();
    wait_cache(&rig, "revocation", |c| c.key(&rig.key).unwrap().revoked).await;
    send_body_chunk(&tx, b"data: b\n\n").await;
    let cut = next(&mut out).await.unwrap();
    assert_eq!(cut.immediate_status(), 403);
    assert_eq!(
        cut.immediate_body(),
        serde_json::json!({ "error": "forbidden", "reason": "revoked" })
    );
    assert!(next(&mut out).await.is_none(), "the guard ends the stream");
}

#[tokio::test]
async fn every_phase_is_answered_and_chunks_are_echoed_in_order() {
    let rig = rig().await;
    let token = format!("Bearer {}", rig.token);
    let (tx, mut out) = open_stream(&rig, Some(&token), false).await; // value instead of raw_value works too
    assert!(matches!(
        next(&mut out).await.unwrap().response,
        Some(Response::RequestHeaders(_))
    ));
    tx.send(message(Request::ResponseHeaders(HttpHeaders {
        headers: None,
        end_of_stream: false,
    })))
    .await
    .unwrap();
    assert!(matches!(
        next(&mut out).await.unwrap().response,
        Some(Response::ResponseHeaders(_))
    ));
    for chunk in [&b"data: 1\n\n"[..], b"data: 2\n\n", b""] {
        send_body_chunk(&tx, chunk).await;
        assert_eq!(next(&mut out).await.unwrap().body(), chunk);
    }
    tx.send(message(Request::ResponseBody(HttpBody {
        body: b"data: [DONE]\n\n".to_vec(),
        end_of_stream: true,
    })))
    .await
    .unwrap();
    let last = next(&mut out).await.unwrap();
    let Some(Response::ResponseBody(body)) = &last.response else {
        panic!()
    };
    let Some(Mutation::StreamedResponse(streamed)) = body
        .response
        .as_ref()
        .unwrap()
        .body_mutation
        .as_ref()
        .unwrap()
        .mutation
        .as_ref()
    else {
        panic!()
    };
    assert!(streamed.end_of_stream);
    assert_eq!(streamed.body, b"data: [DONE]\n\n");
    tx.send(message(Request::ResponseTrailers(HttpTrailers {
        trailers: None,
    })))
    .await
    .unwrap();
    assert!(matches!(
        next(&mut out).await.unwrap().response,
        Some(Response::ResponseTrailers(_))
    ));
    drop(tx);
    assert!(next(&mut out).await.is_none());
}

#[tokio::test]
async fn suspended_and_expired_keys_are_cut_with_their_reason() {
    let rig = rig().await;
    let token = format!("Bearer {}", rig.token);
    let (tx, mut out) = open_stream(&rig, Some(&token), true).await;
    next(&mut out).await.unwrap();
    rig.store
        .set_suspended(&rig.key, true, &AuditContext::system())
        .await
        .unwrap();
    wait_cache(&rig, "suspension", |c| c.key(&rig.key).unwrap().suspended).await;
    send_body_chunk(&tx, b"x").await;
    assert_eq!(
        next(&mut out).await.unwrap().immediate_body()["reason"],
        "suspended"
    );

    rig.store
        .set_suspended(&rig.key, false, &AuditContext::system())
        .await
        .unwrap();
    wait_cache(&rig, "resumption", |c| !c.key(&rig.key).unwrap().suspended).await;
    let (tx, mut out) = open_stream(&rig, Some(&token), true).await;
    next(&mut out).await.unwrap();
    *rig.now.lock().unwrap() = OffsetDateTime::now_utc() + time::Duration::days(2); // past the key's expiry
    send_body_chunk(&tx, b"x").await;
    assert_eq!(
        next(&mut out).await.unwrap().immediate_body()["reason"],
        "expired"
    );
}

#[tokio::test]
async fn unknown_or_missing_keys_are_refused_at_headers() {
    let rig = rig().await;
    let unknown = format!("Bearer sek_aaaaaaaaaaaa_{}", "A".repeat(43));
    let (id, _) = sekisho_core::keys::parse_token(&rig.token).unwrap();
    let wrong_secret = format!("Bearer sek_{id}_{}", "A".repeat(43));
    for authorization in [
        None,
        Some("Bearer garbage"),
        Some(unknown.as_str()),
        Some(wrong_secret.as_str()),
    ] {
        let (_tx, mut out) = open_stream(&rig, authorization, true).await;
        let refused = next(&mut out).await.unwrap();
        assert_eq!(refused.immediate_status(), 403, "{authorization:?}");
        assert_eq!(
            refused.immediate_body()["reason"],
            "unknown_key",
            "{authorization:?}"
        );
        assert!(next(&mut out).await.is_none());
    }
}

#[tokio::test]
async fn requests_get_an_id_in_dynamic_metadata() {
    let rig = rig().await;
    let token = format!("Bearer {}", rig.token);
    let (_tx, mut out) = open_stream(&rig, Some(&token), true).await;
    let id = request_id(&next(&mut out).await.unwrap());
    assert_eq!(id.len(), 32);
    assert!(
        id.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    let (_tx, mut out) = open_stream(&rig, Some(&token), true).await;
    assert_ne!(request_id(&next(&mut out).await.unwrap()), id);
}

#[tokio::test]
async fn answer_text_is_tallied_when_the_stream_ends() {
    let rig = rig().await;
    let token = format!("Bearer {}", rig.token);
    let (tx, mut out) = open_stream(&rig, Some(&token), true).await;
    let id = request_id(&next(&mut out).await.unwrap());
    send_response_status(&tx, "200").await;
    next(&mut out).await.unwrap();
    for text in ["t0 ", "t1 "] {
        send_body_chunk(&tx, &openai_chunk(text)).await;
        assert_eq!(next(&mut out).await.unwrap().body(), openai_chunk(text));
    }
    assert_eq!(
        rig.tallies.wait(&id, Duration::from_millis(100)).await,
        None,
        "not finished while the stream runs"
    );
    drop(tx); // the client ends the stream
    assert_eq!(
        rig.tallies.wait(&id, Duration::from_secs(1)).await,
        Some(Tally {
            status: Some(200),
            answer_o200k: count_text("t0 ") + count_text("t1 "),
            ..Tally::default()
        })
    );
}

#[tokio::test]
async fn a_revoked_stream_is_tallied_too() {
    let rig = rig().await;
    let token = format!("Bearer {}", rig.token);
    let (tx, mut out) = open_stream(&rig, Some(&token), true).await;
    let id = request_id(&next(&mut out).await.unwrap());
    send_response_status(&tx, "200").await;
    next(&mut out).await.unwrap();
    send_body_chunk(&tx, &openai_chunk("relayed")).await;
    next(&mut out).await.unwrap();
    rig.store
        .revoke_key(&rig.key, &AuditContext::system())
        .await
        .unwrap();
    wait_cache(&rig, "revocation", |c| c.key(&rig.key).unwrap().revoked).await;
    send_body_chunk(&tx, &openai_chunk("never relayed")).await;
    assert_eq!(next(&mut out).await.unwrap().immediate_status(), 403);
    // The tally finishes when the guard ends the stream, with the client
    // still connected: only what reached the client is counted.
    assert_eq!(
        rig.tallies.wait(&id, Duration::from_secs(1)).await,
        Some(Tally {
            status: Some(200),
            answer_o200k: count_text("relayed"),
            ..Tally::default()
        })
    );
    drop(tx);
}

#[tokio::test]
async fn the_providers_counts_are_tallied() {
    let rig = rig().await;
    let token = format!("Bearer {}", rig.token);
    let (tx, mut out) = open_stream(&rig, Some(&token), true).await;
    let id = request_id(&next(&mut out).await.unwrap());
    send_response_status(&tx, "200").await;
    next(&mut out).await.unwrap();
    let usage = br#"data: {"choices":[],"usage":{"prompt_tokens":1000,"completion_tokens":2}}

"#;
    for chunk in [&openai_chunk("t0 ")[..], usage] {
        send_body_chunk(&tx, chunk).await;
        next(&mut out).await.unwrap();
    }
    drop(tx);
    assert_eq!(
        rig.tallies.wait(&id, Duration::from_secs(1)).await,
        Some(Tally {
            status: Some(200),
            answer_o200k: count_text("t0 "),
            usage: ProviderUsage {
                prompt: Some(PromptTokens {
                    input: 1000,
                    ..PromptTokens::default()
                }),
                output: Some(2),
                start_output: None,
                finished: true,
            },
        })
    );
}

/// When `sekisho serve` stops (D189), a running stream may finish within
/// the grace; one still running then is ended, as a revocation ends one,
/// without waiting for another chunk, and its tally finishes so its
/// estimate can be charged.
#[tokio::test]
async fn a_stream_still_running_after_the_grace_is_ended() {
    let rig = rig().await;
    let token = format!("Bearer {}", rig.token);
    let (tx, mut out) = open_stream(&rig, Some(&token), true).await;
    let id = request_id(&next(&mut out).await.unwrap());
    send_response_status(&tx, "200").await;
    next(&mut out).await.unwrap();
    let drain = rig.drain.clone();
    let drained = tokio::spawn(async move {
        drain
            .run(Duration::from_millis(500), Duration::from_secs(1))
            .await
    });
    // Within the grace it still relays.
    send_body_chunk(&tx, &openai_chunk("relayed")).await;
    assert_eq!(
        next(&mut out).await.unwrap().body(),
        openai_chunk("relayed")
    );
    let ended = next(&mut out).await.unwrap();
    assert_eq!(ended.immediate_status(), 503);
    assert_eq!(
        ended.immediate_body(),
        serde_json::json!({ "error": "unavailable", "reason": "shutting_down" })
    );
    assert!(next(&mut out).await.is_none(), "the guard ends the stream");
    assert_eq!(
        rig.tallies.wait(&id, Duration::from_secs(1)).await,
        Some(Tally {
            status: Some(200),
            answer_o200k: count_text("relayed"),
            ..Tally::default()
        })
    );
    assert_eq!(drained.await.unwrap().streams_ended, 1);
    drop(tx);
}

/// The drain ends as soon as the last stream does, long before its grace.
#[tokio::test]
async fn the_drain_ends_with_the_last_stream() {
    let rig = rig().await;
    let token = format!("Bearer {}", rig.token);
    let (tx, mut out) = open_stream(&rig, Some(&token), true).await;
    next(&mut out).await.unwrap();
    let started = Instant::now();
    let drain = rig.drain.clone();
    let drained = tokio::spawn(async move {
        drain
            .run(Duration::from_secs(30), Duration::from_secs(1))
            .await
    });
    sleep(Duration::from_millis(100)).await;
    assert!(!drained.is_finished(), "waits while a stream runs");
    drop(tx); // the stream finishes
    let drained = timeout(Duration::from_secs(2), drained)
        .await
        .expect("the drain ends with the stream")
        .unwrap();
    assert_eq!(drained.streams_ended, 0);
    assert!(started.elapsed() < Duration::from_secs(2));
}

/// Once running streams were ended, a new one is refused at its headers
/// rather than relayed unguarded.
#[tokio::test]
async fn new_streams_are_refused_once_streams_were_ended() {
    let rig = rig().await;
    rig.drain.run(Duration::ZERO, Duration::ZERO).await;
    let token = format!("Bearer {}", rig.token);
    let (_tx, mut out) = open_stream(&rig, Some(&token), true).await;
    let refused = next(&mut out).await.unwrap();
    assert_eq!(refused.immediate_status(), 503);
    assert!(next(&mut out).await.is_none());
}

/// A session for `user` and its bearer header, with the cache reloaded so
/// it knows the signing key.
async fn session(rig: &Rig, user: Uuid) -> (String, Uuid) {
    let (token, session) = session_token(&rig.store, &rig.secret_box, ISSUER, user).await;
    rig.cache.reload(&rig.store).await.unwrap();
    (format!("Bearer {token}"), session)
}

/// Opens a stream with `authorization` and checks one chunk is echoed.
async fn streaming(rig: &Rig, authorization: &str) -> (Tx, Streaming<ProcessingResponse>) {
    let (tx, mut out) = open_stream(rig, Some(authorization), true).await;
    assert!(matches!(
        next(&mut out).await.unwrap().response,
        Some(Response::RequestHeaders(_))
    ));
    send_body_chunk(&tx, b"data: a\n\n").await;
    assert_eq!(next(&mut out).await.unwrap().body(), b"data: a\n\n");
    (tx, out)
}

async fn assert_cut(tx: &Tx, out: &mut Streaming<ProcessingResponse>, reason: &str) {
    send_body_chunk(tx, b"data: b\n\n").await;
    let cut = next(out).await.unwrap();
    assert_eq!(cut.immediate_status(), 403);
    assert_eq!(
        cut.immediate_body(),
        serde_json::json!({ "error": "forbidden", "reason": reason })
    );
    assert!(next(out).await.is_none(), "the guard ends the stream");
}

#[tokio::test]
async fn ending_a_session_cuts_its_stream() {
    let rig = rig().await;
    let (authorization, session) = session(&rig, rig.alice).await;
    let (tx, mut out) = streaming(&rig, &authorization).await;
    rig.store
        .end_session(
            &session,
            "revoked",
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    wait_cache(&rig, "the ended session", |c| c.session_ended(&session)).await;
    assert_cut(&tx, &mut out, "session_ended").await;
}

/// Nothing looks at a running stream's token again, so what cuts it at its
/// session's end is the minute's look for sessions whose time is up.
#[tokio::test]
async fn a_session_past_its_end_has_its_stream_cut() {
    let rig = rig().await;
    let (authorization, session) = session(&rig, rig.alice).await;
    let (tx, mut out) = streaming(&rig, &authorization).await;
    sqlx::query(
        "update sessions set absolute_expires_at = now() - interval '1 second' where id = $1",
    )
    .bind(session)
    .execute(rig.store.pool())
    .await
    .unwrap();
    let ended = rig
        .store
        .end_expired_sessions(OffsetDateTime::now_utc(), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(ended, 1);
    wait_cache(&rig, "the ended session", |c| c.session_ended(&session)).await;
    assert_cut(&tx, &mut out, "session_ended").await;
}

#[tokio::test]
async fn disabling_the_user_cuts_their_stream() {
    let rig = rig().await;
    let (authorization, _) = session(&rig, rig.alice).await;
    let (tx, mut out) = streaming(&rig, &authorization).await;
    rig.store
        .set_disabled(
            &rig.alice,
            true,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    wait_cache(&rig, "the disabling", |c| {
        c.user(&rig.alice).is_some_and(|u| u.access.disabled)
    })
    .await;
    assert_cut(&tx, &mut out, "session_ended").await;

    // Disabling ends sessions too; a disabled user is cut even where their
    // session row was left open.
    let bob = sekisho_testkit::people::person(&rig.store, "bob@example.com", &["eng"]).await;
    let (authorization, _) = session(&rig, bob).await;
    let (tx, mut out) = streaming(&rig, &authorization).await;
    sqlx::query("update users set disabled_at = now() where id = $1")
        .bind(bob)
        .execute(rig.store.pool())
        .await
        .unwrap();
    rig.cache.reload(&rig.store).await.unwrap();
    assert_cut(&tx, &mut out, "session_ended").await;
}

#[tokio::test]
async fn an_expiring_token_keeps_its_stream() {
    let rig = rig().await;
    let (authorization, _) = session(&rig, rig.alice).await;
    let (tx, mut out) = streaming(&rig, &authorization).await;
    // The token's hour runs out mid-stream: the stream goes on.
    *rig.now.lock().unwrap() = OffsetDateTime::now_utc() + time::Duration::hours(2);
    send_body_chunk(&tx, b"data: b\n\n").await;
    assert_eq!(next(&mut out).await.unwrap().body(), b"data: b\n\n");
    // A new stream with the expired token is refused at its headers.
    let (_tx, mut late) = open_stream(&rig, Some(&authorization), true).await;
    let refused = next(&mut late).await.unwrap();
    assert_eq!(refused.immediate_body()["reason"], "token_expired");
}

#[tokio::test]
async fn an_invalid_key_cuts_its_stream() {
    let rig = rig().await;
    let token = format!("Bearer {}", rig.token);
    let (tx, mut out) = streaming(&rig, &token).await;
    // alice leaves the environment's access group.
    sekisho_testkit::people::person(&rig.store, "alice@example.com", &[]).await;
    wait_cache(&rig, "the lost access", |c| {
        c.user(&rig.alice)
            .is_some_and(|u| u.access.groups.is_empty())
    })
    .await;
    assert_cut(&tx, &mut out, "invalid").await;
}

/// Waits until the cache has alice in exactly `groups`.
async fn wait_groups(rig: &Rig, groups: &[&str]) {
    wait_cache(rig, "the changed groups", |c| {
        c.user(&rig.alice).is_some_and(|u| {
            u.access
                .groups
                .iter()
                .map(String::as_str)
                .eq(groups.iter().copied())
        })
    })
    .await;
}

/// Gives the environment these access groups.
async fn set_access_groups(rig: &Rig, groups: &[&str]) {
    let env = EnvName::parse("data-team").unwrap();
    let mut spec = rig.store.get_environment(&env).await.unwrap().spec;
    spec.access_groups = groups.iter().map(|&g| g.to_owned()).collect();
    rig.store
        .upsert_environment(spec, rig.alice, &AuditContext::system())
        .await
        .unwrap();
    rig.cache.reload(&rig.store).await.unwrap();
}

/// Issue #62: a session's stream is asked what a key's is. An idle one on the
/// MCP route is in `mcp_guard.rs`.
#[tokio::test]
async fn losing_the_environment_cuts_a_sessions_stream() {
    let rig = rig().await;
    let (authorization, session) = session(&rig, rig.alice).await;
    let (tx, mut out) = open_stream(&rig, Some(&authorization), true).await;
    let id = request_id(&next(&mut out).await.unwrap());
    // alice leaves the environment's one access group.
    sekisho_testkit::people::person(&rig.store, "alice@example.com", &["ops"]).await;
    wait_groups(&rig, &["github/ops"]).await;
    assert!(!rig.cache.session_ended(&session), "she is still signed in");
    assert_cut(&tx, &mut out, "no_access").await;

    rig.audit.flush().await;
    let rows = sekisho_testkit::audit::rows_but_changes(rig.store.pool()).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.reason.as_deref(), Some("no_access"));
    assert_eq!(row.actor_id, Some(rig.alice));
    assert_eq!(row.environment_name.as_deref(), Some("data-team"));
    assert_eq!(row.request_id.as_deref(), Some(id.as_str()));
}

#[tokio::test]
async fn an_environment_closed_to_a_persons_groups_cuts_their_stream() {
    let rig = rig().await;
    let (authorization, _) = session(&rig, rig.alice).await;
    let (tx, mut out) = streaming(&rig, &authorization).await;
    set_access_groups(&rig, &["github/ops"]).await;
    assert_cut(&tx, &mut out, "no_access").await;
}

#[tokio::test]
async fn a_deleted_environment_cuts_a_sessions_stream() {
    let rig = rig().await;
    let (authorization, _) = session(&rig, rig.alice).await;
    let (tx, mut out) = streaming(&rig, &authorization).await;
    let env = EnvName::parse("data-team").unwrap();
    rig.store
        .delete_environment(&env, &AuditContext::system())
        .await
        .unwrap();
    wait_cache(&rig, "the deletion", |c| !c.environment_exists(&env)).await;
    assert_cut(&tx, &mut out, "no_access").await;
}

/// One way in is enough, whichever one is lost.
#[tokio::test]
async fn access_through_another_group_keeps_a_sessions_stream() {
    let rig = rig().await;
    set_access_groups(&rig, &["github/eng", "github/ops"]).await;
    sekisho_testkit::people::person(&rig.store, "alice@example.com", &["eng", "ops"]).await;
    let (authorization, _) = session(&rig, rig.alice).await;
    let (tx, mut out) = streaming(&rig, &authorization).await;
    // She leaves one of the two groups, then the environment drops it too.
    sekisho_testkit::people::person(&rig.store, "alice@example.com", &["ops"]).await;
    wait_groups(&rig, &["github/ops"]).await;
    send_body_chunk(&tx, b"data: b\n\n").await;
    assert_eq!(next(&mut out).await.unwrap().body(), b"data: b\n\n");
    set_access_groups(&rig, &["github/ops"]).await;
    send_body_chunk(&tx, b"data: c\n\n").await;
    assert_eq!(next(&mut out).await.unwrap().body(), b"data: c\n\n");
}

/// Only the streams on the environment that was lost are cut.
#[tokio::test]
async fn losing_one_environment_keeps_a_stream_on_another() {
    let rig = rig().await;
    let admin = sekisho_testkit::people::person(&rig.store, "admin@example.com", &["eng"]).await;
    let other = EnvironmentSpec {
        access_groups: vec!["github/ops".into()],
        ..EnvironmentSpec::new(EnvName::parse("ops-team").unwrap())
    };
    rig.store
        .upsert_environment(other, admin, &AuditContext::system())
        .await
        .unwrap();
    sekisho_testkit::people::person(&rig.store, "alice@example.com", &["eng", "ops"]).await;
    rig.cache.reload(&rig.store).await.unwrap();
    let (authorization, _) = session(&rig, rig.alice).await;
    let (lost, mut lost_out) = streaming(&rig, &authorization).await;
    let mut headers = request_headers(Some(&authorization), true);
    let Some(Request::RequestHeaders(request)) = &mut headers.request else {
        unreachable!()
    };
    request.headers.as_mut().unwrap().headers[0].value =
        "/env/ops-team/openai/v1/chat/completions".into();
    let (kept, rx) = mpsc::channel(8);
    kept.send(headers).await.unwrap();
    let mut kept_out = rig
        .client
        .clone()
        .process(ReceiverStream::new(rx))
        .await
        .unwrap()
        .into_inner();
    assert!(matches!(
        next(&mut kept_out).await.unwrap().response,
        Some(Response::RequestHeaders(_))
    ));

    sekisho_testkit::people::person(&rig.store, "alice@example.com", &["ops"]).await;
    wait_groups(&rig, &["github/ops"]).await;
    assert_cut(&lost, &mut lost_out, "no_access").await;
    send_body_chunk(&kept, b"data: a\n\n").await;
    assert_eq!(next(&mut kept_out).await.unwrap().body(), b"data: a\n\n");
}

/// The environment is the one the path names, as `extAuthz` reads it: a path
/// that names none, or one that isn't there, is refused as it is there.
#[tokio::test]
async fn a_session_on_a_path_without_its_environment_is_refused() {
    let rig = rig().await;
    let (authorization, _) = session(&rig, rig.alice).await;
    for path in [
        "/v1/chat/completions",
        "/env/other/openai/v1/chat/completions",
    ] {
        let answer = headers_answer(&rig, path, &authorization).await;
        assert_eq!(
            answer.immediate_body(),
            serde_json::json!({ "error": "forbidden", "reason": "no_access" }),
            "{path}"
        );
    }
}

/// D336: an agent's key stream is cut once the person who made the key may
/// no longer run the agent, by the same judgment as a new request.
#[tokio::test]
async fn an_agent_keys_stream_is_cut_when_its_creator_loses_run() {
    use sekisho_core::agents::{AgentLevel, Subject};
    use sekisho_core::names::{AgentName, GroupName};

    let rig = rig().await;
    let name = AgentName::parse("report-bot").unwrap();
    let agent = rig
        .store
        .create_agent(&name, "", rig.alice, &AuditContext::system())
        .await
        .unwrap();
    let bots = GroupName::parse("bots").unwrap();
    let runners = GroupName::parse("runners").unwrap();
    for group in [&bots, &runners] {
        rig.store
            .create_group(group, &AuditContext::system())
            .await
            .unwrap();
    }
    rig.store
        .add_member(&bots, &agent.id, &AuditContext::system())
        .await
        .unwrap();
    rig.store
        .add_member(&runners, &rig.alice, &AuditContext::system())
        .await
        .unwrap();
    rig.store
        .grant_access(
            &name,
            AgentLevel::Run,
            &Subject::Group(runners.as_str().to_owned()),
            rig.alice,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let env = EnvName::parse("data-team").unwrap();
    let mut spec = rig.store.get_environment(&env).await.unwrap().spec;
    spec.access_groups.push("bots".into());
    rig.store
        .upsert_environment(spec, rig.alice, &AuditContext::system())
        .await
        .unwrap();
    let (_, token) = rig
        .store
        .create_agent_key(
            &name,
            &env,
            rig.alice,
            "nightly",
            OffsetDateTime::now_utc() + time::Duration::days(30),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    rig.cache.reload(&rig.store).await.unwrap();

    let (tx, mut out) = streaming(&rig, &format!("Bearer {token}")).await;
    rig.store
        .remove_member(&runners, &rig.alice, &AuditContext::system())
        .await
        .unwrap();
    wait_cache(&rig, "the lost group", |c| {
        c.user(&rig.alice)
            .is_some_and(|u| !u.access.groups.iter().any(|g| g == "runners"))
    })
    .await;
    assert_cut(&tx, &mut out, "invalid").await;
}

/// Opens a stream on `path` and returns the answer to its headers.
async fn headers_answer(rig: &Rig, path: &str, authorization: &str) -> ProcessingResponse {
    let mut headers = request_headers(Some(authorization), true);
    let Some(Request::RequestHeaders(sent)) = &mut headers.request else {
        unreachable!("request headers");
    };
    sent.headers.as_mut().unwrap().headers[0].value = path.to_owned();
    let (tx, rx) = mpsc::channel(4);
    tx.send(headers).await.unwrap();
    let mut client = rig.client.clone();
    let mut out = client
        .process(ReceiverStream::new(rx))
        .await
        .unwrap()
        .into_inner();
    next(&mut out).await.unwrap()
}

#[tokio::test]
async fn an_mcp_endpoint_takes_only_its_own_tokens_and_keys() {
    let rig = rig().await;
    let (cli, _) = session_token(&rig.store, &rig.secret_box, ISSUER, rig.alice).await;
    let own = bound_to(&rig, &cli, &format!("{ISSUER}/env/data-team/mcp")).await;
    let other = bound_to(&rig, &cli, &format!("{ISSUER}/env/other/mcp")).await;
    rig.cache.reload(&rig.store).await.unwrap();
    // A query is not part of the route.
    let mcp = "/env/data-team/mcp?x=1";
    for (path, token, passes) in [
        (mcp, &own, true),
        (mcp, &rig.token, true),
        (mcp, &cli, false),
        (mcp, &other, false),
        ("/env/data-team/openai/v1/chat/completions", &own, false),
        ("/env/data-team/a2a/triage", &own, false),
    ] {
        let authorization = if token.starts_with("Bearer ") {
            token.clone()
        } else {
            format!("Bearer {token}")
        };
        let answer = headers_answer(&rig, path, &authorization).await;
        if passes {
            assert!(
                matches!(answer.response, Some(Response::RequestHeaders(_))),
                "{path}"
            );
        } else {
            assert_eq!(
                answer.immediate_body(),
                serde_json::json!({ "error": "forbidden", "reason": "invalid_token" }),
                "{path}"
            );
        }
    }
    // A CLI token is let in on an A2A route; the rig lists no such agent, so
    // the stream ends with the 404 the hook would have given.
    let answer = headers_answer(&rig, "/env/data-team/a2a/triage", &format!("Bearer {cli}")).await;
    assert_eq!(
        answer.immediate_body(),
        serde_json::json!({ "error": "not_found", "reason": "no_such_agent" })
    );
}

/// A stream cut after the gateway let its request in is recorded, with the
/// request's ID; one refused as it opens has none yet.
#[tokio::test]
async fn a_cut_stream_and_a_refused_one_are_recorded() {
    let rig = rig().await;
    let token = format!("Bearer {}", rig.token);
    let (tx, mut out) = open_stream(&rig, Some(&token), true).await;
    let id = request_id(&next(&mut out).await.unwrap());
    rig.store
        .revoke_key(&rig.key, &AuditContext::system())
        .await
        .unwrap();
    wait_cache(&rig, "revocation", |c| c.key(&rig.key).unwrap().revoked).await;
    send_body_chunk(&tx, b"data: b\n\n").await;
    assert_eq!(next(&mut out).await.unwrap().immediate_status(), 403);
    rig.audit.flush().await;
    let rows = sekisho_testkit::audit::rows_but_changes(rig.store.pool()).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert_eq!(row.event, "auth.refused");
    assert_eq!(row.reason.as_deref(), Some("revoked"));
    assert_eq!(row.actor_id, Some(rig.alice));
    assert_eq!(row.credential_id.as_deref(), Some(rig.key.as_str()));
    assert_eq!(row.route.as_deref(), Some("model"));
    assert_eq!(row.request_id.as_deref(), Some(id.as_str()));
    assert_eq!(row.client_address, None);

    let (_tx, mut out) = open_stream(&rig, Some("Bearer junk-zq4711"), true).await;
    assert_eq!(next(&mut out).await.unwrap().immediate_status(), 403);
    rig.audit.flush().await;
    let rows = sekisho_testkit::audit::rows_but_changes(rig.store.pool()).await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[1].actor_kind, "anonymous");
    assert_eq!(rows[1].request_id, None);
    for row in &rows {
        assert!(!row.text.contains("zq4711"), "{}", row.text);
    }
}
