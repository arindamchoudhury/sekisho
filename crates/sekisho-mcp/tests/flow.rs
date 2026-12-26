//! Connecting: the link, the redirect, the answer, and what is refused.

mod common;
#[path = "common/world.rs"]
mod world;

use sekisho_core::audit::{Actor, AuditContext, REASONS};
use sekisho_core::secret::Secret;
use sekisho_mcp::flow::{self, Answer};
use sekisho_mcp::{ConnectError, Upstream, upstream_token};
use sekisho_store::audit::AuditWriter;
use sekisho_testkit::audit::AuditRow;
use sekisho_testkit::upstream_oauth::Refusal;
use serde_json::{Value, json};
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
    flow::finish(
        &w.state,
        &answer,
        Some(&started.browser),
        &AuditContext::system(),
    )
    .await
    .unwrap();
    let token = token(&w).await.unwrap();
    assert!(matches!(
        w.oauth.check(&token, &format!("{}{A}", w.mock), &[]),
        Ok(())
    ));
    // The state works once.
    let again = flow::finish(
        &w.state,
        &answer,
        Some(&started.browser),
        &AuditContext::system(),
    )
    .await;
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
        flow::finish(
            &w.state,
            &answer,
            cookie.as_deref(),
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
        assert_eq!(token(&w).await, None);
    }
    // After a mismatch nothing of the answer is shown, not even its error.
    let (started, mut answer) = w.authorize("a").await;
    answer.iss = Some("https://evil.example.com".into());
    answer.error = Some("secret-detail".into());
    let refused = flow::finish(
        &w.state,
        &answer,
        Some(&started.browser),
        &AuditContext::system(),
    )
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
    w.control(json!({ "grantScope": "read admin" })).await;
    let (started, answer) = w.authorize("a").await;
    let refused = flow::finish(
        &w.state,
        &answer,
        Some(&started.browser),
        &AuditContext::system(),
    )
    .await;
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
            &AuditContext::system(),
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
        &AuditContext::system(),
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
        &AuditContext::system(),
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
            json!(["authorization_code", "refresh_token"])
        );
        assert_eq!(
            document["redirect_uris"],
            json!(["https://sekisho.example.com/connect/callback"])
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
    w.control(json!({ "grantScope": "write" })).await;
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
        &AuditContext::system(),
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

/// The refusals recorded so far, oldest first.
async fn refused(w: &world::World, audit: &AuditWriter) -> Vec<AuditRow> {
    audit.flush().await;
    let mut rows = sekisho_testkit::audit::rows_but_changes(w.store.pool()).await;
    rows.retain(|row| row.event == "account.connect_refused");
    for row in &rows {
        assert_eq!(row.outcome, "failure");
        assert!(REASONS.contains(&row.reason.as_deref().unwrap()));
    }
    rows
}

fn details(row: &AuditRow) -> Value {
    serde_json::from_str(&row.details).unwrap()
}

/// A server can't keep its own refusal out of the records with a scope the
/// database wouldn't take.
#[tokio::test]
async fn a_scope_with_a_nul_is_still_recorded() {
    let capped = |s: &mut sekisho_catalog::model::McpServerSpec| {
        s.oauth_scopes = Some(vec!["read".into()]);
    };
    let mut w = world(vec![("a", A.into(), &capped)], true).await;
    let audit = AuditWriter::start((*w.store).clone(), 100).0;
    w.state = w.state.clone().with_audit(audit.clone());
    w.control(json!({ "grantScope": "read ad\u{0}min" })).await;
    let (started, answer) = w.authorize("a").await;
    let nobody = AuditContext::system().acting(Actor::anonymous(), None);
    let refused = flow::finish(&w.state, &answer, Some(&started.browser), &nobody).await;
    assert!(
        matches!(refused, Err(ConnectError::BeyondCap(_))),
        "{refused:?}"
    );
    let rows = self::refused(&w, &audit).await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0].reason.as_deref(), Some("scope_beyond_cap"));
    assert_eq!(details(&rows[0])["scopes"], json!(["admin"]));
}

