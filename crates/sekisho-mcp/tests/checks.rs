//! Checking connections before a call finds out (D289), and keeping the
//! `instructions` of servers whose entries keep them (D296, D297, D302).

mod common;
#[path = "common/world.rs"]
mod world;

use sekisho_catalog::model::{McpServerSpec, ServerInstructions, SignIn};
use sekisho_catalog::names::SourceName;
use sekisho_core::audit::AuditContext;
use sekisho_hooks::mcp_guard::Caller;
use sekisho_mcp::check::{ASKS_FOR, acceptable, check_now};
use sekisho_mcp::{McpState, Upstream, upstream_token};
use sekisho_outbound::{Outbound, OwnAddresses};
use sekisho_store::{ConnectionInfo, SourcePatch};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};
use url::Url;
use world::{World, env, world};

const NOTES: &str = "/mcp/notes/auth-oauth";

fn plain(_: &mut McpServerSpec) {}

fn keeping(spec: &mut McpServerSpec) {
    spec.instructions = ServerInstructions::Keep;
}

fn open_and_kept(spec: &mut McpServerSpec) {
    spec.sign_in = SignIn::None;
    spec.instructions = ServerInstructions::Keep;
}

fn person(w: &World) -> Caller {
    Caller {
        user: w.user,
        key: None,
    }
}

async fn connection(w: &World) -> ConnectionInfo {
    w.store.connections(w.user).await.unwrap().remove(0)
}

/// What reached the server so far.
async fn requests(w: &World, server: &str) -> usize {
    let log: Vec<Value> = w
        .http
        .get(format!("{}/mcp-requests/{server}", w.mock))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    log.len()
}

/// The server stops accepting the person's token, without Sekisho knowing.
async fn revoke(w: &World) {
    let Upstream::Token(token) = upstream_token(&w.state, &w.key("notes").await).await else {
        panic!("the person is connected");
    };
    w.http
        .post(format!("{}/upstream-oauth/revoke", w.mock))
        .form(&[("token", token.expose())])
        .send()
        .await
        .unwrap();
}

/// Makes the connection older, as one connected a minute ago would be: a 401
/// just after connecting says nothing about the token (D312).
async fn age_connection(w: &World) {
    let pool = sqlx::PgPool::connect(w.store.database_url()).await.unwrap();
    sqlx::query("update mcp_connections set updated_at = now() - interval '1 minute'")
        .execute(&pool)
        .await
        .unwrap();
}

/// Another replica: its own state, the same database.
fn replica(w: &World) -> McpState {
    McpState::new(
        w.state.store.clone(),
        w.sb.clone(),
        Outbound::new(true),
        Url::parse("http://sekisho.test").unwrap(),
        Arc::new(OwnAddresses::default()),
    )
}

#[tokio::test]
async fn a_token_the_server_refuses_is_found_before_the_next_call() {
    let w = world(vec![("notes", NOTES.into(), &plain)], true).await;
    w.connect("notes").await;
    assert!(!connection(&w).await.needs_sign_in);
    age_connection(&w).await;
    revoke(&w).await;
    // A refused token is refreshed first; the server won't refresh it.
    w.control(json!({ "refuseRefresh": true })).await;
    assert!(
        !connection(&w).await.needs_sign_in,
        "Sekisho can't know before it asks"
    );

    check_now(&w.state, &person(&w), &env(), true)
        .await
        .unwrap();
    assert!(connection(&w).await.needs_sign_in);
}

/// What a check of a connection to a server that fails leaves as it was.
/// Returns how long the check took, with `asks_for` to wait for an answer.
async fn failing_server_changes_nothing(path: &str, asks_for: Duration) -> Duration {
    let mut w = world(vec![("notes", path.into(), &plain)], true).await;
    let usual = std::mem::replace(&mut w.state.asks_for, asks_for);
    assert_eq!(usual, ASKS_FOR);
    w.connect("notes").await;
    age_connection(&w).await;
    let before = connection(&w).await;
    let asked = requests(&w, "notes").await;

    let started = Instant::now();
    check_now(&w.state, &person(&w), &env(), true)
        .await
        .unwrap();
    let took = started.elapsed();
    assert!(requests(&w, "notes").await > asked, "the server was asked");
    let after = connection(&w).await;
    assert!(!after.needs_sign_in);
    assert_eq!(after.wanted_scopes, before.wanted_scopes);
    assert_eq!(after.scopes, before.scopes);
    took
}

#[tokio::test]
async fn a_server_that_answers_500_changes_nothing() {
    failing_server_changes_nothing("/mcp/notes/auth-oauth/broken", ASKS_FOR).await;
}

#[tokio::test]
async fn a_server_that_never_answers_changes_nothing_and_the_check_ends() {
    let asks_for = Duration::from_secs(2);
    let took = failing_server_changes_nothing("/mcp/notes/auth-oauth/hang", asks_for).await;
    // Sekisho gives a check that long, and no more.
    assert!(took >= asks_for && took < ASKS_FOR, "{took:?}");
}

