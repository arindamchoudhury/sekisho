//! An MCP client's sign-in (D252, D254): approval, connecting servers, and a
//! token for one environment's endpoint.

mod common;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::Router;
use axum::http::{StatusCode, header};
use axum::routing::get;
use common::app::*;
use sekisho_auth::McpSignIn;
use sekisho_auth::connect::EnvironmentServers;
use sekisho_auth::consent::{ConsentServer, ConsentServers};
use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{
    CheckedEntry, ConfigField, ConfigTarget, EntrySpec, McpRuntime, McpServerSpec,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::names::EnvName;
use sekisho_core::session_token::{PublicKey, SessionClaims, verify_for_resource};
use sekisho_hooks::cache::AuthCache;
use sekisho_store::{
    EnvironmentSpec, FoundEntry, McpSettings, NewSource, StoreError, SyncFound, SyncOutcome,
    SyncRecord,
};
use serde_json::{Value, json};
use time::Duration;
use url::Url;
use uuid::Uuid;

const GATEWAY: &str = "https://gw.test";
const TOOL: &str = "sekisho-claude-code";
const CALLBACK: &str = "http://localhost:5555/callback";

fn resource(env: &str) -> String {
    format!("{GATEWAY}/env/{env}/mcp")
}

/// Environment `name` for `group`.
async fn environment(t: &T, owner: Uuid, name: &str, group: &str) {
    let spec = EnvironmentSpec {
        access_groups: vec![group.to_owned()],
        ..EnvironmentSpec::new(EnvName::parse(name).unwrap())
    };
    t.store.upsert_environment(spec, owner).await.unwrap();
}

/// Sekisho with the gateway at its own origin, Ada known, `dev` hers to use
/// and `other` not.
async fn world() -> (T, Uuid) {
    let mut t = setup().await;
    t.state.cache = AuthCache::load(&t.store, ISSUER.to_owned(), GATEWAY.to_owned())
        .await
        .unwrap();
    t.app = sekisho_auth::router(t.state.clone());
    let cli = t.session(ada()).await;
    let user = t.user_of(&cli.access).await;
    environment(&t, user, "dev", "github/eng").await;
    environment(&t, user, "other", "github/ops").await;
    (t, user)
}

/// What a client sends to `/oauth/authorize`.
struct Ask<'a> {
    client: &'a str,
    redirect: &'a str,
    resources: &'a [&'a str],
}

impl<'a> Ask<'a> {
    fn tool(resources: &'a [&'a str]) -> Self {
        Ask {
            client: TOOL,
            redirect: CALLBACK,
            resources,
        }
    }
}

async fn authorize(t: &T, ask: &Ask<'_>, challenge: &str) -> Reply {
    let mut params = vec![
        ("response_type", "code"),
        ("client_id", ask.client),
        ("redirect_uri", ask.redirect),
        ("state", "client-state"),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
    ];
    params.extend(ask.resources.iter().map(|r| ("resource", *r)));
    t.authorize(&params).await
}

/// The path of a URL under Sekisho's.
fn local_path(url: &Url) -> String {
    assert!(url.as_str().starts_with(&format!("{ISSUER}/")), "{url}");
    url.path().to_owned()
}

/// A browser on a consent page.
struct Page {
    path: String,
    cookies: String,
    verifier: String,
    callback: Reply,
}

/// Authorize and sign in to Dex as Ada: the browser is sent to approve.
async fn to_consent(t: &T, ask: &Ask<'_>) -> Page {
    let (verifier, challenge) = pkce();
    let to_dex = authorize(t, ask, &challenge).await;
    assert_eq!(to_dex.status, StatusCode::FOUND);
    let callback = t
        .back_from_dex(&to_dex.location(), ada(), &to_dex.cookies())
        .await;
    assert_eq!(callback.status, StatusCode::FOUND, "{}", callback.text());
    Page {
        path: local_path(&callback.location()),
        cookies: callback.cookies(),
        verifier,
        callback,
    }
}

