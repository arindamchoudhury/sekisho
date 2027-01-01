//! Keeping a connection usable, and server checks.

mod common;
#[path = "common/world.rs"]
mod world;

use std::time::{Duration, Instant};

use sekisho_catalog::model::{McpServerSpec, SignIn};
use sekisho_core::audit::AuditContext;
use sekisho_mcp::{Upstream, disconnect, upstream_token};
use sekisho_store::{ServerSignIn, ServerState};
use serde_json::json;
use world::{World, world};

const A: &str = "/mcp/a/auth-oauth";

fn plain(_: &mut McpServerSpec) {}

fn access(upstream: Upstream) -> String {
    match upstream {
        Upstream::Token(t) => t.expose().to_owned(),
        other => panic!("{other:?}"),
    }
}

/// Connected with a token that has under 60 s left.
async fn expiring() -> World {
    let w = world(vec![("a", A.into(), &plain)], true).await;
    w.control(json!({ "lifetimeSeconds": 30 })).await;
    w.connect("a").await;
    w.control(json!({ "lifetimeSeconds": 3600 })).await;
    w
}

#[tokio::test]
async fn two_calls_at_once_refresh_once() {
    let w = expiring().await;
    let key = w.key("a").await;
    w.control(json!({ "delayMs": 300 })).await;
    let (x, y) = tokio::join!(
        upstream_token(&w.state, &key),
        upstream_token(&w.state, &key)
    );
    // The mock rotates: a second refresh with the old token would fail.
    assert_eq!(access(x), access(y));
}

#[tokio::test]
async fn a_dropped_caller_still_stores_the_rotated_token() {
    let w = expiring().await;
    let key = w.key("a").await;
    w.control(json!({ "delayMs": 500 })).await;
    let dropped =
        tokio::time::timeout(Duration::from_millis(100), upstream_token(&w.state, &key)).await;
    assert!(dropped.is_err());
    w.control(json!({ "delayMs": 0 })).await;
    access(upstream_token(&w.state, &key).await);
}

#[tokio::test]
async fn invalid_grant_asks_the_person_to_sign_in_again() {
    let w = expiring().await;
    let key = w.key("a").await;
    w.control(json!({ "refuseRefresh": true })).await;
    assert!(matches!(
        upstream_token(&w.state, &key).await,
        Upstream::NeedsSignIn
    ));
    w.control(json!({ "refuseRefresh": false })).await;
    // And it stays so until they do.
    assert!(matches!(
        upstream_token(&w.state, &key).await,
        Upstream::NeedsSignIn
    ));
}

#[tokio::test]
async fn a_503_keeps_the_old_token_while_it_is_valid() {
    let w = expiring().await;
    let key = w.key("a").await;
    w.control(json!({ "tokenDown": true })).await;
    let old = access(upstream_token(&w.state, &key).await);
    assert_eq!(access(upstream_token(&w.state, &key).await), old);
    // Once it has expired there is nothing to send, and nothing is marked.
    let pool = sqlx::PgPool::connect(w.store.database_url()).await.unwrap();
    sqlx::query("update mcp_connections set expires_at = now() - interval '1 minute'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        upstream_token(&w.state, &key).await,
        Upstream::Unavailable
    ));
    w.control(json!({ "tokenDown": false })).await;
    assert_ne!(access(upstream_token(&w.state, &key).await), old);
}

#[tokio::test]
async fn a_server_that_never_answers_releases_the_row() {
    let mut w = expiring().await;
    let usual = std::mem::replace(&mut w.state.refresh_timeout, Duration::from_secs(1));
    assert_eq!(usual, Duration::from_secs(10));
    let key = w.key("a").await;
    w.control(json!({ "delayMs": 60_000 })).await;
    let before = Instant::now();
    // The old token is still valid for a while.
    access(upstream_token(&w.state, &key).await);
    let took = before.elapsed();
    assert!(took >= w.state.refresh_timeout && took < usual, "{took:?}");
    assert!(w.store.lock_connection(&key).await.unwrap().is_some());
}

