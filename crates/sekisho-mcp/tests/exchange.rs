//! The gateway's token exchange (RFC 8693) and Sekisho's own MCP server,
//! called in process.

mod common;
#[path = "common/world.rs"]
mod world;

use std::io::Write;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sekisho_catalog::model::McpServerSpec;
use sekisho_catalog::names::{EntryKind, EntryName, SourceName};
use sekisho_core::audit::AuditContext;
use sekisho_core::keys::EnvKeyId;
use sekisho_core::names::EnvName;
use sekisho_core::subject_token::{self, Subject, SubjectCredential};
use sekisho_store::{EntryKey, GatewaySecrets};
use sekisho_testkit::keys::in_a_month;
use serde_json::{Value, json};
use time::OffsetDateTime;
use tower::ServiceExt;
use world::{World, env, world};

const A: &str = "/mcp/a/auth-oauth";
const B: &str = "/mcp/b/auth-oauth";

fn plain(_: &mut McpServerSpec) {}

struct Exchange {
    w: World,
    secrets: GatewaySecrets,
    router: Router,
    session: Uuid,
}

use uuid::Uuid;

/// Server `a` connected by the person, who has a live session.
async fn connected() -> Exchange {
    let w = world(vec![("a", A.into(), &plain)], true).await;
    w.connect("a").await;
    let secrets = w.store.gateway_secrets(&w.sb).await.unwrap();
    let (_stop, shutdown) = tokio::sync::watch::channel(false);
    let tools = w.tools(Default::default(), shutdown).await;
    let router = sekisho_mcp::services::router(w.state.clone(), Arc::new(secrets.clone()), tools);
    let (session, _) = w
        .store
        .create_session(
            w.user,
            "sekisho-claude-code",
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    Exchange {
        w,
        secrets,
        router,
        session: session.id,
    }
}

impl Exchange {
    fn subject(&self, credential: SubjectCredential) -> Subject {
        Subject {
            user: self.w.user,
            credential,
            env: env(),
        }
    }

    fn token(&self, subject: &Subject) -> String {
        subject_token::issue(
            &self.secrets.subject_key,
            subject,
            OffsetDateTime::now_utc(),
        )
    }

    fn by_session(&self) -> String {
        self.token(&self.subject(SubjectCredential::Session(self.session)))
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.w.mock)
    }

    fn form(&self, subject: &str, audience: &str, resources: &[&str]) -> Vec<(String, String)> {
        let mut form = vec![
            (
                "grant_type".to_owned(),
                "urn:ietf:params:oauth:grant-type:token-exchange".to_owned(),
            ),
            ("subject_token".to_owned(), subject.to_owned()),
            (
                "subject_token_type".to_owned(),
                "urn:ietf:params:oauth:token-type:jwt".to_owned(),
            ),
            ("audience".to_owned(), audience.to_owned()),
        ];
        form.extend(
            resources
                .iter()
                .map(|r| ("resource".to_owned(), (*r).to_owned())),
        );
        form
    }

    async fn post(&self, secret: Option<&str>, form: &[(String, String)]) -> (StatusCode, Value) {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(form)
            .finish();
        let mut request = Request::post("/oauth/exchange")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if let Some(secret) = secret {
            let basic = STANDARD.encode(format!("sekisho-gateway:{secret}"));
            request = request.header(header::AUTHORIZATION, format!("Basic {basic}"));
        }
        let response = self
            .router
            .clone()
            .oneshot(request.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        let status = response.status();
        if status == StatusCode::OK {
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        }
        let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    /// The gateway's own call for `target` at `path`.
    async fn exchange(&self, subject: &str, target: &str, path: &str) -> (StatusCode, Value) {
        let form = self.form(
            subject,
            &format!("urn:sekisho:mcp:dev:{target}"),
            &[&self.url(path)],
        );
        self.post(Some(&self.secrets.exchange_secret), &form).await
    }

    async fn refused(&self, subject: &str, target: &str, path: &str, error: &str) {
        let (status, body) = self.exchange(subject, target, path).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body, json!({ "error": error }));
    }
}

#[tokio::test]
async fn the_gateway_gets_the_persons_token_for_that_server() {
    let x = connected().await;
    let (status, body) = x.exchange(&x.by_session(), "a", A).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["token_type"], "Bearer");
    assert_eq!(
        body["issued_token_type"],
        "urn:ietf:params:oauth:token-type:access_token"
    );
    assert!(body["expires_in"].as_u64().unwrap() > 0);
    let token = body["access_token"].as_str().unwrap();
    assert!(x.w.oauth.check(token, &x.url(A), &[]).is_ok());
}