/// The form token on a page.
fn csrf(html: &str) -> String {
    let at = html
        .split_once("name=\"csrf\" value=\"")
        .unwrap_or_else(|| panic!("no form token: {html}"))
        .1;
    at.split_once('"').unwrap().0.to_owned()
}

async fn show(t: &T, page: &Page) -> Reply {
    t.get_with(&page.path, &page.cookies).await
}

async fn decide(t: &T, page: &Page, decision: &str, token: &str) -> Reply {
    t.post_form_with(
        &page.path,
        &[("decision", decision), ("csrf", token)],
        &page.cookies,
    )
    .await
}

/// Approves on a page with nothing to connect, and returns what the client
/// gets back.
async fn approve(t: &T, page: &Page) -> Url {
    let shown = show(t, page).await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
    let reply = decide(t, page, "approve", &csrf(&shown.text())).await;
    assert_eq!(reply.status, StatusCode::FOUND, "{}", reply.text());
    reply.location()
}

async fn code(t: &T, env: &str) -> (String, String) {
    let resource = resource(env);
    let page = to_consent(t, &Ask::tool(&[&resource])).await;
    let back = approve(t, &page).await;
    assert!(back.as_str().starts_with(&format!("{CALLBACK}?")), "{back}");
    (query(&back)["code"].clone(), page.verifier)
}

async fn redeem(t: &T, code: &str, verifier: &str, resources: &[&str]) -> Reply {
    let mut form = vec![
        ("grant_type", "authorization_code"),
        ("client_id", TOOL),
        ("code", code),
        ("redirect_uri", CALLBACK),
        ("code_verifier", verifier),
    ];
    form.extend(resources.iter().map(|r| ("resource", *r)));
    t.post_form("/oauth/token", &form).await
}

async fn refresh(t: &T, token: &str, resources: &[&str]) -> Reply {
    let mut form = vec![
        ("grant_type", "refresh_token"),
        ("client_id", TOOL),
        ("refresh_token", token),
    ];
    form.extend(resources.iter().map(|r| ("resource", *r)));
    t.post_form("/oauth/token", &form).await
}

async fn claims(t: &T, access: &str, resource: &str) -> SessionClaims {
    let keys = t.store.published_keys(t.now()).await.unwrap();
    let find = |kid: &str| -> Option<PublicKey> { keys.iter().find(|k| k.kid == kid).cloned() };
    verify_for_resource(access, find, ISSUER, resource, t.now()).unwrap()
}

async fn codes(t: &T) -> i64 {
    // The CLI sign-in in `world` made one code too.
    sqlx::query_scalar("select count(*) from auth_codes where client_id <> $1")
        .bind(CLI)
        .fetch_one(t.store.pool())
        .await
        .unwrap()
}

fn invalid_grant() -> (u16, String) {
    (400, "invalid_grant".to_owned())
}

fn invalid_target() -> (u16, String) {
    (400, "invalid_target".to_owned())
}

#[tokio::test]
async fn a_token_is_for_one_environment_and_a_refresh_keeps_it() {
    let (t, ada) = world().await;
    let dev = resource("dev");
    let (code, verifier) = code(&t, "dev").await;
    let reply = redeem(&t, &code, &verifier, &[&dev]).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let first = tokens(&reply);
    let got = claims(&t, &first.access, &dev).await;
    assert_eq!(
        (got.aud.as_str(), got.client_id.as_str(), got.sub),
        (dev.as_str(), TOOL, ada.to_string())
    );
    // Left out at a refresh, it stays.
    let reply = refresh(&t, &first.refresh, &[]).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let second = tokens(&reply);
    assert_eq!(claims(&t, &second.access, &dev).await.aud, dev);
    let reply = refresh(&t, &second.refresh, &[&dev]).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
}