#[tokio::test]
async fn a_connection_is_checked_once_in_ten_minutes_by_any_replica() {
    let w = world(vec![("notes", NOTES.into(), &plain)], true).await;
    w.connect("notes").await;
    let before = requests(&w, "notes").await;

    check_now(&w.state, &person(&w), &env(), true)
        .await
        .unwrap();
    let first = requests(&w, "notes").await;
    assert!(first > before, "the first check asks the server");

    check_now(&w.state, &person(&w), &env(), true)
        .await
        .unwrap();
    check_now(&replica(&w), &person(&w), &env(), true)
        .await
        .unwrap();
    assert_eq!(requests(&w, "notes").await, first, "nothing more was asked");
}

#[tokio::test]
async fn more_scope_asked_for_within_the_cap_is_saved() {
    let path = "/mcp/notes/auth-oauth/scope-write";
    let w = world(vec![("notes", path.into(), &plain)], true).await;
    w.control(json!({ "grantScope": "read" })).await;
    w.connect("notes").await;

    check_now(&w.state, &person(&w), &env(), true)
        .await
        .unwrap();
    let now = connection(&w).await;
    assert_eq!(now.wanted_scopes, ["write"]);
    assert!(!now.needs_sign_in, "the token still does what it did");
}

#[tokio::test]
async fn a_key_without_personal_connections_causes_no_check() {
    let w = world(vec![("notes", NOTES.into(), &plain)], true).await;
    w.connect("notes").await;
    revoke(&w).await;
    let before = requests(&w, "notes").await;

    check_now(&w.state, &person(&w), &env(), false)
        .await
        .unwrap();
    assert_eq!(requests(&w, "notes").await, before);
    assert!(!connection(&w).await.needs_sign_in);
}

#[tokio::test]
async fn a_token_is_never_sent_to_an_address_the_source_doesnt_allow() {
    let w = world(vec![("notes", NOTES.into(), &plain)], true).await;
    w.connect("notes").await;
    revoke(&w).await;
    w.store
        .update_source(
            &w.sb,
            &SourceName::parse("tools").unwrap(),
            SourcePatch {
                allow_private_network: Some(false),
                ..SourcePatch::default()
            },
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let before = requests(&w, "notes").await;

    check_now(&w.state, &person(&w), &env(), true)
        .await
        .unwrap();
    assert_eq!(requests(&w, "notes").await, before, "nothing was sent");
    assert!(!connection(&w).await.needs_sign_in);
}

/// The kept text of the server `name` as the person would be shown it.
async fn kept(w: &World, user: uuid::Uuid, name: &str) -> Option<String> {
    let environment = w.store.get_environment(&env()).await.unwrap().id;
    let server = w
        .store
        .env_servers(&[environment])
        .await
        .unwrap()
        .remove(&environment)
        .unwrap()
        .unwrap()
        .into_iter()
        .find(|s| s.target == name)
        .unwrap();
    w.store
        .kept_instructions(user, &[(server.entry_id, server.url)])
        .await
        .unwrap()
        .into_values()
        .next()
}

#[tokio::test]
async fn a_server_that_needs_no_sign_in_is_read_once_for_everyone() {
    let w = world(vec![("open", "/mcp/open".into(), &open_and_kept)], true).await;
    assert_eq!(
        kept(&w, w.user, "open").await,
        None,
        "nothing before a check"
    );
    check_now(&w.state, &person(&w), &env(), false)
        .await
        .unwrap();
    let text = kept(&w, w.user, "open")
        .await
        .expect("the instructions were kept");
    assert!(text.contains("marker-open"), "{text}");
    // Someone else sees the same text.
    let ben = sekisho_testkit::people::person(&w.store, "ben@example.com", &["eng"]).await;
    assert_eq!(kept(&w, ben, "open").await.as_deref(), Some(text.as_str()));
}

#[tokio::test]
async fn a_connected_servers_instructions_are_kept_for_that_person_only() {
    let w = world(vec![("notes", NOTES.into(), &keeping)], true).await;
    w.connect("notes").await;
    check_now(&w.state, &person(&w), &env(), true)
        .await
        .unwrap();
    let text = kept(&w, w.user, "notes").await.expect("kept after a check");
    assert!(text.contains("marker-notes"), "{text}");
    let ben = sekisho_testkit::people::person(&w.store, "ben@example.com", &["eng"]).await;
    assert_eq!(kept(&w, ben, "notes").await, None);
}

#[tokio::test]
async fn a_server_that_drops_its_instructions_keeps_none() {
    let w = world(vec![("notes", NOTES.into(), &plain)], true).await;
    w.connect("notes").await;
    check_now(&w.state, &person(&w), &env(), true)
        .await
        .unwrap();
    assert_eq!(kept(&w, w.user, "notes").await, None);
}

#[test]
fn instructions_over_the_limit_or_with_hidden_characters_are_kept_as_none() {
    let limit = "a".repeat(4096);
    assert_eq!(acceptable("s", &limit), limit);
    assert_eq!(acceptable("s", &format!("{limit}a")), "");
    // Counted in UTF-16 units: U+1F600 is two.
    assert_eq!(acceptable("s", &"\u{1F600}".repeat(2049)), "");
    assert_eq!(acceptable("s", "use it\u{202E}now"), "");
    assert_eq!(acceptable("s", "use it\u{200B}now"), "");
    assert_eq!(acceptable("s", "use it\u{E0041}now"), "");
    assert_eq!(acceptable("s", "plain text"), "plain text");
}
