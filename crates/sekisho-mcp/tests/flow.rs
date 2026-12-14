//! Connecting: the link, the redirect, the answer, and what is refused.

mod common;
#[path = "common/world.rs"]
mod world;

use sekisho_core::secret::Secret;
use sekisho_mcp::flow::{self, Answer};
use sekisho_mcp::{ConnectError, Upstream, upstream_token};
use sekisho_testkit::upstream_oauth::Refusal;
use world::{env, world};

const A: &str = "/mcp/a/auth-oauth/scope-read";

fn plain(_: &mut sekisho_catalog::model::McpServerSpec) {}

async fn token(w: &world::World) -> Option<String> {
    match upstream_token(&w.state, &w.key("a").await).await {
        Upstream::Token(t) => Some(t.expose().to_owned()),
        _ => None,
    }
}

#[tokio::test]
async fn connecting_gets_a_token_the_server_takes() {
    let w = world(vec![("a", A.into(), &plain)], true).await;
    let (started, answer) = w.authorize("a").await;
    let query: std::collections::HashMap<_, _> =
        started.location.query_pairs().into_owned().collect();
    assert_eq!(query["resource"], format!("{}{A}", w.mock));
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(
        query["redirect_uri"],
        "http://sekisho.test/connect/callback"
    );
    flow::finish(&w.state, &answer, Some(&started.browser))
        .await
        .unwrap();
    let token = token(&w).await.unwrap();
    assert!(matches!(
        w.oauth.check(&token, &format!("{}{A}", w.mock), &[]),
        Ok(())
    ));
    // The state works once.
    let again = flow::finish(&w.state, &answer, Some(&started.browser)).await;
    assert!(matches!(again, Err(ConnectError::Gone)), "{again:?}");
}

#[tokio::test]
async fn another_browser_or_a_wrong_issuer_is_refused() {
    let w = world(vec![("a", A.into(), &plain)], true).await;
    type Change = fn(&mut Answer, &mut Option<String>);
    let changes: [Change; 4] = [
        |_, cookie| *cookie = Some("another".into()),
        |_, cookie| *cookie = None,
        |answer, _| answer.iss = Some("https://evil.example.com".into()),
        // The server says it sends iss.
        |answer, _| answer.iss = None,
    ];
    for change in changes {
        let (started, mut answer) = w.authorize("a").await;
        let mut cookie = Some(started.browser.clone());
        change(&mut answer, &mut cookie);
        flow::finish(&w.state, &answer, cookie.as_deref())
            .await
            .unwrap_err();
        assert_eq!(token(&w).await, None);
    }
    // After a mismatch nothing of the answer is shown, not even its error.
    let (started, mut answer) = w.authorize("a").await;
    answer.iss = Some("https://evil.example.com".into());
    answer.error = Some("secret-detail".into());
    let refused = flow::finish(&w.state, &answer, Some(&started.browser))
        .await
        .unwrap_err();
    assert!(!refused.to_string().contains("secret-detail"), "{refused}");
}

#[tokio::test]
async fn a_token_beyond_the_cap_is_revoked_and_not_kept() {
    let capped = |s: &mut sekisho_catalog::model::McpServerSpec| {
        s.oauth_scopes = Some(vec!["read".into()]);
    };
    let w = world(vec![("a", A.into(), &capped)], true).await;
    w.control(serde_json::json!({ "grantScope": "read admin" }))
        .await;
    let (started, answer) = w.authorize("a").await;
    let refused = flow::finish(&w.state, &answer, Some(&started.browser)).await;
    assert!(
        matches!(&refused, Err(ConnectError::BeyondCap(b)) if b.refused == ["admin"]),
        "{refused:?}"
    );
    assert_eq!(token(&w).await, None);
    // The mock's first access token, revoked.
    for n in 1..9 {
        let check = w
            .oauth
            .check(&format!("at-{n}"), &format!("{}{A}", w.mock), &[]);
        assert!(matches!(check, Err(Refusal::Invalid)), "at-{n}");
    }
}

#[tokio::test]
async fn an_admins_client_goes_only_to_its_issuer() {
    let w = world(vec![("a", A.into(), &plain)], true).await;
    let entry = w.store.remote_servers().await.unwrap().remove(0).key;
    w.store
        .set_admin_oauth_client(
            &w.sb,
            &entry,
            "https://old.example.com",
            "admin-client",
            &Secret::new("top-secret"),
        )
        .await
        .unwrap();
    let (url, _) = sekisho_mcp::connect_link(&w.state, w.user, &env(), "a", None)
        .await
        .unwrap();
    let token = url.path().rsplit('/').next().unwrap();
    let link = w
        .store
        .connect_link(token, time::OffsetDateTime::now_utc())
        .await
        .unwrap()
        .unwrap();
    let refused = flow::start(
        &w.state,
        &link,
        sekisho_core::keys::hash_secret(token),
        None,
    )
    .await
    .unwrap_err();
    let message = refused.to_string();
    assert!(message.contains("https://old.example.com"), "{message}");
    assert!(message.contains("admin"), "{message}");
    assert!(!message.contains("top-secret"), "{message}");
}