#[tokio::test]
async fn a_missing_or_wrong_resource_is_an_invalid_target() {
    let (t, _) = world().await;
    let dev = resource("dev");
    let (_, challenge) = pkce();
    let asks: [(&str, &[&str]); 5] = [
        ("none", &[]),
        ("two", &[&dev, &dev]),
        ("another origin", &["https://evil.test/env/dev/mcp"]),
        ("not an MCP endpoint", &["https://gw.test/env/dev/openai"]),
        ("Sekisho's own audience", &["sekisho"]),
    ];
    for (what, resources) in asks {
        let reply = authorize(&t, &Ask::tool(resources), &challenge).await;
        assert_eq!(reply.status, StatusCode::FOUND, "{what}");
        let back = reply.location();
        assert!(back.as_str().starts_with(&format!("{CALLBACK}?")), "{what}");
        let q = query(&back);
        assert_eq!(q["error"], "invalid_target", "{what}");
        assert_eq!(q["state"], "client-state", "{what}");
        assert_eq!(q["iss"], ISSUER, "{what}");
        assert!(!q.contains_key("code"), "{what}");
    }
    // The CLI can't ask for one.
    let cli = Ask {
        client: CLI,
        redirect: REDIRECT,
        resources: &[&dev],
    };
    let reply = authorize(&t, &cli, &challenge).await;
    assert_eq!(query(&reply.location())["error"], "invalid_target");
    let reply = t
        .post_form(
            "/oauth/device_authorization",
            &[("client_id", CLI), ("resource", &dev)],
        )
        .await;
    assert_eq!(reply.oauth_error(), invalid_target());

    // At the token endpoint it can't change.
    let elsewhere = resource("other");
    for resources in [vec![elsewhere.as_str()], vec![dev.as_str(), dev.as_str()]] {
        let (code, verifier) = code(&t, "dev").await;
        let reply = redeem(&t, &code, &verifier, &resources).await;
        assert_eq!(reply.oauth_error(), invalid_target(), "{resources:?}");
    }
    let (code, verifier) = code(&t, "dev").await;
    let first = tokens(&redeem(&t, &code, &verifier, &[]).await);
    let reply = refresh(&t, &first.refresh, &[&elsewhere]).await;
    assert_eq!(reply.oauth_error(), invalid_target());
    // Nothing was rotated by the refusal.
    assert_eq!(
        refresh(&t, &first.refresh, &[]).await.status,
        StatusCode::OK
    );
    // A CLI code or refresh token takes no resource either.
    let (code, verifier) = t.code(ada()).await;
    let reply = t
        .post_form(
            "/oauth/token",
            &[
                ("grant_type", "authorization_code"),
                ("client_id", CLI),
                ("code", &code),
                ("redirect_uri", REDIRECT),
                ("code_verifier", &verifier),
                ("resource", &dev),
            ],
        )
        .await;
    assert_eq!(reply.oauth_error(), invalid_target());
}

/// Servers to connect, as Task 8 will list them.
#[derive(Default)]
struct Servers {
    asked: Mutex<Vec<(Uuid, String)>>,
}

#[async_trait]
impl ConsentServers for Servers {
    async fn list(&self, user: Uuid, env: &EnvName) -> Result<Vec<ConsentServer>, StoreError> {
        self.asked.lock().unwrap().push((user, env.to_string()));
        Ok(vec![
            ConsentServer {
                label: "github".to_owned(),
                connected: false,
                scopes: vec!["repo".to_owned(), "read:org".to_owned()],
                connect_url: Some("https://sekisho.test/connect/abc".to_owned()),
            },
            ConsentServer {
                label: "<wiki>".to_owned(),
                connected: true,
                scopes: Vec::new(),
                connect_url: None,
            },
        ])
    }
}

fn with_servers(t: &mut T) -> Arc<Servers> {
    let servers = Arc::new(Servers::default());
    t.state.consent_servers = servers.clone();
    t.app = sekisho_auth::router(t.state.clone());
    servers
}