#[tokio::test]
async fn saving_that_fails_twice_is_tried_again_without_asking_again() {
    let w = expiring().await;
    let key = w.key("a").await;
    let pool = sqlx::PgPool::connect(w.store.database_url()).await.unwrap();
    for sql in [
        "create sequence fails",
        "create function fail_twice() returns trigger language plpgsql as $$ begin \
         if nextval('fails') <= 2 then raise exception 'not now'; end if; return new; end $$",
        "create trigger fail_twice before update on mcp_connections \
         for each row execute function fail_twice()",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let new = access(upstream_token(&w.state, &key).await);
    // Stored: the next call gets it without refreshing.
    assert_eq!(access(upstream_token(&w.state, &key).await), new);
}

#[tokio::test]
async fn an_expired_token_without_a_refresh_token_needs_sign_in() {
    let w = expiring().await;
    let key = w.key("a").await;
    let pool = sqlx::PgPool::connect(w.store.database_url()).await.unwrap();
    sqlx::query(
        "update mcp_connections set refresh_ciphertext = null, \
         expires_at = now() - interval '1 minute'",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(matches!(
        upstream_token(&w.state, &key).await,
        Upstream::NeedsSignIn
    ));
    assert!(w.store.connections(w.user).await.unwrap()[0].needs_sign_in);
}

#[tokio::test]
async fn disconnecting_revokes_and_so_does_retiring() {
    let w = world(vec![("a", A.into(), &plain)], true).await;
    w.connect("a").await;
    let key = w.key("a").await;
    let resource = format!("{}{A}", w.mock);
    let token = access(upstream_token(&w.state, &key).await);
    let id = w.store.connections(w.user).await.unwrap()[0].id;
    assert_eq!(
        disconnect(&w.state, w.user, id, &AuditContext::system())
            .await
            .unwrap(),
        Some(true)
    );
    assert!(w.oauth.check(&token, &resource, &[]).is_err());
    assert!(matches!(
        upstream_token(&w.state, &key).await,
        Upstream::NotConnected
    ));

    w.connect("a").await;
    let token = access(upstream_token(&w.state, &key).await);
    w.store
        .set_disabled(
            &w.user,
            true,
            time::OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    sekisho_mcp::revoke_retired(&w.state).await.unwrap();
    assert!(w.oauth.check(&token, &resource, &[]).is_err());
}

async fn sign_in(w: &World, target: &str) -> ServerSignIn {
    let env = w.store.get_environment(&world::env()).await.unwrap().id;
    let servers = w.store.env_servers(&[env]).await.unwrap();
    servers[&env]
        .as_ref()
        .unwrap()
        .iter()
        .find(|s| s.target == target)
        .unwrap()
        .sign_in
        .clone()
}

#[tokio::test]
async fn checks_tell_open_servers_from_those_that_sign_in() {
    let auto = |s: &mut McpServerSpec| s.sign_in = SignIn::Auto;
    let closed = |s: &mut McpServerSpec| s.sign_in = SignIn::None;
    let forced = |s: &mut McpServerSpec| s.sign_in = SignIn::Oauth;
    let late = common::Site::start().await;
    let w = world(
        vec![
            ("open", "/mcp/open".into(), &auto),
            ("oauth", "/mcp/b/auth-oauth".into(), &auto),
            ("down", late.url("/mcp/down"), &auto),
            ("lost", "http://no-such-host.invalid/mcp".into(), &auto),
            ("never", "/mcp/c/auth-oauth".into(), &closed),
            ("forced", "/mcp/forced".into(), &forced),
        ],
        true,
    )
    .await;
    sekisho_mcp::probe::check_due(&w.state).await.unwrap();
    assert_eq!(sign_in(&w, "open").await, ServerSignIn::None);
    assert_eq!(sign_in(&w, "oauth").await, ServerSignIn::OAuth);
    assert_eq!(sign_in(&w, "down").await, ServerSignIn::Unknown);
    // No such host: left out, but asked again after a minute, not a day.
    assert!(matches!(
        sign_in(&w, "lost").await,
        ServerSignIn::Unsupported(_)
    ));
    let lost = w.key("lost").await.entry;
    let soon = time::OffsetDateTime::now_utc() + time::Duration::seconds(90);
    let due = w.store.due_checks(soon).await.unwrap();
    assert!(due.iter().any(|s| s.entry == lost));
    assert_eq!(sign_in(&w, "never").await, ServerSignIn::None);
    assert_eq!(sign_in(&w, "forced").await, ServerSignIn::OAuth);

    // A challenge doesn't override `sign_in: none`.
    let never = w.key("never").await;
    let header = format!(
        "Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource/mcp/c/auth-oauth\"",
        w.mock
    );
    assert!(
        !sekisho_mcp::probe::challenged(&w.state, never.entry, &header)
            .await
            .unwrap()
    );
    assert_eq!(sign_in(&w, "never").await, ServerSignIn::None);

    // Down, then up: asked again once it is due.
    late.put(
        "/mcp/down",
        json!({ "jsonrpc": "2.0", "id": 1, "result": {} }),
    );
    let pool = sqlx::PgPool::connect(w.store.database_url()).await.unwrap();
    sqlx::query("update mcp_server_sign_in set next_check_at = now() - interval '1 minute'")
        .execute(&pool)
        .await
        .unwrap();
    sekisho_mcp::probe::check_due(&w.state).await.unwrap();
    assert_eq!(sign_in(&w, "down").await, ServerSignIn::None);
}

/// A server that answers the handshake and refuses only `tools/list`.
async fn shy() -> String {
    use axum::http::{StatusCode, header};
    use axum::response::IntoResponse;
    let site = common::Site::start().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let issuer = site.url("/as");
    site.put(
        "/.well-known/oauth-authorization-server/as",
        site.metadata("/as"),
    );
    let resource = format!("{base}/mcp");
    let app = axum::Router::new()
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            axum::routing::get(move || async move {
                axum::Json(json!({ "resource": resource, "authorization_servers": [issuer] }))
            }),
        )
        .route(
            "/mcp",
            axum::routing::post(|body: String| async move {
                if body.contains("tools/list") {
                    (
                        StatusCode::UNAUTHORIZED,
                        [(header::WWW_AUTHENTICATE, "Bearer")],
                    )
                        .into_response()
                } else {
                    axum::Json(json!({ "jsonrpc": "2.0", "id": 1, "result": {} })).into_response()
                }
            }),
        );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    // Kept for the test's life.
    std::mem::forget(site);
    format!("{base}/mcp")
}

#[tokio::test]
async fn a_server_that_refuses_only_listing_signs_in_and_a_challenge_stays() {
    let auto = |s: &mut McpServerSpec| s.sign_in = SignIn::Auto;
    let w = world(
        vec![
            ("shy", shy().await, &auto),
            ("open", "/mcp/open".into(), &auto),
        ],
        true,
    )
    .await;
    sekisho_mcp::probe::check_due(&w.state).await.unwrap();
    assert_eq!(sign_in(&w, "shy").await, ServerSignIn::OAuth);
    assert_eq!(sign_in(&w, "open").await, ServerSignIn::None);

    // A challenge with metadata that isn't good changes nothing.
    let open = w.key("open").await;
    let bad = format!("Bearer resource_metadata=\"{}/nowhere\"", w.mock);
    assert!(
        !sekisho_mcp::probe::challenged(&w.state, open.entry, &bad)
            .await
            .unwrap()
    );
    assert_eq!(sign_in(&w, "open").await, ServerSignIn::None);
    // A good one turns sign-in on, and a later check keeps it.
    let good = format!(
        "Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource/mcp/open\"",
        w.mock
    );
    assert!(
        sekisho_mcp::probe::challenged(&w.state, open.entry, &good)
            .await
            .unwrap()
    );
    w.store
        .record_check(
            open.entry,
            &open.url,
            &ServerState::None,
            time::OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    assert_eq!(sign_in(&w, "open").await, ServerSignIn::OAuth);
}

#[tokio::test]
async fn an_entry_that_settles_its_sign_in_comes_back_once_its_address_passes() {
    let closed = |s: &mut McpServerSpec| s.sign_in = SignIn::None;
    let forced = |s: &mut McpServerSpec| s.sign_in = SignIn::Oauth;
    let mut w = world(
        vec![
            ("open", "/mcp/open".into(), &closed),
            ("oauth", "/mcp/b/auth-oauth".into(), &forced),
            ("lost", "http://no-such-host.invalid/mcp".into(), &closed),
            ("metadata", "http://169.254.169.254/mcp".into(), &closed),
            ("own", "http://127.0.0.1:9/mcp".into(), &forced),
        ],
        true,
    )
    .await;
    w.state.own = std::sync::Arc::new(sekisho_outbound::OwnAddresses {
        urls: Vec::new(),
        internal: vec![("127.0.0.1".into(), 9)],
    });
    // Refused while each was still `sign_in: auto`.
    for name in ["open", "oauth", "lost", "metadata", "own"] {
        let key = w.key(name).await;
        let refused = ServerState::Unsupported("its host didn't resolve".into());
        w.store
            .record_server_state(key.entry, &key.url, &refused)
            .await
            .unwrap();
    }
    sekisho_mcp::probe::check_due(&w.state).await.unwrap();
    assert_eq!(sign_in(&w, "open").await, ServerSignIn::None);
    assert_eq!(sign_in(&w, "oauth").await, ServerSignIn::OAuth);
    let now = time::OffsetDateTime::now_utc();
    let at_once = w.store.due_checks(now).await.unwrap();
    let soon = now + time::Duration::seconds(90);
    let soon = w.store.due_checks(soon).await.unwrap();
    // Still refused: out, and asked again after a minute, not every round.
    for name in ["lost", "metadata", "own"] {
        let found = sign_in(&w, name).await;
        assert!(matches!(found, ServerSignIn::Unsupported(_)), "{name}");
        let entry = w.key(name).await.entry;
        assert!(!at_once.iter().any(|s| s.entry == entry), "{name}");
        assert!(soon.iter().any(|s| s.entry == entry), "{name}");
    }
}

#[tokio::test]
async fn an_entry_that_settles_its_sign_in_has_its_address_checked_daily() {
    let closed = |s: &mut McpServerSpec| s.sign_in = SignIn::None;
    let forced = |s: &mut McpServerSpec| s.sign_in = SignIn::Oauth;
    let capped = |s: &mut McpServerSpec| s.oauth_scopes = Some(vec!["read".into()]);
    let client = |s: &mut McpServerSpec| s.static_oauth = true;
    let quiet = common::Site::start().await;
    let mut w = world(
        vec![
            ("open", "/mcp/open".into(), &closed),
            ("oauth", "/mcp/b/auth-oauth".into(), &forced),
            ("quiet", quiet.url("/mcp"), &closed),
            ("lost", "http://no-such-host.invalid/mcp".into(), &closed),
            ("metadata", "http://169.254.169.254/mcp".into(), &capped),
            ("own", "http://[::ffff:127.0.0.1]:9/mcp".into(), &client),
            ("named", "http://sekisho.invalid:9/mcp".into(), &closed),
        ],
        true,
    )
    .await;
    w.state.own = std::sync::Arc::new(sekisho_outbound::OwnAddresses {
        urls: Vec::new(),
        internal: vec![("127.0.0.1".into(), 9), ("sekisho.invalid".into(), 9)],
    });
    // Never refused before: the first check rules them out. Sekisho's own are
    // known by the address, and by the name even if it doesn't resolve.
    sekisho_mcp::probe::check_due(&w.state).await.unwrap();
    for name in ["metadata", "own", "named"] {
        let found = sign_in(&w, name).await;
        assert!(matches!(found, ServerSignIn::Unsupported(_)), "{name}");
    }
    // A failed lookup says nothing about the address: in, and asked again soon.
    assert_eq!(sign_in(&w, "lost").await, ServerSignIn::None);
    let lost = w.key("lost").await.entry;
    for (seconds, expected) in [(0, false), (90, true)] {
        let at = time::OffsetDateTime::now_utc() + time::Duration::seconds(seconds);
        let due = w.store.due_checks(at).await.unwrap();
        assert_eq!(due.iter().any(|s| s.entry == lost), expected, "{seconds}");
    }
    assert_eq!(quiet.hits("/mcp"), 0);
    let due_after = |hours: i64| {
        let at = time::OffsetDateTime::now_utc() + time::Duration::hours(hours);
        w.store.due_checks(at)
    };
    let (before, after) = (due_after(23).await.unwrap(), due_after(25).await.unwrap());
    for (name, expected) in [("open", ServerSignIn::None), ("oauth", ServerSignIn::OAuth)] {
        assert_eq!(sign_in(&w, name).await, expected);
        let entry = w.key(name).await.entry;
        assert!(!before.iter().any(|s| s.entry == entry), "{name}");
        assert!(after.iter().any(|s| s.entry == entry), "{name}");
    }

    // A server that has passed and has refused a call is still ruled out once
    // its address turns out to be Sekisho's own.
    let oauth = w.key("oauth").await;
    w.store
        .record_challenge(oauth.entry, &oauth.url)
        .await
        .unwrap();
    let port = url::Url::parse(&oauth.url).unwrap().port().unwrap();
    w.state.own = std::sync::Arc::new(sekisho_outbound::OwnAddresses {
        urls: Vec::new(),
        internal: vec![("127.0.0.1".into(), port)],
    });
    let pool = sqlx::PgPool::connect(w.store.database_url()).await.unwrap();
    sqlx::query("update mcp_server_sign_in set next_check_at = now() - interval '1 minute'")
        .execute(&pool)
        .await
        .unwrap();
    sekisho_mcp::probe::check_due(&w.state).await.unwrap();
    for name in ["open", "oauth"] {
        let found = sign_in(&w, name).await;
        assert!(matches!(found, ServerSignIn::Unsupported(_)), "{name}");
    }
}

#[tokio::test]
async fn an_entry_that_settles_its_sign_in_needs_its_source_to_allow_a_private_address() {
    let closed = |s: &mut McpServerSpec| s.sign_in = SignIn::None;
    let w = world(vec![("open", "/mcp/open".into(), &closed)], false).await;
    assert_eq!(sign_in(&w, "open").await, ServerSignIn::None);
    sekisho_mcp::probe::check_due(&w.state).await.unwrap();
    let found = sign_in(&w, "open").await;
    assert!(matches!(found, ServerSignIn::Unsupported(_)), "{found:?}");
}