#[tokio::test]
async fn a_private_authorization_server_needs_the_sources_permission() {
    let w = world(vec![("a", A.into(), &plain)], false).await;
    let (url, _) = sekisho_mcp::connect_link(&w.state, w.user, &env(), "a", None)
        .await
        .unwrap();
    let token = url.path().rsplit('/').next().unwrap();
    let link = w
        .store
        .connect_link(token, time::OffsetDateTime::now_utc())
        .await
        .unwrap()
        .unwrap();
    let refused = flow::start(
        &w.state,
        &link,
        sekisho_core::keys::hash_secret(token),
        None,
    )
    .await
    .unwrap_err();
    assert!(
        refused.to_string().contains("allow_private_network"),
        "{refused}"
    );
}

#[tokio::test]
async fn two_people_at_once_register_one_client() {
    let w = world(vec![("a", A.into(), &plain)], true).await;
    let server = w.store.remote_servers().await.unwrap().remove(0);
    let url = url::Url::parse(&server.url).unwrap();
    let found = sekisho_mcp::discovery::discover(&w.state.outbound, &url, true, None)
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        sekisho_mcp::clients::client_for(&w.state, &server, &found),
        sekisho_mcp::clients::client_for(&w.state, &server, &found),
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a, b);
    // The mock numbers its clients: only one was made.
    assert_eq!(a.client_id, "client-1");
    let (c, _) = w.authorize("a").await;
    assert!(c.location.query().unwrap().contains("client_id=client-1"));
}

#[test]
fn sekishos_own_documents_list_the_refresh_grant() {
    let url = url::Url::parse("https://sekisho.example.com").unwrap();
    for document in [
        sekisho_mcp::clients::metadata_document(&url),
        sekisho_mcp::clients::registration(&url),
    ] {
        assert_eq!(
            document["grant_types"],
            serde_json::json!(["authorization_code", "refresh_token"])
        );
        assert_eq!(
            document["redirect_uris"],
            serde_json::json!(["https://sekisho.example.com/connect/callback"])
        );
    }
    assert_eq!(
        sekisho_mcp::clients::metadata_document(&url)["client_id"],
        "https://sekisho.example.com/oauth/mcp-client.json"
    );
}

const NOTES: &str = "/mcp/notes/auth-oauth";

/// Two catalog entries can name one URL. A connection belongs to one of them,
/// so nothing it holds — the connected flag, the scopes it wants or the ones
/// it was given — counts for the other.
#[tokio::test]
async fn two_entries_at_one_url_keep_their_connections_apart() {
    let w = world(
        vec![("a", NOTES.into(), &plain), ("b", NOTES.into(), &plain)],
        true,
    )
    .await;
    w.control(serde_json::json!({ "grantScope": "write" }))
        .await;
    w.connect("a").await;
    let a = w.key("a").await;
    assert!(
        w.store
            .want_scopes(&a, &["admin".to_owned()])
            .await
            .unwrap()
    );
    let held = w.store.connections(w.user).await.unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].scopes, ["write"]);
    assert_eq!(held[0].wanted_scopes, ["admin"]);

    // Connected is a's alone.
    let env_id = w.store.get_environment(&env()).await.unwrap().id;
    let servers = w
        .store
        .env_servers(&[env_id])
        .await
        .unwrap()
        .remove(&env_id)
        .unwrap()
        .unwrap();
    let server = |name: &str| servers.iter().find(|s| s.target == name).unwrap();
    assert!(sekisho_mcp::is_connected(&held, server("a")));
    assert!(!sekisho_mcp::is_connected(&held, server("b")));

    // b's link doesn't ask for what a wants...
    let (url, _) = sekisho_mcp::connect_link(&w.state, w.user, &env(), "b", None)
        .await
        .unwrap();
    let token = url.path().rsplit('/').next().unwrap();
    let link = w
        .store
        .connect_link(token, time::OffsetDateTime::now_utc())
        .await
        .unwrap()
        .unwrap();
    assert!(link.wanted_scopes.is_empty(), "{:?}", link.wanted_scopes);

    // ...and its sign-in doesn't ask for what a was given.
    let started = flow::start(
        &w.state,
        &link,
        sekisho_core::keys::hash_secret(token),
        None,
    )
    .await
    .unwrap();
    let query: std::collections::HashMap<_, _> =
        started.location.query_pairs().into_owned().collect();
    assert!(
        !query.get("scope").is_some_and(|s| s.contains("write")),
        "{query:?}"
    );
}