#[tokio::test]
async fn servers_are_connected_after_approval_and_the_code_comes_last() {
    let (mut t, ada) = world().await;
    let servers = with_servers(&mut t);
    let dev = resource("dev");
    let page = to_consent(&t, &Ask::tool(&[&dev])).await;
    assert_eq!(codes(&t).await, 0);
    assert!(!page.callback.cookies().contains("connect"));

    let approval = show(&t, &page).await;
    assert_page(&approval, "approval");
    assert!(!approval.text().contains("/connect/abc"));
    assert!(approval.header(header::SET_COOKIE).is_none());
    let token = csrf(&approval.text());
    let connect = format!("{}/connect", page.path);
    let early = t.get_with(&connect, &page.cookies).await;
    assert!(early.status.is_client_error(), "{}", early.status);
    assert!(!early.text().contains("github"));
    let early = decide(&t, &page, "continue", &token).await;
    assert!(early.status.is_client_error(), "{}", early.status);
    assert_eq!(codes(&t).await, 0);
    assert!(servers.asked.lock().unwrap().is_empty());

    let approved = decide(&t, &page, "approve", &token).await;
    assert_eq!(approved.status, StatusCode::FOUND, "{}", approved.text());
    assert_eq!(local_path(&approved.location()), connect);
    assert_eq!(codes(&t).await, 0);
    let listed = t.get_with(&connect, &page.cookies).await;
    assert_page(&listed, "connect");
    let html = listed.text();
    assert!(html.contains("https://sekisho.test/connect/abc"), "{html}");
    assert!(html.contains("repo") && html.contains("read:org"), "{html}");
    assert!(html.contains("&lt;wiki&gt;"), "{html}");
    assert!(html.contains("the server chooses"), "{html}");
    assert_eq!(
        servers.asked.lock().unwrap().last().unwrap(),
        &(ada, "dev".to_owned())
    );

    let again = decide(&t, &page, "approve", &token).await;
    assert!(again.status.is_client_error(), "a second approval");
    let token = csrf(&html);
    let done = decide(&t, &page, "continue", &token).await;
    assert_eq!(done.status, StatusCode::FOUND, "{}", done.text());
    let q = query(&done.location());
    assert_eq!(
        (q["state"].as_str(), q["iss"].as_str()),
        ("client-state", ISSUER)
    );
    assert!(q.contains_key("code"));
    let again = decide(&t, &page, "continue", &token).await;
    assert!(again.status.is_client_error(), "a second Continue");
    assert!(again.header(header::LOCATION).is_none());
    assert_eq!(codes(&t).await, 1);
}

#[tokio::test]
async fn a_page_takes_only_its_own_browser_and_form_in_time() {
    let (t, _) = world().await;
    let dev = resource("dev");
    let page = to_consent(&t, &Ask::tool(&[&dev])).await;
    let other = to_consent(&t, &Ask::tool(&[&dev])).await;
    let token = csrf(&show(&t, &page).await.text());

    let stolen = Page {
        cookies: other.cookies.clone(),
        path: page.path.clone(),
        verifier: String::new(),
        callback: t.get("/oauth/jwks").await,
    };
    for reply in [
        show(&t, &stolen).await,
        decide(&t, &stolen, "approve", &token).await,
        t.get(&page.path).await,
        t.post_form_with(&page.path, &[("decision", "approve")], &page.cookies)
            .await,
        decide(&t, &page, "approve", "another-token").await,
        decide(&t, &page, "maybe", &token).await,
    ] {
        assert!(reply.status.is_client_error(), "{}", reply.status);
        assert!(reply.header(header::LOCATION).is_none());
    }
    assert_eq!(codes(&t).await, 0);

    t.advance(Duration::minutes(10));
    let late = decide(&t, &page, "approve", &token).await;
    assert!(late.status.is_client_error(), "{}", late.status);
    assert!(show(&t, &page).await.status.is_client_error());
    assert_eq!(codes(&t).await, 0);
}

