//! The limits per client address on device codes and the token endpoint
//! (issue #63, RFC 8628 section 5.1).

mod common;

use std::net::SocketAddr;

use axum::extract::ConnectInfo;
use axum::http::{StatusCode, header};
use common::app::*;
use time::Duration;

const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const OFFICE: &str = "203.0.113.1";
const ELSEWHERE: &str = "203.0.113.2";
/// A well-formed code nobody was given.
const WRONG: &str = "BCDF-GHJK";

async fn post(t: &T, address: &str, uri: &str, form: &[(&str, &str)]) -> Reply {
    post_with(t, address, uri, form, "").await
}

async fn post_with(t: &T, address: &str, uri: &str, form: &[(&str, &str)], cookies: &str) -> Reply {
    let mut request = T::form_request(uri, form);
    let peer: SocketAddr = format!("{address}:5000").parse().unwrap();
    request.extensions_mut().insert(ConnectInfo(peer));
    if !cookies.is_empty() {
        let cookies = cookies.parse().unwrap();
        request.headers_mut().insert(header::COOKIE, cookies);
    }
    t.send(request).await
}

async fn new_code(t: &T, address: &str) -> Reply {
    let form = [("client_id", CLI)];
    post(t, address, "/oauth/device_authorization", &form).await
}

async fn type_code(t: &T, address: &str, code: &str) -> Reply {
    post(t, address, "/oauth/device", &[("user_code", code)]).await
}

async fn refresh(t: &T, address: &str, token: &str) -> Reply {
    let form = [
        ("grant_type", "refresh_token"),
        ("client_id", CLI),
        ("refresh_token", token),
    ];
    post(t, address, "/oauth/token", &form).await
}

async fn poll(t: &T, address: &str, device_code: &str) -> Reply {
    let form = [
        ("grant_type", DEVICE_GRANT),
        ("client_id", CLI),
        ("device_code", device_code),
    ];
    post(t, address, "/oauth/token", &form).await
}

/// `n` failures at the token endpoint from `address`, each answered as one.
async fn fail(t: &T, address: &str, n: usize) {
    for i in 0..n {
        let reply = refresh(t, address, "nobody's").await;
        assert_eq!(
            reply.oauth_error(),
            (400, "invalid_grant".to_owned()),
            "{i}"
        );
    }
}

fn assert_limited(reply: &Reply, error: &str, seconds: &str) {
    assert_eq!(reply.oauth_error(), (429, error.to_owned()));
    assert_eq!(reply.header(header::RETRY_AFTER), Some(seconds));
    assert_eq!(reply.header(header::CACHE_CONTROL), Some("no-store"));
}

fn assert_limited_page(reply: &Reply, seconds: &str) {
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(reply.header(header::RETRY_AFTER), Some(seconds));
    assert_page(reply, "too many wrong codes");
}

