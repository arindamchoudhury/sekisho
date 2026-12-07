//! The stand-in `extAuthz`, `ext_proc` and token exchange hooks: each answers
//! as scripted and records what it was sent.
//!
//! No path here ends in `/mcp`: some security products rewrite loopback
//! responses to such paths and break their framing.

use sekisho_proto::common::HeaderValue;
use sekisho_proto::ext_proc::body_mutation::Mutation;
use sekisho_proto::ext_proc::external_processor_client::ExternalProcessorClient;
use sekisho_proto::ext_proc::processing_request::Request as Message;
use sekisho_proto::ext_proc::processing_response::Response as Answer;
use sekisho_proto::ext_proc::{
    CommonResponse, HeaderMap, HeaderMutation, HttpBody, HttpHeaders, ProcessingRequest,
    ProcessingResponse, ProtocolConfiguration,
};
use sekisho_testkit::stand_in_hooks::{self, Hooks};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_stream::wrappers::{ReceiverStream, TcpListenerStream};

/// The hooks' HTTP and gRPC addresses.
async fn hooks() -> (String, String) {
    let hooks = Hooks::default();
    let http = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let grpc = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", http.local_addr().unwrap());
    let grpc_url = format!("http://{}", grpc.local_addr().unwrap());
    let app = stand_in_hooks::http_router(hooks.clone());
    tokio::spawn(async move { axum::serve(http, app).await.unwrap() });
    tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(stand_in_hooks::ext_proc_service(hooks))
            .serve_with_incoming(TcpListenerStream::new(grpc)),
    );
    (base, grpc_url)
}

async fn script(base: &str, which: &str, rules: Value) {
    reqwest::Client::new()
        .post(format!("{base}/_script/{which}"))
        .json(&rules)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
}