#[tokio::test]
async fn deny_ends_the_sign_in() {
    let (t, _) = world().await;
    let dev = resource("dev");
    let page = to_consent(&t, &Ask::tool(&[&dev])).await;
    let token = csrf(&show(&t, &page).await.text());
    let denied = decide(&t, &page, "deny", &token).await;
    assert_eq!(denied.status, StatusCode::FOUND);
    let back = denied.location();
    assert!(back.as_str().starts_with(&format!("{CALLBACK}?")), "{back}");
    let q = query(&back);
    assert_eq!(
        (q["error"].as_str(), q["state"].as_str(), q["iss"].as_str()),
        ("access_denied", "client-state", ISSUER)
    );
    assert!(
        decide(&t, &page, "approve", &token)
            .await
            .status
            .is_client_error()
    );
    assert_eq!(codes(&t).await, 0);
}

#[tokio::test]
async fn the_cookie_is_lax_and_host_bound_over_https() {
    for (issuer, prefix, secure) in [
        (ISSUER, "__Host-sekisho_consent_", "; Secure"),
        ("http://sekisho.test", "sekisho_consent_", ""),
    ] {
        let (mut t, _) = world().await;
        t.state.public_url = Url::parse(issuer).unwrap();
        t.app = sekisho_auth::router(t.state.clone());
        let (_, challenge) = pkce();
        let dev = resource("dev");
        let to_dex = authorize(&t, &Ask::tool(&[&dev]), &challenge).await;
        let callback = t
            .back_from_dex(&to_dex.location(), ada(), &to_dex.cookies())
            .await;
        let cookie = callback
            .headers
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|v| v.to_str().unwrap())
            .find(|c| c.contains("sekisho_consent_"))
            .unwrap_or_else(|| panic!("{issuer}: no cookie"));
        let (name, rest) = cookie.split_once('=').unwrap();
        assert!(name.starts_with(prefix), "{cookie}");
        let attributes = rest.split_once(';').unwrap().1;
        assert_eq!(
            attributes,
            format!(" Path=/; Max-Age=600; HttpOnly; SameSite=Lax{secure}")
        );
    }
}

/// A metadata document naming `redirects`, at `<base>/doc`.
async fn document(redirects: Value) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let id = format!("http://{}/doc", listener.local_addr().unwrap());
    let body = json!({
        "client_id": id,
        "client_name": "<script>",
        "redirect_uris": redirects,
    })
    .to_string();
    let app = Router::new().route("/doc", get(move || async move { body }));
    tokio::spawn(async move { axum::serve(listener, app).await });
    id
}

#[tokio::test]
async fn the_page_says_who_asks_and_where_the_answer_goes() {
    let (mut t, _) = world().await;
    t.state.mcp = Arc::new(McpSignIn::new(Vec::new(), true));
    t.app = sekisho_auth::router(t.state.clone());
    let settings = McpSettings {
        allowed_redirect_hosts: vec!["ide.example.com".to_owned()],
        metadata_document_hosts: None,
        dynamic_registration: true,
    };
    t.store.set_mcp_settings(&settings, t.now()).await.unwrap();
    let dev = resource("dev");
    const WARNING: &str = "Any program on this computer can claim to be it";

    let local = document(json!(["http://localhost/cb"])).await;
    let ask = Ask {
        client: &local,
        redirect: "http://localhost:7/cb",
        resources: &[&dev],
    };
    let html = show(&t, &to_consent(&t, &ask).await).await.text();
    assert!(html.contains("&lt;script&gt;"), "{html}");
    assert!(!html.contains("<script"), "{html}");
    assert!(html.contains("<strong>localhost</strong>"), "{html}");
    assert!(
        html.contains("dev") && html.contains("ada@example.com"),
        "{html}"
    );
    assert!(html.contains(WARNING), "{html}");
    assert!(html.contains("127.0.0.1"), "the document's host: {html}");
    assert!(html.contains("can&#39;t check the name"), "{html}");

    let mixed = document(json!(["http://localhost/cb", "https://ide.example.com/cb"])).await;
    let ask = Ask {
        client: &mixed,
        redirect: "https://ide.example.com/cb",
        resources: &[&dev],
    };
    let html = show(&t, &to_consent(&t, &ask).await).await.text();
    assert!(html.contains("<strong>ide.example.com</strong>"), "{html}");
    assert!(!html.contains(WARNING), "{html}");

    // A pre-registered tool has no document to name.
    let html = show(&t, &to_consent(&t, &Ask::tool(&[&dev])).await)
        .await
        .text();
    assert!(
        html.contains("Claude Code") && html.contains(WARNING),
        "{html}"
    );
    assert!(!html.contains("check the name"), "{html}");
}