#[tokio::test]
async fn only_the_gateway_may_ask_and_only_with_a_subject_token() {
    let x = connected().await;
    let url = x.url(A);
    let good = x.form(&x.by_session(), "urn:sekisho:mcp:dev:a", &[&url]);
    for secret in [None, Some("wrong"), Some("")] {
        let (status, body) = x.post(secret, &good).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(body, json!({ "error": "invalid_client" }));
    }
    // A Sekisho credential is never a subject, so nobody can take their own
    // upstream token out with one.
    let (_, key) =
        x.w.store
            .create_key_with(
                &env(),
                x.w.user,
                "ci",
                in_a_month(),
                true,
                &AuditContext::system(),
            )
            .await
            .unwrap();
    for subject in [key.as_str(), "eyJhbGciOiJub25lIn0.e30.", ""] {
        x.refused(subject, "a", A, "invalid_grant").await;
    }
    let mut other = good.clone();
    other[0].1 = "client_credentials".into();
    let secret = Some(x.secrets.exchange_secret.as_str());
    let (_, body) = x.post(secret, &other).await;
    assert_eq!(body["error"], "unsupported_grant_type");
    let mut other = good.clone();
    other[2].1 = "urn:ietf:params:oauth:token-type:access_token".into();
    let (_, body) = x.post(secret, &other).await;
    assert_eq!(body["error"], "invalid_request");
}

#[tokio::test]
async fn the_audience_names_a_current_server_of_the_subjects_environment() {
    let x = connected().await;
    let subject = x.by_session();
    let url = x.url(A);
    let secret = x.secrets.exchange_secret.clone();
    for audience in [
        "urn:sekisho:mcp:prod:a",
        "urn:sekisho:mcp:dev:b",
        "urn:sekisho:mcp:dev",
        "a",
    ] {
        let form = x.form(&subject, audience, &[&url]);
        let (_, body) = x.post(Some(&secret), &form).await;
        assert_eq!(body, json!({ "error": "invalid_target" }), "{audience}");
    }
    // No resource, two, and near misses.
    let audience = "urn:sekisho:mcp:dev:a";
    let slash = format!("{url}/");
    let case = url.replace("/auth-oauth", "/Auth-oauth");
    for resources in [
        vec![],
        vec![url.as_str(), url.as_str()],
        vec![slash.as_str()],
        vec![case.as_str()],
    ] {
        let form = x.form(&subject, audience, &resources);
        let (_, body) = x.post(Some(&secret), &form).await;
        assert_eq!(body, json!({ "error": "invalid_target" }), "{resources:?}");
    }
    // Removed from the environment.
    x.w.set_servers(&[]).await;
    x.refused(&subject, "a", A, "invalid_target").await;
}

