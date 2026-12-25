//! What a person is told, and given, when a server refuses a call (D262)
//! or a token exchange fails (D295).

mod common;
#[path = "common/world.rs"]
mod world;

use sekisho_catalog::model::{McpServerSpec, SignIn};
use sekisho_core::keys::EnvKeyId;
use sekisho_hooks::mcp_guard::{Caller, ToolMessage, UpstreamRefusals};
use sekisho_mcp::{Upstream, upstream_token};
use sekisho_store::audit::AuditWriter;
use sekisho_store::{ConnectionInfo, ServerSignIn, ServerState};
use serde_json::json;
use time::OffsetDateTime;
use world::{World, env, world};

const NOTES: &str = "/mcp/notes/auth-oauth";

fn plain(_: &mut McpServerSpec) {}

fn auto(s: &mut McpServerSpec) {
    s.sign_in = SignIn::Auto;
}

fn capped(s: &mut McpServerSpec) {
    s.oauth_scopes = Some(vec!["read".into(), "write".into()]);
}

fn read_only(s: &mut McpServerSpec) {
    s.oauth_scopes = Some(vec!["read".into()]);
}

fn person(w: &World) -> Caller {
    Caller {
        user: w.user,
        key: None,
    }
}

fn key(w: &World) -> Caller {
    Caller {
        user: w.user,
        key: Some(EnvKeyId::parse("abcdefghijkl").unwrap()),
    }
}

/// What the server's own 401 says, pointing at its metadata.
fn bearer(w: &World, path: &str) -> String {
    format!(
        "Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource{path}\"",
        w.mock
    )
}

fn more_scope(w: &World, path: &str, scope: &str) -> String {
    format!(
        "Bearer error=\"insufficient_scope\", scope=\"{scope}\", \
         resource_metadata=\"{}/.well-known/oauth-protected-resource{path}\"",
        w.mock
    )
}

async fn refused(
    w: &World,
    caller: &Caller,
    status: u16,
    www_authenticate: Option<&str>,
) -> ToolMessage {
    w.state
        .refused(caller, &env(), "notes", status, www_authenticate)
        .await
}

async fn connection(w: &World) -> ConnectionInfo {
    w.store.connections(w.user).await.unwrap().remove(0)
}

async fn sign_in(w: &World) -> ServerSignIn {
    let env = w.store.get_environment(&env()).await.unwrap().id;
    let servers = w.store.env_servers(&[env]).await.unwrap();
    servers[&env]
        .as_ref()
        .unwrap()
        .iter()
        .find(|s| s.target == "notes")
        .unwrap()
        .sign_in
        .clone()
}

/// Makes the connection older, as one connected a minute ago would be.
async fn age_connection(w: &World) {
    let pool = sqlx::PgPool::connect(w.store.database_url()).await.unwrap();
    sqlx::query("update mcp_connections set updated_at = now() - interval '1 minute'")
        .execute(&pool)
        .await
        .unwrap();
}

async fn works(w: &World) -> bool {
    matches!(
        upstream_token(&w.state, &w.key("notes").await).await,
        Upstream::Token(_)
    )
}

#[tokio::test]
async fn a_401_asks_a_person_to_sign_in_again_and_the_link_works() {
    let w = world(vec![("notes", NOTES.into(), &plain)], true).await;
    w.connect("notes").await;
    assert!(works(&w).await);
    age_connection(&w).await;

    let message = refused(&w, &person(&w), 401, Some(&bearer(&w, NOTES))).await;
    assert!(connection(&w).await.needs_sign_in);
    let url = message.connect_url.expect("a person gets a link");
    assert!(url.path().starts_with("/connect/"), "{url}");
    assert!(message.text.contains("notes"), "{}", message.text);
    assert!(!works(&w).await);

    w.connect_url(&url).await;
    assert!(!connection(&w).await.needs_sign_in);
    assert!(works(&w).await);
}

#[tokio::test]
async fn a_401_just_after_connecting_is_not_taken_for_a_token_that_failed() {
    let w = world(vec![("notes", NOTES.into(), &plain)], true).await;
    w.connect("notes").await;

    // A call made before the gateway had the new config went without a
    // token, so the server's 401 says nothing about the one just given.
    let message = refused(&w, &person(&w), 401, Some(&bearer(&w, NOTES))).await;
    assert!(message.connect_url.is_some(), "still told, with a link");
    assert!(!connection(&w).await.needs_sign_in);
    assert!(works(&w).await);

    // The same answer to an older connection is the token failing.
    age_connection(&w).await;
    refused(&w, &person(&w), 401, Some(&bearer(&w, NOTES))).await;
    assert!(connection(&w).await.needs_sign_in);
    assert!(!works(&w).await);
}