#[tokio::test]
async fn an_unknown_environment_looks_like_one_that_is_not_yours() {
    let (t, _) = world().await;
    let mut pages = Vec::new();
    for env in ["other", "nowhere"] {
        let resource = resource(env);
        let page = to_consent(&t, &Ask::tool(&[&resource])).await;
        let shown = show(&t, &page).await;
        assert_eq!(shown.status, StatusCode::FORBIDDEN, "{env}");
        let html = shown.text();
        let token = csrf(&html);
        pages.push(
            html.replace(env, "ENV")
                .replace(&token, "TOKEN")
                .replace(page.path.rsplit('/').next().unwrap(), "ID"),
        );
        let approved = decide(&t, &page, "approve", &token).await;
        assert_eq!(approved.status, StatusCode::FORBIDDEN, "{env}");
        // The application can still be told.
        let denied = decide(&t, &page, "deny", &token).await;
        assert_eq!(query(&denied.location())["error"], "access_denied");
    }
    assert_eq!(pages[0], pages[1]);
    assert_eq!(codes(&t).await, 0);
}

#[tokio::test]
async fn losing_access_ends_it_at_the_exchange_and_at_a_refresh() {
    let (t, ada) = world().await;
    let (code_a, verifier_a) = code(&t, "dev").await;
    environment(&t, ada, "dev", "github/ops").await;
    let reply = redeem(&t, &code_a, &verifier_a, &[]).await;
    assert_eq!(reply.oauth_error(), invalid_grant());

    environment(&t, ada, "dev", "github/eng").await;
    let (code_b, verifier_b) = code(&t, "dev").await;
    let first = tokens(&redeem(&t, &code_b, &verifier_b, &[]).await);
    environment(&t, ada, "dev", "github/ops").await;
    let reply = refresh(&t, &first.refresh, &[]).await;
    assert_eq!(reply.oauth_error(), invalid_grant());

    // Both are recorded: the code's, which made no session, and the
    // refresh's, with its session.
    let session = claims(&t, &first.access, &resource("dev")).await.sid;
    let rows = t.audit_rows().await;
    let seen: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.event.as_str(),
                r.reason.as_deref().unwrap(),
                r.actor_id,
                r.credential_id.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("access.refused", "no_access", Some(ada), None),
            (
                "token.refresh_refused",
                "no_access",
                Some(ada),
                Some(session.as_str())
            ),
        ]
    );
    for row in &rows {
        for secret in [&code_a, &verifier_a, &code_b, &first.refresh, &first.access] {
            assert!(!row.text.contains(secret.as_str()), "{}", row.text);
        }
    }
}

