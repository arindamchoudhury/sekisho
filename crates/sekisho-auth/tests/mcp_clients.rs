//! How MCP clients register (D253): metadata documents, dynamic
//! registration and what the metadata says.

mod common;

use sekisho_core::audit::AuditContext;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderValue, Request, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use common::app::*;
use sekisho_auth::McpSignIn;
use sekisho_auth::clients::{ClientError, ClientKind, resolve};
use sekisho_store::McpSettings;
use serde_json::{Value, json};
use time::Duration;

/// A host serving one document at every path under `/doc`, counting
/// fetches. `/moved` redirects.
struct Documents {
    base: String,
    fetches: Arc<AtomicUsize>,
}

type Change = fn(&mut Value);

async fn serve(max_age: Option<u32>, change: Change) -> Documents {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let fetches = Arc::new(AtomicUsize::new(0));
    let (counted, own) = (fetches.clone(), format!("{base}/doc"));
    let app = Router::new()
        .route(
            "/doc",
            get(move || async move {
                counted.fetch_add(1, Ordering::SeqCst);
                let mut document = json!({
                    "client_id": own,
                    "client_name": "Editor",
                    "redirect_uris": ["http://localhost/cb"],
                });
                change(&mut document);
                let cache = max_age
                    .map_or_else(|| "no-cache".to_owned(), |s| format!("public, max-age={s}"));
                ([(header::CACHE_CONTROL, cache)], document.to_string()).into_response()
            }),
        )
        .route(
            "/moved",
            get(|| async { (StatusCode::FOUND, [(header::LOCATION, "/doc")]) }),
        );
    tokio::spawn(async move { axum::serve(listener, app).await });
    Documents { base, fetches }
}

/// Sekisho allowed to fetch from this computer over plain HTTP.
async fn local() -> T {
    let mut t = setup().await;
    t.state.mcp = Arc::new(McpSignIn::new(Vec::new(), true));
    t.app = sekisho_auth::router(t.state.clone());
    t
}