#[tokio::test]
async fn a_key_is_told_but_never_given_a_link() {
    let w = world(vec![("notes", NOTES.into(), &plain)], true).await;
    w.connect("notes").await;
    age_connection(&w).await;
    for (status, header) in [(401, Some(bearer(&w, NOTES))), (400, None), (502, None)] {
        let message = refused(&w, &key(&w), status, header.as_deref()).await;
        assert_eq!(message.connect_url, None, "{status}");
        assert!(message.text.contains("notes"), "{status}: {}", message.text);
        assert!(!message.text.contains("http"), "{status}: {}", message.text);
    }
    // A key's 401 is the owner's token that failed: they sign in again.
    assert!(connection(&w).await.needs_sign_in);
}

#[tokio::test]
async fn more_scope_within_the_cap_is_saved_and_the_connection_keeps_working() {
    let path = "/mcp/notes/auth-oauth/scope-write";
    let w = world(vec![("notes", path.into(), &capped)], true).await;
    w.control(json!({ "grantScope": "read" })).await;
    w.connect("notes").await;
    assert_eq!(connection(&w).await.scopes, ["read"]);

    let header = more_scope(&w, path, "write");
    let message = refused(&w, &person(&w), 403, Some(&header)).await;
    let url = message.connect_url.expect("a link to give more access");
    let now = connection(&w).await;
    assert!(!now.needs_sign_in, "the token still does what it did");
    assert_eq!(now.wanted_scopes, ["write"]);
    assert!(works(&w).await);
    assert!(message.text.contains("write"), "{}", message.text);

    // The link asks for what is wanted, with what is held.
    w.control(json!({ "grantScope": null })).await;
    w.connect_url(&url).await;
    let now = connection(&w).await;
    assert_eq!(now.scopes, ["read", "write"]);
    assert!(now.wanted_scopes.is_empty());
    assert!(works(&w).await);
}

#[tokio::test]
async fn more_scope_beyond_the_cap_names_both_and_gives_no_link() {
    let path = "/mcp/notes/auth-oauth/scope-admin";
    let w = world(vec![("notes", path.into(), &read_only)], true).await;
    w.connect("notes").await;

    let header = more_scope(&w, path, "read admin");
    let message = refused(&w, &person(&w), 403, Some(&header)).await;
    assert_eq!(message.connect_url, None);
    assert!(message.text.contains("admin"), "{}", message.text);
    assert!(message.text.contains("read"), "{}", message.text);
    let now = connection(&w).await;
    assert!(!now.needs_sign_in);
    assert!(now.wanted_scopes.is_empty());
    assert!(works(&w).await);
}

#[tokio::test]
async fn a_key_asking_for_more_scope_is_told_and_the_owner_is_not_marked() {
    let path = "/mcp/notes/auth-oauth/scope-write";
    let w = world(vec![("notes", path.into(), &capped)], true).await;
    w.control(json!({ "grantScope": "read" })).await;
    w.connect("notes").await;
    let header = more_scope(&w, path, "write");
    let message = refused(&w, &key(&w), 403, Some(&header)).await;
    assert_eq!(message.connect_url, None);
    // What the owner will be asked for next time they sign in is saved.
    let now = connection(&w).await;
    assert!(!now.needs_sign_in);
    assert_eq!(now.wanted_scopes, ["write"]);
}

#[tokio::test]
async fn any_other_403_is_only_a_message_without_the_servers_words() {
    let w = world(vec![("notes", NOTES.into(), &plain)], true).await;
    w.connect("notes").await;
    let before = connection(&w).await;
    for header in [
        None,
        Some("Bearer error=\"access_denied\", error_description=\"top-secret-detail\""),
        Some("Bearer error=\"insufficient_user_authorization\""),
        Some("Basic realm=\"top-secret-detail\""),
        // Said twice: it is not believed.
        Some("Bearer error=\"insufficient_scope\", error=\"insufficient_scope\", scope=\"x\""),
    ] {
        let message = refused(&w, &person(&w), 403, header).await;
        assert_eq!(message.connect_url, None, "{header:?}");
        assert!(message.text.contains("notes"), "{header:?}");
        assert!(!message.text.contains("top-secret-detail"), "{header:?}");
    }
    assert_eq!(connection(&w).await, before);
}