/// `dev` gets a server that takes each person's own header.
async fn keyed_server(t: &T, owner: Uuid) {
    let source = SourceName::parse("tools").unwrap();
    let sb = t.state.secret_box.clone();
    t.store
        .add_source(
            &sb,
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
            owner,
        )
        .await
        .unwrap();
    let spec = McpServerSpec {
        description: "Takes your key.".into(),
        runtime: McpRuntime::Remote {
            url: "https://keyed.example.com/mcp".into(),
        },
        config: vec![ConfigField {
            key: "X-API-KEY".into(),
            name: "API key".into(),
            description: "Your key.".into(),
            required: true,
            sensitive: true,
            value: None,
            target: ConfigTarget::Header,
            prefix: None,
        }],
        tool_preview: Vec::new(),
        unsupported_tools: Vec::new(),
        static_oauth: false,
        oauth_scopes: None,
        sign_in: Default::default(),
        instructions: Default::default(),
    };
    let entry = CheckedEntry {
        kind: EntryKind::McpServer,
        name: EntryName::parse("keyed").unwrap(),
        path: "keyed.yaml".into(),
        spec: EntrySpec::McpServer(spec),
        files: Vec::new(),
    };
    let now = time::OffsetDateTime::now_utc();
    t.store
        .record_sync(
            &sb,
            &source,
            SyncRecord {
                settings_at: None,
                commit: Some("c1".into()),
                started_at: now,
                finished_at: now,
                outcome: SyncOutcome::Ok(SyncFound {
                    entries: vec![FoundEntry::from_checked(entry)],
                    refused: Vec::new(),
                    warnings: Vec::new(),
                    vmcps: Vec::new(),
                    environments: Value::Null,
                }),
            },
            now + Duration::hours(1),
        )
        .await
        .unwrap();
    let spec = EnvironmentSpec {
        access_groups: vec!["github/eng".to_owned()],
        mcp_servers: vec![McpServerUse {
            server: EntryRef::parse("keyed").unwrap(),
            tools: None,
            scopes: None,
        }],
        ..EnvironmentSpec::new(EnvName::parse("dev").unwrap())
    };
    t.store.upsert_environment(spec, owner).await.unwrap();
}

#[tokio::test]
async fn a_person_connects_a_server_while_approving_and_comes_back() {
    let (mut t, user) = world().await;
    keyed_server(&t, user).await;
    t.state.consent_servers = Arc::new(EnvironmentServers(t.state.connections.clone()));
    t.app = sekisho_auth::router(t.state.clone());
    let resource = resource("dev");
    let page = to_consent(&t, &Ask::tool(&[&resource])).await;
    let shown = show(&t, &page).await;
    let approved = decide(&t, &page, "approve", &csrf(&shown.text())).await;
    assert_eq!(approved.status, StatusCode::FOUND, "{}", approved.text());
    let connect_page = local_path(&approved.location());
    let listed = t.get_with(&connect_page, &page.cookies).await.text();
    let link = listed
        .split_once("<a href=\"")
        .unwrap_or_else(|| panic!("no Connect link: {listed}"))
        .1
        .split('"')
        .next()
        .unwrap();
    let link = Url::parse(link).unwrap();
    assert!(link.path().starts_with("/connect/"), "{link}");

    let to_dex = t
        .get_with(&format!("{}?{}", link.path(), link.query().unwrap()), "")
        .await;
    assert_eq!(to_dex.status, StatusCode::FOUND, "{}", to_dex.text());
    let to_form = t
        .back_from_dex(&to_dex.location(), ada(), &to_dex.cookies())
        .await;
    assert_eq!(to_form.status, StatusCode::FOUND, "{}", to_form.text());
    let form_path = local_path(&to_form.location());
    let form = t.get_with(&form_path, &to_form.cookies()).await;
    let saved = t
        .post_form_with(
            &form_path,
            &[("csrf", &csrf(&form.text())), ("value", "my-key")],
            &to_form.cookies(),
        )
        .await;
    assert_eq!(saved.status, StatusCode::FOUND, "{}", saved.text());
    assert_eq!(local_path(&saved.location()), connect_page);

    let again = t.get_with(&connect_page, &page.cookies).await.text();
    assert!(again.contains(": connected"), "{again}");
    let done = decide(
        &t,
        &Page {
            path: page.path.clone(),
            cookies: page.cookies.clone(),
            verifier: page.verifier.clone(),
            callback: page.callback,
        },
        "continue",
        &csrf(&again),
    )
    .await;
    assert_eq!(done.status, StatusCode::FOUND, "{}", done.text());
    let code = query(&done.location())["code"].clone();
    let tokens = redeem(&t, &code, &page.verifier, &[&resource]).await;
    let access = tokens.json()["access_token"].as_str().unwrap().to_owned();
    assert_eq!(claims(&t, &access, &resource).await.aud, resource);
}