#[tokio::test]
async fn a_quarantined_server_gets_no_token() {
    let x = connected().await;
    let key = EntryKey {
        kind: EntryKind::McpServer,
        source: SourceName::parse("tools").unwrap(),
        name: EntryName::parse("a").unwrap(),
    };
    x.w.store
        .quarantine(
            &key,
            "bad",
            x.w.user,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    x.refused(&x.by_session(), "a", A, "invalid_target").await;
}

#[tokio::test]
async fn the_credential_is_checked_again() {
    let x = connected().await;
    let subject = x.by_session();
    x.w.store
        .end_session(
            &x.session,
            "revoked",
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    x.refused(&subject, "a", A, "invalid_grant").await;

    // A key counts as the store has it, whatever its subject token says.
    let (plain_key, _) =
        x.w.store
            .create_key_with(
                &env(),
                x.w.user,
                "plain",
                in_a_month(),
                false,
                &AuditContext::system(),
            )
            .await
            .unwrap();
    let by_key = |id: &EnvKeyId| {
        x.token(&x.subject(SubjectCredential::Key {
            id: id.clone(),
            personal_connections: true,
        }))
    };
    x.refused(&by_key(&plain_key.id), "a", A, "invalid_grant")
        .await;
    let (allowed, _) =
        x.w.store
            .create_key_with(
                &env(),
                x.w.user,
                "own",
                in_a_month(),
                true,
                &AuditContext::system(),
            )
            .await
            .unwrap();
    let subject = by_key(&allowed.id);
    assert_eq!(x.exchange(&subject, "a", A).await.0, StatusCode::OK);
    x.w.store
        .revoke_key(&allowed.id, &AuditContext::system())
        .await
        .unwrap();
    x.refused(&subject, "a", A, "invalid_grant").await;

    // Disabled people get nothing.
    let (session, _) =
        x.w.store
            .create_session(
                x.w.user,
                "sekisho-claude-code",
                OffsetDateTime::now_utc(),
                &AuditContext::system(),
            )
            .await
            .unwrap();
    x.w.store
        .set_disabled(
            &x.w.user,
            true,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let subject = x.token(&x.subject(SubjectCredential::Session(session.id)));
    x.refused(&subject, "a", A, "invalid_grant").await;
}

/// A subject token signed just before its session's end buys nothing past it,
/// before anything has written that the session ended.
#[tokio::test]
async fn a_session_past_its_end_gets_no_token() {
    let x = connected().await;
    let subject = x.by_session();
    let (status, body) = x.exchange(&subject, "a", A).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    sqlx::query("update sessions set absolute_expires_at = now() where id = $1")
        .bind(x.session)
        .execute(x.w.store.pool())
        .await
        .unwrap();
    x.refused(&subject, "a", A, "invalid_grant").await;
}

#[tokio::test]
async fn no_connection_is_invalid_grant_and_a_silent_server_is_503() {
    let x = connected().await;
    x.w.resync(&[("a", A.into()), ("b", B.into())], &["a", "b"])
        .await;
    x.refused(&x.by_session(), "b", B, "invalid_grant").await;

    x.w.control(json!({ "lifetimeSeconds": 30 })).await;
    x.w.connect("b").await;
    x.w.control(json!({ "tokenDown": true })).await;
    let pool = sqlx::PgPool::connect(x.w.store.database_url())
        .await
        .unwrap();
    sqlx::query("update mcp_connections set expires_at = now() - interval '1 minute'")
        .execute(&pool)
        .await
        .unwrap();
    let (status, body) = x.exchange(&x.by_session(), "b", B).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"], "temporarily_unavailable");
}

/// D292: a gateway on an old config never gets a token.
#[tokio::test]
async fn a_token_goes_only_to_the_url_the_gateway_will_call() {
    let x = connected().await;
    const MOVED: &str = "/mcp/moved/auth-oauth";
    x.w.resync(&[("a", MOVED.into())], &["a"]).await;
    x.w.connect("a").await;
    let subject = x.by_session();
    x.refused(&subject, "a", A, "invalid_target").await;
    let (status, body) = x.exchange(&subject, "a", MOVED).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let token = body["access_token"].as_str().unwrap();
    assert!(x.w.oauth.check(token, &x.url(MOVED), &[]).is_ok());
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn logs_and_refusals_hold_no_token_or_secret() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    // Global: a thread-local one misses callsites other tests registered.
    tracing::subscriber::set_global_default(subscriber).unwrap();
    let x = connected().await;
    let subject = x.by_session();
    let (_, body) = x.exchange(&subject, "a", A).await;
    let token = body["access_token"].as_str().unwrap().to_owned();
    // The warning an old gateway causes.
    x.refused(&subject, "a", B, "invalid_target").await;
    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(text.contains("a gateway is on an old config"), "{text}");
    for secret in [&token, &subject, &x.secrets.exchange_secret] {
        assert!(!text.contains(secret.as_str()), "{text}");
    }
}

async fn mcp(
    x: &Exchange,
    method: &str,
    subject: Option<&str>,
    version: Option<&str>,
    body: Value,
) -> (StatusCode, String) {
    let mut request = Request::builder()
        .method(method)
        .uri("/mcp/dev")
        .header(header::HOST, "sekisho:9082")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream");
    if let Some(subject) = subject {
        request = request.header("x-sekisho-subject", subject);
    }
    if let Some(version) = version {
        request = request.header("mcp-protocol-version", version);
        if let Some(name) = body["method"].as_str() {
            request = request.header("mcp-method", name);
        }
    }
    let response = x
        .router
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// The JSON-RPC result, from plain JSON or one server-sent event.
fn result(text: &str) -> Value {
    let found = serde_json::from_str::<Value>(text).ok().or_else(|| {
        text.lines()
            .filter_map(|l| l.strip_prefix("data:"))
            .find_map(|d| serde_json::from_str(d.trim()).ok())
    });
    found.unwrap_or_else(|| panic!("{text}"))["result"].clone()
}

#[tokio::test]
async fn sekishos_own_mcp_server_has_no_tools_yet_on_either_protocol() {
    let x = connected().await;
    let subject = x.by_session();
    let client = json!({ "name": "t", "version": "1" });
    let rpc = |method: &str, params: Value| json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });

    // 2025-11-25.
    let params =
        json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": client });
    let (status, text) = mcp(&x, "POST", Some(&subject), None, rpc("initialize", params)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(result(&text)["capabilities"]["tools"]["listChanged"], true);
    let listing = rpc("tools/list", json!({}));
    let (_, text) = mcp(&x, "POST", Some(&subject), Some("2025-11-25"), listing).await;
    assert_eq!(result(&text)["tools"], json!([]));

    // 2026-07-28.
    let meta = json!({ "_meta": {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": client,
        "io.modelcontextprotocol/clientCapabilities": {},
    } });
    let discover = rpc("server/discover", meta.clone());
    let (status, text) = mcp(&x, "POST", Some(&subject), Some("2026-07-28"), discover).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(result(&text)["capabilities"]["tools"]["listChanged"], true);
    let listing = rpc("tools/list", meta);
    let (_, text) = mcp(&x, "POST", Some(&subject), Some("2026-07-28"), listing).await;
    assert_eq!(result(&text)["tools"], json!([]));

    for method in ["GET", "DELETE"] {
        let (status, _) = mcp(&x, method, Some(&subject), None, Value::Null).await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED, "{method}");
    }
}

#[tokio::test]
async fn sekishos_own_mcp_server_takes_only_this_environments_subject() {
    let x = connected().await;
    let listing = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} });
    let old = subject_token::issue(
        &x.secrets.subject_key,
        &x.subject(SubjectCredential::Session(x.session)),
        OffsetDateTime::now_utc() - subject_token::SUBJECT_LIFETIME,
    );
    for subject in [None, Some(old.as_str()), Some("junk")] {
        let (status, _) = mcp(&x, "POST", subject, None, listing.clone()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{subject:?}");
    }
    let mut other = x.subject(SubjectCredential::Session(x.session));
    other.env = EnvName::parse("prod").unwrap();
    let other = x.token(&other);
    let (status, _) = mcp(&x, "POST", Some(&other), None, listing).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