/// Whose account it was is known from the sign-in Sekisho kept; who answered
/// only once their browser proves to be the one that started.
#[tokio::test]
async fn each_refused_answer_has_its_reason() {
    let capped = |s: &mut sekisho_catalog::model::McpServerSpec| {
        s.oauth_scopes = Some(vec!["read".into()]);
    };
    let mut w = world(vec![("a", A.into(), &capped)], true).await;
    let audit = AuditWriter::start((*w.store).clone(), 100).0;
    w.state = w.state.clone().with_audit(audit.clone());
    let nobody = AuditContext::system().acting(Actor::anonymous(), None);
    let mut hidden = Vec::new();
    type Change = fn(&mut Answer, &mut Option<String>);
    let changes: [Change; 4] = [
        |_, cookie| *cookie = None,
        |answer, _| answer.iss = Some("https://zq-evil.example.com".into()),
        |answer, _| answer.error = Some("zq-their-error".into()),
        |answer, _| answer.state = "zq-state".into(),
    ];
    for change in changes {
        let (started, mut answer) = w.authorize("a").await;
        hidden.extend([answer.state.clone(), started.browser.clone()]);
        hidden.extend(answer.code.clone());
        let mut cookie = Some(started.browser);
        change(&mut answer, &mut cookie);
        flow::finish(&w.state, &answer, cookie.as_deref(), &nobody)
            .await
            .unwrap_err();
    }
    w.control(json!({ "grantScope": "read admin" })).await;
    let (started, answer) = w.authorize("a").await;
    flow::finish(&w.state, &answer, Some(&started.browser), &nobody)
        .await
        .unwrap_err();

    let rows = refused(&w, &audit).await;
    let mut seen: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.reason.as_deref().unwrap(),
                r.actor_kind.as_str(),
                r.actor_id,
                r.target_name.as_deref(),
                details(r),
            )
        })
        .collect();
    seen.sort_by_key(|row| row.0);
    let me = Some(w.user);
    let ada = Some("ada@example.com");
    let server = json!({"server": "a@tools", "url": format!("{}{A}", w.mock)});
    let mut beyond = server.clone();
    beyond["scopes"] = json!(["admin"]);
    assert_eq!(
        seen,
        [
            ("expired", "anonymous", None, None, json!({})),
            ("other_browser", "anonymous", None, ada, server.clone()),
            ("scope_beyond_cap", "person", me, ada, beyond),
            ("server_refused", "person", me, ada, server.clone()),
            ("wrong_issuer", "person", me, ada, server),
        ]
    );
    for row in &rows {
        assert_eq!(
            row.target_id,
            row.target_name.as_ref().map(|_| w.user.to_string())
        );
        assert!(!row.text.contains("zq-"), "{}", row.text);
        for hidden in &hidden {
            assert!(!row.text.contains(hidden), "{}", row.text);
        }
    }
}

/// What the server said is shown to the person, never recorded.
#[tokio::test]
async fn a_server_that_fails_is_recorded_without_its_words() {
    let mut w = world(vec![("a", A.into(), &plain)], false).await;
    let audit = AuditWriter::start((*w.store).clone(), 100).0;
    w.state = w.state.clone().with_audit(audit.clone());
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
    let ada = AuditContext::system().acting(Actor::person(w.user, "ada@example.com"), None);
    let sha = sekisho_core::keys::hash_secret(token);
    let why = flow::start(&w.state, &link, sha, None, &ada)
        .await
        .unwrap_err();
    let ConnectError::Server(words) = why else {
        panic!("{why:?}")
    };

    let rows = refused(&w, &audit).await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0].reason.as_deref(), Some("server_failed"));
    assert_eq!(rows[0].actor_id, Some(w.user));
    assert_eq!(rows[0].target_id, Some(w.user.to_string()));
    assert_eq!(
        details(&rows[0]),
        json!({"server": "a@tools", "url": format!("{}{A}", w.mock)})
    );
    for text in [words.as_str(), token] {
        assert!(!rows[0].text.contains(text), "{}", rows[0].text);
    }
}