#[tokio::test]
async fn insufficient_scope_with_no_scopes_named_wants_nothing_in_particular() {
    let path = "/mcp/notes/auth-oauth/scope-write";
    let w = world(vec![("notes", path.into(), &plain)], true).await;
    w.control(json!({ "grantScope": "read" })).await;
    w.connect("notes").await;
    let header = "Bearer error=\"insufficient_scope\"";
    let message = refused(&w, &person(&w), 403, Some(header)).await;
    assert!(message.connect_url.is_some());
    assert!(connection(&w).await.wanted_scopes.is_empty());
}

#[tokio::test]
async fn a_server_that_lists_tools_to_anyone_but_refuses_a_call() {
    for checked in [Some(ServerState::None), None] {
        let w = world(vec![("notes", NOTES.into(), &auto)], true).await;
        let found = w.store.remote_servers().await.unwrap().remove(0);
        if let Some(state) = &checked {
            let now = OffsetDateTime::now_utc();
            w.store
                .record_check(found.entry, &found.url, state, now)
                .await
                .unwrap();
        }
        let before = sign_in(&w).await;
        assert!(
            matches!(before, ServerSignIn::None | ServerSignIn::Unknown),
            "{before:?}"
        );

        let message = refused(&w, &person(&w), 401, Some(&bearer(&w, NOTES))).await;
        assert_eq!(sign_in(&w).await, ServerSignIn::OAuth, "{checked:?}");
        let url = message.connect_url.expect("a link, now that sign-in is on");
        w.connect_url(&url).await;
        assert!(works(&w).await);

        // The next check sees an open listing, and doesn't undo it.
        let now = OffsetDateTime::now_utc();
        w.store
            .record_check(found.entry, &found.url, &ServerState::None, now)
            .await
            .unwrap();
        assert_eq!(sign_in(&w).await, ServerSignIn::OAuth, "{checked:?}");
    }
}

#[tokio::test]
async fn a_challenge_that_leads_nowhere_does_not_turn_sign_in_on() {
    let w = world(vec![("notes", NOTES.into(), &auto)], true).await;
    let found = w.store.remote_servers().await.unwrap().remove(0);
    let now = OffsetDateTime::now_utc();
    w.store
        .record_check(found.entry, &found.url, &ServerState::None, now)
        .await
        .unwrap();
    let nowhere = format!("Bearer resource_metadata=\"{}/nowhere\"", w.mock);
    for header in [Some(nowhere.as_str()), Some("Basic realm=\"x\""), None] {
        let message = refused(&w, &person(&w), 401, header).await;
        assert_eq!(message.connect_url, None, "{header:?}");
        assert!(message.text.contains("notes"), "{header:?}");
        assert_eq!(sign_in(&w).await, ServerSignIn::None, "{header:?}");
    }
}

#[tokio::test]
async fn a_server_an_admin_says_needs_no_sign_in_stays_so() {
    let none = |s: &mut McpServerSpec| s.sign_in = SignIn::None;
    let w = world(vec![("notes", NOTES.into(), &none)], true).await;
    let message = refused(&w, &person(&w), 401, Some(&bearer(&w, NOTES))).await;
    assert_eq!(message.connect_url, None);
    assert_eq!(sign_in(&w).await, ServerSignIn::None);
}

#[tokio::test]
async fn a_failed_exchange_gives_a_link_where_signing_in_is_the_way_forward() {
    let w = world(vec![("notes", NOTES.into(), &plain)], true).await;
    // Never connected: a person is sent to connect it.
    for status in [400, 500, 502] {
        let message = refused(&w, &person(&w), status, None).await;
        assert!(message.connect_url.is_some(), "{status}");
        assert!(message.text.contains("notes"), "{status}");
    }
    w.connect("notes").await;
    // Connected and fine: nothing to sign in to, so no link.
    for status in [400, 500, 502] {
        let message = refused(&w, &person(&w), status, None).await;
        assert_eq!(message.connect_url, None, "{status}");
        assert!(message.text.contains("again"), "{}", message.text);
    }
    assert!(!connection(&w).await.needs_sign_in);
    assert!(works(&w).await);
}