async fn seen(base: &str) -> Value {
    reqwest::get(format!("{base}/_seen"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn ext_authz_answers_by_its_rules_and_records_the_request() {
    let (base, _) = hooks().await;
    script(
        &base,
        "ext-authz",
        json!([
            { "when": { "header": { "authorization": "Bearer alice" }, "bodyContains": "initialize" },
              "headers": { "x-sekisho-subject": "alice" } },
            { "when": { "pathPrefix": "/env/no/" },
              "status": 401, "headers": { "www-authenticate": "Bearer x" }, "body": "no" },
        ]),
    )
    .await;
    let client = reqwest::Client::new();
    let allowed = client
        .post(format!("{base}/env/a/rpc"))
        .header("authorization", "Bearer alice")
        .body(r#"{"method":"initialize"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(allowed.status(), 200);
    assert_eq!(allowed.headers()["x-sekisho-subject"], "alice");

    // The body doesn't match, so the default answers: 200 and nothing added.
    let plain = client
        .post(format!("{base}/env/a/rpc"))
        .header("authorization", "Bearer alice")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(plain.status(), 200);
    assert!(!plain.headers().contains_key("x-sekisho-subject"));

    let refused = client
        .delete(format!("{base}/env/no/rpc"))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 401);
    assert_eq!(refused.headers()["www-authenticate"], "Bearer x");
    assert_eq!(refused.text().await.unwrap(), "no");

    let seen = seen(&base).await;
    assert_eq!(seen["authz"][0]["method"], "POST");
    assert_eq!(seen["authz"][0]["path"], "/env/a/rpc");
    assert_eq!(seen["authz"][0]["headers"]["authorization"], "Bearer alice");
    assert_eq!(seen["authz"][0]["body"], r#"{"method":"initialize"}"#);
    assert_eq!(seen["authz"][2]["method"], "DELETE");
}

#[tokio::test]
async fn the_exchange_gives_a_token_for_the_subject_or_the_scripted_error() {
    let (base, _) = hooks().await;
    script(
        &base,
        "exchange",
        json!([{ "when": { "subject_token": "mallory" },
                 "status": 400, "body": { "error": "invalid_target" } }]),
    )
    .await;
    let exchange = |subject: &'static str| {
        let url = format!("{base}/oauth/exchange");
        async move {
            let answer = reqwest::Client::new()
                .post(url)
                .form(&[
                    ("subject_token", subject),
                    ("resource", "http://a"),
                    ("resource", "http://b"),
                ])
                .send()
                .await
                .unwrap();
            (
                answer.status().as_u16(),
                answer.json::<Value>().await.unwrap(),
            )
        }
    };
    let (status, token) = exchange("alice").await;
    assert_eq!(status, 200);
    assert_eq!(token["access_token"], "tok-alice");
    assert_eq!(token["token_type"], "Bearer");
    assert_eq!(
        exchange("mallory").await,
        (400, json!({ "error": "invalid_target" }))
    );

    let seen = seen(&base).await;
    let form = seen["exchange"][0]["body"].as_str().unwrap();
    assert!(
        form.contains("resource=http%3A%2F%2Fa&resource=http%3A%2F%2Fb"),
        "{form}"
    );
}

fn headers(pairs: &[(&str, &str)]) -> HttpHeaders {
    HttpHeaders {
        headers: Some(HeaderMap {
            headers: pairs
                .iter()
                .map(|(k, v)| HeaderValue {
                    key: (*k).to_owned(),
                    value: String::new(),
                    raw_value: v.as_bytes().to_vec(),
                })
                .collect(),
        }),
        ..Default::default()
    }
}

/// One request's processor stream.
struct Processed {
    tx: mpsc::Sender<ProcessingRequest>,
    rx: tonic::Streaming<ProcessingResponse>,
}

impl Processed {
    /// Opens a stream and sends the request headers, saying the request body
    /// comes buffered (2) and the response full duplex (4).
    async fn open(grpc: &str, request: &[(&str, &str)]) -> (Self, ProcessingResponse) {
        let mut client = ExternalProcessorClient::connect(grpc.to_owned())
            .await
            .unwrap();
        let (tx, rx) = mpsc::channel(8);
        tx.send(ProcessingRequest {
            request: Some(Message::RequestHeaders(headers(request))),
            protocol_config: Some(ProtocolConfiguration {
                request_body_mode: 2,
                response_body_mode: 4,
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .unwrap();
        let rx = client
            .process(ReceiverStream::new(rx))
            .await
            .unwrap()
            .into_inner();
        let mut this = Self { tx, rx };
        let first = this.next().await;
        (this, first)
    }

    async fn next(&mut self) -> ProcessingResponse {
        self.rx.message().await.unwrap().expect("an answer")
    }

    async fn send(&mut self, message: Message) -> ProcessingResponse {
        self.tx
            .send(ProcessingRequest {
                request: Some(message),
                ..Default::default()
            })
            .await
            .unwrap();
        self.next().await
    }
}

fn set(mutation: &Option<HeaderMutation>, name: &str) -> Option<String> {
    mutation.as_ref()?.set_headers.iter().find_map(|o| {
        let header = o.header.as_ref()?;
        (header.key == name).then(|| String::from_utf8(header.raw_value.clone()).unwrap())
    })
}

fn common(response: &ProcessingResponse) -> CommonResponse {
    match response.response.clone().expect("a response") {
        Answer::RequestHeaders(h) | Answer::ResponseHeaders(h) => h.response.unwrap_or_default(),
        Answer::RequestBody(b) | Answer::ResponseBody(b) => b.response.unwrap_or_default(),
        other => panic!("{other:?}"),
    }
}

fn body(text: &str) -> HttpBody {
    HttpBody {
        body: text.as_bytes().to_vec(),
        end_of_stream: true,
    }
}

#[tokio::test]
async fn ext_proc_rewrites_the_session_each_way_and_changes_headers_bodies_and_metadata() {
    let (base, grpc) = hooks().await;
    script(
        &base,
        "ext-proc",
        json!([
            { "phase": "requestHeaders", "sessionPrefix": "p.",
              "setHeaders": { "x-added": "yes" }, "removeHeaders": ["cookie"],
              "metadata": { "sekisho_request": "r1" } },
            { "phase": "requestBody", "when": { "bodyContains": "swap" }, "replaceBody": "swapped" },
            { "phase": "responseHeaders", "sessionPrefix": "p." },
        ]),
    )
    .await;
    let (mut stream, first) =
        Processed::open(&grpc, &[(":method", "POST"), ("mcp-session-id", "p.abc")]).await;
    let request = common(&first).header_mutation;
    assert_eq!(set(&request, "mcp-session-id").as_deref(), Some("abc"));
    assert_eq!(set(&request, "x-added").as_deref(), Some("yes"));
    assert_eq!(request.unwrap().remove_headers, ["cookie"]);
    let metadata = first.dynamic_metadata.expect("metadata");
    assert!(format!("{:?}", metadata.fields["sekisho_request"]).contains("r1"));

    // A buffered body is answered with one replacement.
    let answer = stream.send(Message::RequestBody(body("please swap"))).await;
    assert_eq!(
        common(&answer).body_mutation.unwrap().mutation,
        Some(Mutation::Body(b"swapped".to_vec()))
    );

    let answer = stream
        .send(Message::ResponseHeaders(headers(&[
            (":status", "200"),
            ("mcp-session-id", "xyz"),
        ])))
        .await;
    assert_eq!(
        set(&common(&answer).header_mutation, "mcp-session-id").as_deref(),
        Some("p.xyz")
    );

    // A full duplex chunk is echoed.
    let answer = stream.send(Message::ResponseBody(body("chunk"))).await;
    let Some(Mutation::StreamedResponse(echoed)) = common(&answer).body_mutation.unwrap().mutation
    else {
        panic!("not echoed: {answer:?}");
    };
    assert_eq!(
        (echoed.body.as_slice(), echoed.end_of_stream),
        (b"chunk".as_slice(), true)
    );

    let seen = seen(&base).await;
    let phases: Vec<&str> = seen["extProc"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["phase"].as_str().unwrap())
        .collect();
    assert_eq!(
        phases,
        [
            "requestHeaders",
            "requestBody",
            "responseHeaders",
            "responseBody"
        ]
    );
    assert_eq!(seen["extProc"][0]["headers"]["mcp-session-id"], "p.abc");
    assert_eq!(seen["extProc"][1]["body"], "please swap");
}

#[tokio::test]
async fn ext_proc_answers_at_once_when_a_later_rule_says_so() {
    let (base, grpc) = hooks().await;
    let (mut stream, _) = Processed::open(&grpc, &[(":path", "/env/a/rpc")]).await;
    // Rules are read as each message arrives, as a revocation is.
    script(
        &base,
        "ext-proc",
        json!([{ "phase": "responseHeaders", "when": { "pathPrefix": "/env/a/", "status": 401 },
                 "immediate": { "status": 200, "headers": { "content-type": "application/json" },
                                "body": "{\"replaced\":true}" } }]),
    )
    .await;
    let answer = stream
        .send(Message::ResponseHeaders(headers(&[(":status", "401")])))
        .await;
    let Some(Answer::ImmediateResponse(immediate)) = answer.response else {
        panic!("{answer:?}");
    };
    assert_eq!(immediate.status.unwrap().code, 200);
    assert_eq!(immediate.body, "{\"replaced\":true}");
    assert_eq!(
        set(&immediate.headers, "content-type").as_deref(),
        Some("application/json")
    );
}
