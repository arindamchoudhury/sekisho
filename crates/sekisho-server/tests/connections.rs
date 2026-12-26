//! People connect their accounts to MCP servers (D258–D260): the API, and
//! the browser's trip through Dex and the server's own sign-in.

mod common;

use common::*;
use sekisho_auth::dex::DexIdentity;
use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{
    CheckedEntry, ConfigField, ConfigTarget, EntrySpec, McpRuntime, McpServerSpec, SignIn,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::audit::AuditContext;
use sekisho_core::names::EnvName;
use sekisho_store::{EnvironmentSpec, FoundEntry, NewSource, SyncFound, SyncOutcome, SyncRecord};
use sekisho_testkit::upstream_oauth::OAuth;
use sekisho_testkit::{mcp_server, upstream_oauth};
use serde_json::{Value, json};
use time::OffsetDateTime;
use url::Url;

const OWNER: &str = "admin@example.com";
const VALUE: &str = "my-own-api-key-1234";

fn entry(name: &str, url: String, sign_in: SignIn, config: Vec<ConfigField>) -> CheckedEntry {
    CheckedEntry {
        kind: EntryKind::McpServer,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::McpServer(McpServerSpec {
            description: format!("The {name} server."),
            runtime: McpRuntime::Remote { url },
            config,
            tool_preview: Vec::new(),
            unsupported_tools: Vec::new(),
            static_oauth: false,
            oauth_scopes: None,
            sign_in,
            instructions: Default::default(),
        }),
        files: Vec::new(),
    }
}

/// `dev` with a server that signs people in and one that takes their header.
async fn world() -> (TestApp, String) {
    let t = app().await;
    let oauth = OAuth::default();
    let mock = mcp_server::router(oauth.clone()).merge(upstream_oauth::router(oauth));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });

    let source = SourceName::parse("tools").unwrap();
    t.store
        .add_source(
            &t.sb,
            NewSource {
                name: source.clone(),
                kind: SourceKind::Catalog,
                url: SourceUrl::parse("https://git.example.com/tools.git", false).unwrap(),
                git_ref: None,
                folder: Folder::default(),
                username: None,
                token: None,
                allow_private_network: true,
            },
            t.owner,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let key = ConfigField {
        key: "X-API-KEY".into(),
        name: "API key".into(),
        description: "Your key.".into(),
        required: true,
        sensitive: true,
        value: None,
        target: ConfigTarget::Header,
        prefix: None,
    };
    let entries = vec![
        entry(
            "oauth",
            format!("{base}/mcp/a/auth-oauth"),
            SignIn::Oauth,
            Vec::new(),
        ),
        entry("keyed", format!("{base}/mcp/b"), SignIn::Auto, vec![key]),
    ];
    let now = OffsetDateTime::now_utc();
    t.store
        .record_sync(
            &t.sb,
            &source,
            SyncRecord {
                settings_at: None,
                commit: Some("c1".into()),
                started_at: now,
                finished_at: now,
                outcome: SyncOutcome::Ok(SyncFound {
                    entries: entries.into_iter().map(FoundEntry::from_checked).collect(),
                    refused: Vec::new(),
                    warnings: Vec::new(),
                    vmcps: Vec::new(),
                    environments: serde_json::Value::Null,
                }),
            },
            now + time::Duration::hours(1),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    t.store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into()],
                mcp_servers: ["oauth", "keyed"]
                    .map(|name| McpServerUse {
                        server: EntryRef::parse(name).unwrap(),
                        tools: None,
                        scopes: None,
                    })
                    .into(),
                ..EnvironmentSpec::new(EnvName::parse("dev").unwrap())
            },
            t.owner,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    (t, base)
}