#[tokio::test]
async fn an_expired_token_without_a_refresh_token_gives_a_link_not_a_400() {
    let w = world(vec![("notes", NOTES.into(), &plain)], true).await;
    w.connect("notes").await;
    let pool = sqlx::PgPool::connect(w.store.database_url()).await.unwrap();
    sqlx::query(
        "update mcp_connections set refresh_ciphertext = null, \
         expires_at = now() - interval '1 minute'",
    )
    .execute(&pool)
    .await
    .unwrap();
    // The exchange finds that out, and the gateway then answers 400.
    assert!(matches!(
        upstream_token(&w.state, &w.key("notes").await).await,
        Upstream::NeedsSignIn
    ));
    let message = refused(&w, &person(&w), 400, None).await;
    let url = message.connect_url.expect("a link");
    assert_eq!(refused(&w, &key(&w), 400, None).await.connect_url, None);
    w.connect_url(&url).await;
    assert!(works(&w).await);
}

#[tokio::test]
async fn a_failed_exchange_with_a_server_that_needs_no_sign_in_is_only_try_again() {
    let none = |s: &mut McpServerSpec| s.sign_in = SignIn::None;
    let w = world(vec![("notes", "/mcp/notes".into(), &none)], true).await;
    for status in [400, 500, 502] {
        let message = refused(&w, &person(&w), status, None).await;
        assert_eq!(message.connect_url, None, "{status}");
        assert!(message.text.contains("again"), "{}", message.text);
    }
}

#[tokio::test]
async fn a_server_that_is_no_longer_there_is_only_a_message() {
    let w = world(vec![("notes", NOTES.into(), &plain)], true).await;
    for status in [401, 403, 502] {
        let message = w
            .state
            .refused(&person(&w), &env(), "gone", status, None)
            .await;
        assert_eq!(message.connect_url, None, "{status}");
        assert!(!message.text.is_empty());
    }
    let message = w.state.url_elicitation(&person(&w), &env(), "gone").await;
    assert_eq!(message.connect_url, None);
    // Nor for an environment that doesn't exist.
    let other = sekisho_core::names::EnvName::parse("elsewhere").unwrap();
    let message = w
        .state
        .refused(&person(&w), &other, "notes", 401, None)
        .await;
    assert_eq!(message.connect_url, None);
}

#[tokio::test]
async fn a_server_asking_for_a_web_page_gets_a_link_only_where_signing_in_helps() {
    let w = world(vec![("notes", NOTES.into(), &plain)], true).await;
    let message = w.state.url_elicitation(&person(&w), &env(), "notes").await;
    assert!(message.connect_url.is_some());
    assert!(message.text.contains("notes"), "{}", message.text);
    let message = w.state.url_elicitation(&key(&w), &env(), "notes").await;
    assert_eq!(message.connect_url, None);

    let none = |s: &mut McpServerSpec| s.sign_in = SignIn::None;
    let w = world(vec![("notes", "/mcp/notes".into(), &none)], true).await;
    let message = w.state.url_elicitation(&person(&w), &env(), "notes").await;
    assert_eq!(message.connect_url, None);
    assert!(message.text.contains("notes"), "{}", message.text);
}

#[tokio::test]
async fn a_scope_beyond_the_cap_is_recorded() {
    let path = "/mcp/notes/auth-oauth/scope-admin";
    let w = world(vec![("notes", path.into(), &read_only)], true).await;
    w.connect("notes").await;
    let audit = AuditWriter::start((*w.store).clone(), 100).0;
    let state = w.state.clone().with_audit(audit.clone());

    let header = more_scope(&w, path, "read secret-scope-name");
    state
        .refused(&person(&w), &env(), "notes", 403, Some(&header))
        .await;
    audit.flush().await;

    let mut rows = sekisho_testkit::audit::rows_but_changes(w.store.pool()).await;
    // Connecting is a record of its own.
    rows.retain(|row| row.event != "account.connected");
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert_eq!(row.event, "mcp.scope_beyond_cap");
    assert_eq!(row.reason.as_deref(), Some("scope_beyond_cap"));
    assert_eq!(row.actor_kind, "person");
    assert_eq!(row.actor_id, Some(w.user));
    assert_eq!(row.actor_name.as_deref(), Some("ada@example.com"));
    assert_eq!(row.credential_id, None);
    assert_eq!(row.environment_name.as_deref(), Some("dev"));
    assert_eq!(row.route.as_deref(), Some("mcp"));
    // Nothing the server said is kept.
    assert!(!row.text.contains("secret-scope-name"), "{}", row.text);
}