#[tokio::test]
async fn a_metadata_document_names_a_client_and_is_cached() {
    let t = local().await;
    let host = serve(Some(600), |_| {}).await;
    let id = format!("{}/doc", host.base);
    let client = resolve(&t.state, &id).await.unwrap().unwrap();
    assert_eq!(
        (client.id.as_str(), client.name.as_str(), client.kind),
        (id.as_str(), "Editor", ClientKind::MetadataDocument)
    );
    assert!(client.redirect_allowed("http://localhost:9/cb", &[]));
    t.advance(Duration::seconds(599));
    resolve(&t.state, &id).await.unwrap();
    assert_eq!(host.fetches.load(Ordering::SeqCst), 1);
    t.advance(Duration::seconds(2));
    resolve(&t.state, &id).await.unwrap();
    assert_eq!(host.fetches.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_document_is_cached_for_at_least_five_minutes() {
    let t = local().await;
    let host = serve(None, |_| {}).await;
    let id = format!("{}/doc", host.base);
    resolve(&t.state, &id).await.unwrap();
    t.advance(Duration::seconds(299));
    resolve(&t.state, &id).await.unwrap();
    assert_eq!(host.fetches.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn every_rule_of_a_document_has_a_refusal() {
    let t = local().await;
    let changes: [(&str, Change); 9] = [
        ("another client_id", |d| {
            d["client_id"] = json!("https://a.example/doc")
        }),
        ("no name", |d| d["client_name"] = json!("")),
        ("a long name", |d| d["client_name"] = json!("x".repeat(65))),
        ("a hidden character", |d| {
            d["client_name"] = json!("Edi\u{202e}tor")
        }),
        ("no redirect", |d| d["redirect_uris"] = json!([])),
        ("a secret", |d| d["client_secret"] = json!("s")),
        ("an auth method", |d| {
            d["token_endpoint_auth_method"] = json!("client_secret_basic");
        }),
        ("too large", |d| d["padding"] = json!("x".repeat(6000))),
        ("not an object", |d| *d = json!([1])),
    ];
    for (what, change) in changes {
        let host = serve(Some(600), change).await;
        let refused = resolve(&t.state, &format!("{}/doc", host.base)).await;
        assert!(
            matches!(refused, Err(ClientError::Refused(_))),
            "{what}: {refused:?}"
        );
    }
    let host = serve(Some(600), |_| {}).await;
    for id in [
        format!("{}/moved", host.base),
        format!("{}/missing", host.base),
        host.base.clone(),
        format!("{}/", host.base),
        format!("{}/a/../doc", host.base),
        format!("{}/doc#x", host.base),
        host.base.replace("http://", "http://user@") + "/doc",
    ] {
        let refused = resolve(&t.state, &id).await;
        assert!(refused.is_err(), "{id}: {refused:?}");
    }
    assert_eq!(host.fetches.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn outside_tests_only_https_and_public_addresses_are_fetched() {
    let t = setup().await;
    let host = serve(Some(600), |_| {}).await;
    for id in [
        format!("{}/doc", host.base),
        format!("{}/doc", host.base.replace("http:", "https:")),
        "https://localhost/doc".to_owned(),
    ] {
        assert!(resolve(&t.state, &id).await.is_err(), "{id}");
    }
    assert_eq!(host.fetches.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_host_that_is_not_listed_is_refused_before_anything_is_fetched() {
    let t = local().await;
    let host = serve(Some(600), |_| {}).await;
    let id = format!("{}/doc", host.base);
    let settings = McpSettings {
        metadata_document_hosts: Some(vec!["a.example".to_owned()]),
        ..McpSettings::default()
    };
    t.store
        .set_mcp_settings(&settings, t.now(), &AuditContext::system())
        .await
        .unwrap();
    assert!(matches!(
        resolve(&t.state, &id).await,
        Err(ClientError::Refused(_))
    ));
    assert_eq!(host.fetches.load(Ordering::SeqCst), 0);
}

fn registration(address: &str, body: &Value) -> Request<Body> {
    let peer: SocketAddr = format!("{address}:5000").parse().unwrap();
    Request::post("/oauth/register")
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ConnectInfo(peer))
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn good() -> Value {
    json!({ "client_name": "Editor", "redirect_uris": ["http://localhost/cb"],
            "application_type": "native" })
}

#[tokio::test]
async fn a_client_registers_as_a_public_client() {
    let t = setup().await;
    let reply = t.send(registration("203.0.113.1", &good())).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
    let body = reply.json();
    assert_eq!(body["token_endpoint_auth_method"], "none");
    assert_eq!(body["client_name"], "Editor");
    assert!(body.get("client_secret").is_none());
    let id = body["client_id"].as_str().unwrap();
    let client = resolve(&t.state, id).await.unwrap().unwrap();
    assert_eq!(client.kind, ClientKind::Registered);

    let uris = |n: usize| vec!["http://localhost/cb"; n];
    for (what, body, error) in [
        (
            "confidential",
            json!({ "redirect_uris": uris(1), "token_endpoint_auth_method": "client_secret_basic" }),
            "invalid_client_metadata",
        ),
        ("no redirects", json!({}), "invalid_redirect_uri"),
        (
            "too many",
            json!({ "redirect_uris": uris(11) }),
            "invalid_redirect_uri",
        ),
        (
            "a custom scheme",
            json!({ "redirect_uris": ["myapp://cb"] }),
            "invalid_redirect_uri",
        ),
        (
            "too large",
            json!({ "redirect_uris": uris(1), "x": "y".repeat(4096) }),
            "invalid_client_metadata",
        ),
        (
            "a long name",
            json!({ "redirect_uris": uris(1), "client_name": "x".repeat(65) }),
            "invalid_client_metadata",
        ),
    ] {
        let reply = t.send(registration("203.0.113.1", &body)).await;
        assert_eq!(reply.oauth_error(), (400, error.to_owned()), "{what}");
    }
}

#[tokio::test]
async fn an_address_gets_80_at_once_and_one_more_every_10_s() {
    let t = setup().await;
    for i in 0..80 {
        let reply = t.send(registration("203.0.113.1", &good())).await;
        assert_eq!(reply.status, StatusCode::CREATED, "request {i}");
    }
    let reply = t.send(registration("203.0.113.1", &good())).await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(reply.header(header::RETRY_AFTER), Some("10"));
    let other = t.send(registration("203.0.113.2", &good())).await;
    assert_eq!(other.status, StatusCode::CREATED);
    t.advance(Duration::seconds(10));
    let reply = t.send(registration("203.0.113.1", &good())).await;
    assert_eq!(reply.status, StatusCode::CREATED);
}

/// One machine often has a whole /64 to choose its addresses from.
#[tokio::test]
async fn an_ipv6_64_has_one_allowance() {
    let t = setup().await;
    for i in 1..=80 {
        let address = format!("[2001:db8:0:1::{i:x}]");
        let reply = t.send(registration(&address, &good())).await;
        assert_eq!(reply.status, StatusCode::CREATED, "request {i}");
    }
    let same = registration("[2001:db8:0:1:ffff::1]", &good());
    assert_eq!(t.send(same).await.status, StatusCode::TOO_MANY_REQUESTS);
    let next = registration("[2001:db8:0:2::1]", &good());
    assert_eq!(t.send(next).await.status, StatusCode::CREATED);
}

/// What a client wrote before the proxy's address, text or not, neither
/// hides that address nor counts against the proxy's own (D277).
#[tokio::test]
async fn bad_bytes_in_x_forwarded_for_spoil_their_own_entry_alone() {
    let mut t = setup().await;
    let proxies = vec!["10.0.0.0/8".parse().unwrap()];
    t.state.mcp = Arc::new(McpSignIn::new(proxies, false));
    t.app = sekisho_auth::router(t.state.clone());
    let through_the_proxy = |forwarded: &[u8]| {
        let mut request = registration("10.0.0.1", &good());
        let value = HeaderValue::from_bytes(forwarded).unwrap();
        request.headers_mut().insert("x-forwarded-for", value);
        request
    };
    for i in 0..80 {
        let reply = t.send(through_the_proxy(b"caf\xe9\xff, 203.0.113.7")).await;
        assert_eq!(reply.status, StatusCode::CREATED, "request {i}");
    }
    let client = t.send(through_the_proxy(b"203.0.113.7")).await;
    assert_eq!(client.status, StatusCode::TOO_MANY_REQUESTS);
    let proxy = t.send(registration("10.0.0.1", &good())).await;
    assert_eq!(proxy.status, StatusCode::CREATED);
}

#[tokio::test]
async fn a_replica_takes_300_valid_registrations_at_once_and_has_no_total() {
    let t = setup().await;
    let address = |i: usize| format!("198.51.{}.{}", i / 250, i % 250 + 1);
    for i in 0..1000 {
        let reply = t.send(registration(&address(i), &json!({}))).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    }
    for i in 0..300 {
        let reply = t.send(registration(&address(i), &good())).await;
        assert_eq!(reply.status, StatusCode::CREATED, "request {i}");
    }
    let reply = t.send(registration(&address(300), &good())).await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(reply.header(header::RETRY_AFTER), Some("5"));
    for i in 301..2001 {
        t.advance(Duration::seconds(5));
        let reply = t.send(registration(&address(i % 1000), &good())).await;
        assert_eq!(reply.status, StatusCode::CREATED, "request {i}");
    }
}

#[tokio::test]
async fn the_metadata_names_what_registration_is_on() {
    let t = setup().await;
    let metadata = t
        .get("/.well-known/oauth-authorization-server")
        .await
        .json();
    assert_eq!(metadata["client_id_metadata_document_supported"], true);
    assert_eq!(
        metadata["registration_endpoint"],
        format!("{ISSUER}/oauth/register")
    );
    let settings = McpSettings {
        dynamic_registration: false,
        ..McpSettings::default()
    };
    t.store
        .set_mcp_settings(&settings, t.now(), &AuditContext::system())
        .await
        .unwrap();
    let metadata = t
        .get("/.well-known/oauth-authorization-server")
        .await
        .json();
    assert!(metadata.get("registration_endpoint").is_none());
    let reply = t.send(registration("203.0.113.1", &good())).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}