/// An admin's client, since the mock can't fetch a metadata document from
/// `sekisho.test`.
async fn admins_client(t: &TestApp, mock: &str) {
    let registered: serde_json::Value = t
        .http
        .post(format!("{mock}/upstream-oauth/register"))
        .json(&json!({ "redirect_uris": [format!("{ISSUER}/connect/callback")] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let set = t
        .admin(
            "PUT",
            "/api/v1/catalog/mcp-servers/tools/oauth/oauth-client",
            Some(json!({
                "issuer": format!("{mock}/upstream-oauth"),
                "client_id": registered["client_id"],
                "client_secret": "unused",
            })),
        )
        .await;
    assert_eq!(set.status, 200, "{}", set.text);
}

/// What a browser got.
struct Got {
    status: u16,
    location: Option<Url>,
    cookies: String,
    headers: reqwest::header::HeaderMap,
    text: String,
}

async fn read(request: reqwest::RequestBuilder) -> Got {
    let response = request.send().await.unwrap();
    let headers = response.headers().clone();
    let cookies = headers
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|v| v.split(';').next())
        .filter(|v| !v.ends_with('='))
        .collect::<Vec<_>>()
        .join("; ");
    Got {
        status: response.status().as_u16(),
        location: headers
            .get("location")
            .and_then(|v| Url::parse(v.to_str().unwrap()).ok()),
        cookies,
        headers,
        text: response.text().await.unwrap(),
    }
}

/// Follows a URL, rewriting Sekisho's public one to the test listener.
async fn get(t: &TestApp, url: &str, cookies: &str) -> Got {
    let url = url.replace(ISSUER, &t.base);
    read(t.http.get(url).header("cookie", cookies)).await
}

/// Opens a connect link and signs `email` in at Dex.
async fn open(t: &TestApp, link: &str, email: &str) -> Got {
    let to_dex = get(t, link, "").await;
    assert_eq!(to_dex.status, 302, "{}", to_dex.text);
    let state = to_dex
        .location
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "state")
        .unwrap()
        .1
        .into_owned();
    let code = format!("code-{}", sekisho_core::keys::random_secret());
    t.dex.add_code(
        &code,
        DexIdentity {
            subject: format!("test|{email}"),
            email: email.into(),
            email_verified: true,
            name: "someone".into(),
            groups: vec!["eng".into()],
            connector_id: "github".into(),
            connector_user_id: email.into(),
            refresh_token: Some("dex-refresh".into()),
        },
    );
    let back = format!("{ISSUER}/oauth/callback?code={code}&state={state}");
    get(t, &back, &to_dex.cookies).await
}

async fn link(t: &TestApp, server: &str) -> String {
    let r = t
        .admin(
            "POST",
            "/api/v1/me/connections",
            Some(json!({ "environment": "dev", "server": server })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert!(r.body["expires_at"].is_string(), "{}", r.text);
    let url = r.body["url"].as_str().unwrap().to_owned();
    assert!(url.starts_with(&format!("{ISSUER}/connect/")), "{url}");
    url
}

async fn connections(t: &TestApp) -> serde_json::Value {
    let r = t.admin("GET", "/api/v1/me/connections", None).await;
    assert_eq!(r.status, 200, "{}", r.text);
    r.body
}

/// An environment's servers that sign people in, with the caller's
/// connection to each.
async fn in_env(t: &TestApp, token: Option<&str>) -> common::Reply {
    let path = "/api/v1/me/environments/dev/connections";
    match token {
        Some(token) => t.by(token, "GET", path, None).await,
        None => t.admin("GET", path, None).await,
    }
}

#[tokio::test]
async fn a_person_connects_through_dex_and_the_server_then_disconnects() {
    let (t, mock) = world().await;
    admins_client(&t, &mock).await;
    let before = in_env(&t, None).await;
    assert_eq!(before.status, 200, "{}", before.text);
    assert_eq!(
        before.body,
        json!([
            {"server": "keyed", "source": "tools", "url": format!("{mock}/mcp/b"), "connection": null},
            {"server": "oauth", "source": "tools", "url": format!("{mock}/mcp/a/auth-oauth"), "connection": null},
        ])
    );
    let (_, outsider) = t.sign_in("outsider@example.com", &["sales"]).await;
    assert_eq!(in_env(&t, Some(&outsider)).await.status, 404);
    let url = link(&t, "oauth").await;
    let to_server = open(&t, &url, OWNER).await;
    assert_eq!(to_server.status, 302, "{}", to_server.text);
    let authorize = to_server.location.clone().unwrap();
    let at_server = get(&t, authorize.as_str(), "").await;
    let answer = at_server
        .location
        .unwrap_or_else(|| panic!("{authorize}: {}", at_server.text));
    assert!(
        answer
            .as_str()
            .starts_with(&format!("{ISSUER}/connect/callback?"))
    );

    let done = get(&t, answer.as_str(), &to_server.cookies).await;
    assert_eq!(done.status, 200, "{}", done.text);
    assert!(done.text.contains("Connected"), "{}", done.text);
    assert_eq!(
        get(&t, answer.as_str(), &to_server.cookies).await.status,
        400
    );
    assert_eq!(get(&t, &url, "").await.status, 400);

    let list = connections(&t).await;
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list[0]["server"], "oauth");
    assert_eq!(list[0]["source"], "tools");
    assert_eq!(list[0]["needs_sign_in"], false);
    assert!(!list.to_string().contains("token"), "{list}");
    let after = in_env(&t, None).await.body;
    assert_eq!(after[0]["connection"], Value::Null, "{after}");
    assert_eq!(after[1]["server"], "oauth");
    assert_eq!(after[1]["connection"]["id"], list[0]["id"]);
    assert_eq!(after[1]["connection"]["needs_sign_in"], false);

    // Only one's own.
    let id = list[0]["id"].as_str().unwrap().to_owned();
    let (_, other) = t.sign_in("other@example.com", &["eng"]).await;
    let path = format!("/api/v1/me/connections/{id}");
    assert_eq!(t.by(&other, "DELETE", &path, None).await.status, 404);
    let gone = t.admin("DELETE", &path, None).await;
    assert_eq!(gone.status, 200, "{}", gone.text);
    assert_eq!(gone.body, json!({ "revoked": true }));
    assert_eq!(t.admin("DELETE", &path, None).await.status, 404);
    assert_eq!(connections(&t).await, json!([]));

    // They connected in the browser, and disconnected from their session.
    let about = json!({"server": "oauth@tools", "url": format!("{mock}/mcp/a/auth-oauth")});
    let connected = t.events("account.connected").await;
    assert_eq!(connected.len(), 1, "{connected:#?}");
    assert_eq!(connected[0].credential_id, None);
    let ended = t.events("account.disconnected").await;
    assert_eq!(ended.len(), 1, "{ended:#?}");
    assert_eq!(ended[0].reason.as_deref(), Some("by_person"));
    assert_eq!(ended[0].credential_id, Some(t.session_of(t.owner).await));
    for row in [&connected[0], &ended[0]] {
        assert_eq!(row.actor_id, Some(t.owner));
        assert_eq!(row.target_id, Some(t.owner.to_string()));
        assert_eq!(row.target_name.as_deref(), Some(OWNER));
        let details: Value = serde_json::from_str(&row.details).unwrap();
        for field in ["server", "url"] {
            assert_eq!(details[field], about[field], "{details}");
        }
    }
    // The replayed answer is a refusal; the used link's page is only gone.
    let refused = t.events("account.connect_refused").await;
    assert!(
        refused
            .iter()
            .all(|r| r.reason.as_deref() == Some("expired") && r.actor_kind == "anonymous"),
        "{refused:#?}"
    );
    assert!(!refused.is_empty());
}

/// A connection an admin's change ends is recorded as theirs, about the
/// person whose account it was.
#[tokio::test]
async fn connections_an_admin_ends_name_the_admin_and_the_person() {
    let (t, mock) = world().await;
    let (ada, token) = t.sign_in("ada@example.com", &["eng"]).await;
    for (reason, path) in [
        (
            "client_removed",
            "/api/v1/catalog/mcp-servers/tools/oauth/oauth-client",
        ),
        ("no_environment", "/api/v1/environments/dev"),
    ] {
        admins_client(&t, &mock).await;
        let made = t
            .by(
                &token,
                "POST",
                "/api/v1/me/connections",
                Some(json!({ "environment": "dev", "server": "oauth" })),
            )
            .await;
        assert_eq!(made.status, 200, "{}", made.text);
        let to_server = open(&t, made.body["url"].as_str().unwrap(), "ada@example.com").await;
        let at_server = get(&t, to_server.location.unwrap().as_str(), "").await;
        let done = get(&t, at_server.location.unwrap().as_str(), &to_server.cookies).await;
        assert_eq!(done.status, 200, "{}", done.text);

        let gone = t.admin("DELETE", path, None).await;
        assert_eq!(gone.status, 204, "{}", gone.text);
        let rows = t.events("account.disconnected").await;
        let row = rows.last().unwrap();
        assert_eq!(row.reason.as_deref(), Some(reason), "{rows:#?}");
        assert_eq!(row.actor_id, Some(t.owner));
        assert_eq!(row.credential_id, Some(t.session_of(t.owner).await));
        assert_eq!(row.target_id, Some(ada.to_string()));
        assert_eq!(row.target_name.as_deref(), Some("ada@example.com"));
    }
    assert_eq!(t.events("account.disconnected").await.len(), 2);
}

#[tokio::test]
async fn a_forwarded_link_stores_nothing_and_is_used_up() {
    let (t, _) = world().await;
    for server in ["oauth", "keyed"] {
        let url = link(&t, server).await;
        let refused = open(&t, &url, "mallory@example.com").await;
        assert_eq!(refused.status, 403, "{}", refused.text);
        assert!(!refused.text.contains(OWNER), "{}", refused.text);
        assert!(refused.location.is_none());
        assert_eq!(get(&t, &url, "").await.status, 400);
    }
    assert_eq!(connections(&t).await, json!([]));
    // One row, by whoever opened it, about whoever it was for.
    let mut refused = t.events("account.connect_refused").await;
    refused.retain(|r| r.reason.as_deref() == Some("wrong_person"));
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert_eq!(refused[0].count, 2);
    assert_eq!(
        refused[0].actor_name.as_deref(),
        Some("mallory@example.com")
    );
    assert_eq!(refused[0].target_id, Some(t.owner.to_string()));
}

#[tokio::test]
async fn a_personal_header_is_typed_into_sekishos_own_form() {
    let (t, _) = world().await;
    let url = link(&t, "keyed").await;
    let to_form = open(&t, &url, OWNER).await;
    assert_eq!(to_form.status, 302, "{}", to_form.text);
    let form_url = to_form.location.clone().unwrap().to_string();
    assert_eq!(form_url, format!("{url}/header"));
    assert!(
        to_form.cookies.contains("sekisho_header"),
        "{}",
        to_form.cookies
    );
    let set = to_form.headers["set-cookie"].to_str().unwrap();
    assert!(set.contains("SameSite=Lax"), "{set}");

    let form = get(&t, &form_url, &to_form.cookies).await;
    assert_eq!(form.status, 200, "{}", form.text);
    assert!(form.text.contains("X-API-KEY"), "{}", form.text);
    assert!(form.text.contains("autocomplete=\"off\""), "{}", form.text);
    assert_eq!(form.headers["cache-control"], "no-store");
    let csp = form.headers["content-security-policy"].to_str().unwrap();
    assert!(csp.contains("frame-ancestors 'none'"), "{csp}");
    // Without the cookie there is no form.
    assert_eq!(get(&t, &form_url, "").await.status, 400);
    let csrf = form
        .text
        .split_once("name=\"csrf\" value=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap()
        .to_owned();

    let post = |csrf: String, value: String| {
        let request = t
            .http
            .post(form_url.replace(ISSUER, &t.base))
            .header("cookie", &to_form.cookies)
            .form(&[("csrf", csrf), ("value", value)]);
        read(request)
    };
    assert_eq!(post("wrong".into(), VALUE.into()).await.status, 403);
    for bad in ["", "é-secret", "a\nb", &"x".repeat(4097)] {
        let refused = post(csrf.clone(), bad.to_owned()).await;
        assert_eq!(refused.status, 400, "{bad:?}");
        assert!(bad.is_empty() || !refused.text.contains(bad));
    }
    assert_eq!(connections(&t).await, json!([]));
    let saved = post(csrf.clone(), VALUE.into()).await;
    assert_eq!(saved.status, 200, "{}", saved.text);
    assert!(!saved.text.contains(VALUE));
    assert_eq!(connections(&t).await[0]["server"], "keyed");
    assert_eq!(post(csrf, VALUE.into()).await.status, 400);
    assert_eq!(get(&t, &url, "").await.status, 400);
    let sealed: Vec<u8> = sqlx::query_scalar("select access_ciphertext from mcp_connections")
        .fetch_one(t.store.pool())
        .await
        .unwrap();
    assert!(!sealed.windows(VALUE.len()).any(|w| w == VALUE.as_bytes()));
}

#[tokio::test]
async fn an_issuer_with_credentials_is_refused() {
    let (t, _) = world().await;
    let path = "/api/v1/catalog/mcp-servers/tools/oauth/oauth-client";
    let put = async |issuer: &str| {
        let client = json!({
            "issuer": issuer, "client_id": "abc", "client_secret": "s3cret-value"
        });
        t.admin("PUT", path, Some(client)).await
    };
    for issuer in [
        "https://ada@as.example.com",
        "https://ada:hunter2@as.example.com",
        "https://:hunter2@as.example.com",
        "https://as.example.com?key=hunter2",
        "https://as.example.com/#hunter2",
        "https://as.example.com:hunter2",
    ] {
        let refused = put(issuer).await;
        assert_eq!(refused.status, 400, "{issuer}: {}", refused.text);
        assert!(!refused.text.contains("hunter2"), "{}", refused.text);
    }
    assert!(t.events("mcp_client.set").await.is_empty());
    assert!(
        t.audit_rows()
            .await
            .iter()
            .all(|r| !r.text.contains("hunter2"))
    );

    // One that is fine is kept as typed, since issuers are compared as text.
    for issuer in ["https://AS.example.com", "https://as.example.com/t/one/"] {
        let set = put(issuer).await;
        assert_eq!(set.status, 200, "{}", set.text);
        let rows = t.events("mcp_client.set").await;
        let row = rows.last().unwrap();
        assert_eq!(row.after.as_ref().unwrap()["issuer"], issuer);
        assert_eq!(row.actor_id, Some(t.owner));
        assert!(!row.text.contains("s3cret-value"), "{}", row.text);
    }
}

#[tokio::test]
async fn keys_and_other_environments_are_refused_and_admins_set_clients() {
    let (t, _) = world().await;
    let key = t.owners_key("dev", "ci").await;
    let key = key.body["token"].as_str().unwrap();
    assert_eq!(
        t.by(key, "GET", "/api/v1/me/connections", None)
            .await
            .status,
        401
    );
    let (_, ops) = t.sign_in("ops@example.com", &["ops"]).await;
    let body = |env: &str| Some(json!({ "environment": env, "server": "oauth" }));
    let hidden = t
        .by(&ops, "POST", "/api/v1/me/connections", body("dev"))
        .await;
    let absent = t
        .by(&ops, "POST", "/api/v1/me/connections", body("nope"))
        .await;
    assert_eq!((hidden.status, absent.status), (404, 404));
    assert_eq!(hidden.text, absent.text);

    let path = "/api/v1/catalog/mcp-servers/tools/oauth/oauth-client";
    let client = json!({
        "issuer": "https://as.example.com", "client_id": "abc", "client_secret": "s3cret-value"
    });
    assert_eq!(
        t.by(&ops, "PUT", path, Some(client.clone())).await.status,
        403
    );
    let set = t.admin("PUT", path, Some(client)).await;
    assert_eq!(set.status, 200, "{}", set.text);
    assert!(!set.text.contains("s3cret-value"), "{}", set.text);
    assert_eq!(t.admin("DELETE", path, None).await.status, 204);

    let document = get(&t, &format!("{ISSUER}/oauth/mcp-client.json"), "").await;
    assert_eq!(document.status, 200, "{}", document.text);
    assert!(document.text.contains("/connect/callback"));
}