#[tokio::test]
async fn an_address_gets_200_device_codes_at_once_and_one_more_every_3_s() {
    let t = setup().await;
    // One that makes no code counts too.
    let unknown = [("client_id", "nobody")];
    let refused = post(&t, OFFICE, "/oauth/device_authorization", &unknown).await;
    assert!(refused.status.is_client_error(), "{}", refused.text());
    for i in 0..199 {
        assert_eq!(new_code(&t, OFFICE).await.status, StatusCode::OK, "{i}");
    }
    assert_limited(&new_code(&t, OFFICE).await, "temporarily_unavailable", "3");
    let rows: i64 = sqlx::query_scalar("select count(*) from device_codes")
        .fetch_one(t.store.pool())
        .await
        .unwrap();
    assert_eq!(rows, 199);
    assert_eq!(new_code(&t, ELSEWHERE).await.status, StatusCode::OK);
    t.advance(Duration::seconds(3));
    assert_eq!(new_code(&t, OFFICE).await.status, StatusCode::OK);
    assert_eq!(
        new_code(&t, OFFICE).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn past_30_wrong_codes_no_code_is_checked_and_right_ones_never_count() {
    let t = setup().await;
    let code = new_code(&t, OFFICE).await.json()["user_code"]
        .as_str()
        .unwrap()
        .to_owned();
    for i in 0..40 {
        let reply = type_code(&t, OFFICE, &code).await;
        assert_eq!(reply.status, StatusCode::OK, "{i}");
    }
    for i in 0..30 {
        let reply = type_code(&t, OFFICE, WRONG).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{i}");
    }
    assert_limited_page(&type_code(&t, OFFICE, WRONG).await, "30");
    // The right one too, or a guess would still show that it is right.
    assert_limited_page(&type_code(&t, OFFICE, &code).await, "30");
    let elsewhere = type_code(&t, ELSEWHERE, &code).await;
    assert_eq!(elsewhere.status, StatusCode::OK);
    t.advance(Duration::seconds(30));
    assert_eq!(type_code(&t, OFFICE, &code).await.status, StatusCode::OK);
    let wrong = type_code(&t, OFFICE, WRONG).await;
    assert_eq!(wrong.status, StatusCode::BAD_REQUEST);
    assert_limited_page(&type_code(&t, OFFICE, WRONG).await, "30");
}

/// The confirmation form takes a code too, and a script can send it with a
/// token of its own: guesses there count with the others.
#[tokio::test]
async fn codes_guessed_at_the_confirmation_count_too() {
    let t = setup().await;
    let cookie = format!(
        "{}=mine",
        sekisho_auth::pages::cookie_name("sekisho_device", true)
    );
    for i in 0..30 {
        let form = [("user_code", WRONG), ("decision", "deny"), ("csrf", "mine")];
        let reply = post_with(&t, OFFICE, "/oauth/device/confirm", &form, &cookie).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{i}");
    }
    let form = [("user_code", WRONG), ("decision", "deny"), ("csrf", "mine")];
    let reply = post_with(&t, OFFICE, "/oauth/device/confirm", &form, &cookie).await;
    assert_limited_page(&reply, "30");
    assert_limited_page(&type_code(&t, OFFICE, WRONG).await, "30");
}

#[tokio::test]
async fn past_300_failures_the_token_endpoint_refuses_an_address_for_a_second() {
    let t = setup().await;
    let session = t.session(ada()).await;
    fail(&t, OFFICE, 299).await;
    // What works never counts.
    let mut token = session.refresh;
    for _ in 0..3 {
        let reply = refresh(&t, OFFICE, &token).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
        token = tokens(&reply).refresh;
    }
    fail(&t, OFFICE, 1).await;
    // Nothing is looked at: the good refresh token isn't used up.
    let reply = refresh(&t, OFFICE, &token).await;
    assert_limited(&reply, "temporarily_unavailable", "1");
    fail(&t, ELSEWHERE, 1).await;
    t.advance(Duration::seconds(1));
    let reply = refresh(&t, OFFICE, &token).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
}

/// More devices than the allowance wait for approval behind one address,
/// and their polling costs nothing of it (RFC 8628 section 3.5).
#[tokio::test]
async fn a_device_that_polls_as_told_never_counts() {
    let t = setup().await;
    let mut devices = Vec::new();
    for _ in 0..320 {
        let started = t.store.create_device(CLI, t.now()).await.unwrap();
        devices.push(started.device_code);
    }
    t.advance(Duration::seconds(5));
    for device in &devices {
        let reply = poll(&t, OFFICE, device).await;
        assert_eq!(
            reply.oauth_error(),
            (400, "authorization_pending".to_owned())
        );
    }
    fail(&t, OFFICE, 300).await;
    // Past the limit a device goes on, slower: any other error would end
    // its sign-in.
    assert_limited(&poll(&t, OFFICE, &devices[0]).await, "slow_down", "1");
}

#[tokio::test]
async fn polling_too_fast_counts() {
    let t = setup().await;
    let started = t.store.create_device(CLI, t.now()).await.unwrap();
    t.advance(Duration::seconds(5));
    poll(&t, OFFICE, &started.device_code).await;
    for i in 0..300 {
        let reply = poll(&t, OFFICE, &started.device_code).await;
        assert_eq!(reply.oauth_error(), (400, "slow_down".to_owned()), "{i}");
    }
    let reply = poll(&t, OFFICE, &started.device_code).await;
    assert_limited(&reply, "slow_down", "1");
}

/// Clients that stop waiting while Dex or the database is slow haven't
/// failed.
#[tokio::test]
async fn a_client_hanging_up_uses_up_nothing() {
    let t = setup().await;
    let session = t.session(ada()).await;
    for i in 0..301 {
        let asked = refresh(&t, OFFICE, &session.refresh);
        let left = tokio::time::timeout(std::time::Duration::ZERO, asked).await;
        assert!(left.is_err(), "{i}: answered before the client left");
    }
    fail(&t, OFFICE, 1).await;
    // No refresh went on without its client: the token isn't used up.
    let reply = refresh(&t, OFFICE, &session.refresh).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
}

/// Sekisho's own failures aren't the client's.
#[tokio::test]
async fn a_failing_database_uses_up_nothing() {
    let t = setup().await;
    t.store.pool().close().await;
    for i in 0..301 {
        let reply = refresh(&t, OFFICE, "any").await;
        assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR, "{i}");
    }
    for i in 0..31 {
        let reply = type_code(&t, OFFICE, WRONG).await;
        assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR, "{i}");
    }
}
