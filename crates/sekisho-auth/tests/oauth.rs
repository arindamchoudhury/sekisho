//! Sekisho's OAuth server, in process, with a Dex in memory.

mod common;

use std::collections::HashSet;
use std::time::Duration as StdDuration;

use axum::http::{StatusCode, header};
use common::app::*;
use sekisho_auth::dex::{DexError, DexIdentity};
use sekisho_auth::revalidate::revalidate;
use sekisho_auth::sweep::{SweepReport, check_key_owners};
use sekisho_core::audit::AuditContext;
use sekisho_core::keys::{KeyState, hash_secret};
use serde_json::json;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use tower::ServiceExt;
use uuid::Uuid;

#[tokio::test]
async fn metadata_names_every_endpoint_and_iss_support() {
    let t = setup().await;
    let reply = t.get("/.well-known/oauth-authorization-server").await;
    assert_eq!(reply.status, StatusCode::OK);
    let m = reply.json();
    assert_eq!(m["issuer"], ISSUER);
    assert_eq!(
        m["authorization_endpoint"],
        format!("{ISSUER}/oauth/authorize")
    );
    assert_eq!(m["token_endpoint"], format!("{ISSUER}/oauth/token"));
    assert_eq!(
        m["device_authorization_endpoint"],
        format!("{ISSUER}/oauth/device_authorization")
    );
    assert_eq!(m["revocation_endpoint"], format!("{ISSUER}/oauth/revoke"));
    assert_eq!(m["jwks_uri"], format!("{ISSUER}/oauth/jwks"));
    assert_eq!(m["response_types_supported"], serde_json::json!(["code"]));
    assert_eq!(
        m["grant_types_supported"],
        serde_json::json!([
            "authorization_code",
            "refresh_token",
            "urn:ietf:params:oauth:grant-type:device_code",
            "urn:ietf:params:oauth:grant-type:token-exchange"
        ])
    );
    assert_eq!(
        m["code_challenge_methods_supported"],
        serde_json::json!(["S256"])
    );
    assert_eq!(
        m["token_endpoint_auth_methods_supported"],
        serde_json::json!(["none"])
    );
    assert_eq!(m["authorization_response_iss_parameter_supported"], true);
}

/// With a path in `SEKISHO_PUBLIC_URL`, the metadata is also where RFC 8414
/// section 3.1 puts it: the issuer's path after the well-known name.
#[tokio::test]
async fn metadata_is_found_for_an_issuer_with_a_path() {
    let t = setup().await;
    let mut state = t.state.clone();
    state.public_url = url::Url::parse("https://example.test/sekisho").unwrap();
    let app = sekisho_auth::router(state);
    let get = |uri: &'static str| {
        let app = app.clone();
        async move {
            let request = axum::http::Request::get(uri)
                .body(axum::body::Body::empty())
                .unwrap();
            app.oneshot(request).await.unwrap()
        }
    };
    let found = get("/.well-known/oauth-authorization-server/sekisho").await;
    assert_eq!(found.status(), StatusCode::OK);
    let body = axum::body::to_bytes(found.into_body(), 1 << 16)
        .await
        .unwrap();
    let metadata: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(metadata["issuer"], "https://example.test/sekisho");
    assert_eq!(
        metadata["token_endpoint"],
        "https://example.test/sekisho/oauth/token"
    );
    assert_eq!(
        get("/.well-known/oauth-authorization-server")
            .await
            .status(),
        StatusCode::OK
    );
    for elsewhere in [
        "/.well-known/oauth-authorization-server/other",
        "/.well-known/oauth-authorization-server/sekisho/more",
    ] {
        assert_eq!(
            get(elsewhere).await.status(),
            StatusCode::NOT_FOUND,
            "{elsewhere}"
        );
    }
    // An issuer without a path has no path-inserted form.
    assert_eq!(
        t.get("/.well-known/oauth-authorization-server/sekisho")
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn jwks_publishes_the_signing_keys() {
    let t = setup().await;
    let reply = t.get("/oauth/jwks").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.header(header::CONTENT_TYPE),
        Some("application/jwk-set+json")
    );
    let keys = reply.json()["keys"].as_array().unwrap().clone();
    assert_eq!(keys.len(), 1);
    // ES384 (D327): an EC key on P-384 with exactly these members.
    assert_eq!(
        (
            keys[0]["kty"].as_str(),
            keys[0]["crv"].as_str(),
            keys[0]["alg"].as_str(),
            keys[0]["use"].as_str()
        ),
        (Some("EC"), Some("P-384"), Some("ES384"), Some("sig"))
    );
    let mut members: Vec<&str> = keys[0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    members.sort();
    assert_eq!(members, ["alg", "crv", "kid", "kty", "use", "x", "y"]);

    // An issued token verifies with the published key.
    let s = t.session(ada()).await;
    let claims = t.claims(&s.access).await;
    assert_eq!(claims.client_id, CLI);
    assert_eq!(claims.aud, "sekisho");
}

#[tokio::test]
async fn authorize_never_redirects_to_an_unregistered_uri() {
    let t = setup().await;
    let (_, challenge) = pkce();
    for uri in [
        "http://localhost:8000/cb",
        "https://127.0.0.1/cb",
        "http://127.0.0.1.evil.com/cb",
        "http://user@127.0.0.1:9/cb",
        "http://127.0.0.1:9/cb#x",
        "http://10.0.0.1:9/cb",
        "http://127.1:9/cb",
        "http://127.0.0.1/cb",
        "http://127.0.0.1:9/cb?x=1",
        "",
    ] {
        let reply = t
            .authorize(&[
                ("response_type", "code"),
                ("client_id", CLI),
                ("redirect_uri", uri),
                ("state", "s"),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
            ])
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{uri}");
        assert!(reply.header(header::LOCATION).is_none(), "{uri}");
        assert!(
            reply
                .header(header::CONTENT_TYPE)
                .is_some_and(|c| c.starts_with("text/html")),
            "{uri}"
        );
    }
    // A loopback redirect on IPv6 is fine.
    let ok = t
        .authorize(&[
            ("response_type", "code"),
            ("client_id", CLI),
            ("redirect_uri", "http://[::1]:9/cb"),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ])
        .await;
    assert_eq!(ok.status, StatusCode::FOUND);

    // An unknown client, or none.
    for client in ["other-client", ""] {
        let reply = t
            .authorize(&[
                ("response_type", "code"),
                ("client_id", client),
                ("redirect_uri", REDIRECT),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
            ])
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{client:?}");
        assert!(reply.header(header::LOCATION).is_none(), "{client:?}");
    }
}

#[tokio::test]
async fn authorize_errors_redirect_with_state_and_iss() {
    let t = setup().await;
    let (_, challenge) = pkce();
    type Case<'a> = (&'a str, Vec<(&'a str, &'a str)>, &'a str);
    let cases: [Case; 4] = [
        (
            "no PKCE",
            vec![("response_type", "code")],
            "invalid_request",
        ),
        (
            "plain",
            vec![
                ("response_type", "code"),
                ("code_challenge", &challenge),
                ("code_challenge_method", "plain"),
            ],
            "invalid_request",
        ),
        (
            "no method",
            vec![("response_type", "code"), ("code_challenge", &challenge)],
            "invalid_request",
        ),
        (
            "token",
            vec![
                ("response_type", "token"),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
            ],
            "unsupported_response_type",
        ),
    ];
    for (what, mut params, error) in cases {
        params.extend([
            ("client_id", CLI),
            ("redirect_uri", REDIRECT),
            ("state", "client-state"),
        ]);
        let reply = t.authorize(&params).await;
        assert_eq!(reply.status, StatusCode::FOUND, "{what}");
        let to = reply.location();
        assert!(
            to.as_str().starts_with(&format!("{REDIRECT}?")),
            "{what}: {to}"
        );
        let q = query(&to);
        assert_eq!(q["error"], error, "{what}");
        assert_eq!(q["state"], "client-state", "{what}");
        assert_eq!(q["iss"], ISSUER, "{what}");
        assert!(!q.contains_key("code"), "{what}");
    }
}

#[tokio::test]
async fn the_code_flow_issues_a_session() {
    let t = setup().await;
    let (code, verifier) = t.code(ada()).await;
    let reply = t.redeem(&code, &verifier).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.json());
    assert_eq!(reply.header(header::CACHE_CONTROL), Some("no-store"));
    let body = reply.json();
    assert_eq!(body["token_type"], "Bearer");
    assert_eq!(body["expires_in"], 3600);
    let s = tokens(&reply);
    assert!(!s.refresh.is_empty());

    let claims = t.claims(&s.access).await;
    let user: Uuid = claims.sub.parse().unwrap();
    let stored = t.store.user(&user).await.unwrap();
    assert_eq!(stored.dex_subject.as_deref(), Some("github-ada"));
    assert_eq!(stored.idp_groups, vec!["github/eng".to_owned()]);
    assert_eq!(claims.exp - claims.iat, 3600);
    // Dex's refresh token is kept, for later refreshes.
    assert_eq!(
        t.stored_dex_token(user).await,
        t.dex.live_token("github-ada")
    );
    assert!(t.dex.live_token("github-ada").is_some());
}

#[tokio::test]
async fn a_code_works_once() {
    let t = setup().await;
    let invalid_grant = (400, "invalid_grant".to_owned());

    // Used twice: the session it issued ends too (RFC 6749 section 4.1.2),
    // since the code may have been stolen.
    let (code, verifier) = t.code(ada()).await;
    let first = t.redeem(&code, &verifier).await;
    assert_eq!(first.status, StatusCode::OK);
    let first = tokens(&first);
    assert_eq!(
        t.redeem(&code, &verifier).await.oauth_error(),
        invalid_grant
    );
    assert_eq!(t.refresh(&first.refresh).await.oauth_error(), invalid_grant);
    assert_eq!(
        t.end_reason(&first.access).await.as_deref(),
        Some("code_reused")
    );

    // A wrong verifier uses the code up.
    let (code, verifier) = t.code(ada()).await;
    let (_, other) = pkce();
    assert_eq!(t.redeem(&code, &other).await.oauth_error(), invalid_grant);
    assert_eq!(
        t.redeem(&code, &verifier).await.oauth_error(),
        invalid_grant
    );

    // Another redirect URI.
    let (code, verifier) = t.code(ada()).await;
    let reply = t
        .post_form(
            "/oauth/token",
            &[
                ("grant_type", "authorization_code"),
                ("client_id", CLI),
                ("code", &code),
                ("redirect_uri", "http://127.0.0.1:43124/callback"),
                ("code_verifier", &verifier),
            ],
        )
        .await;
    assert_eq!(reply.oauth_error(), invalid_grant);

    // Another client: none but `sekisho-cli` is registered, so it is unknown,
    // and the code stays for its own client.
    let (code, verifier) = t.code(ada()).await;
    let reply = t
        .post_form(
            "/oauth/token",
            &[
                ("grant_type", "authorization_code"),
                ("client_id", "other-client"),
                ("code", &code),
                ("redirect_uri", REDIRECT),
                ("code_verifier", &verifier),
            ],
        )
        .await;
    assert_eq!(reply.oauth_error(), (401, "invalid_client".to_owned()));
    assert_eq!(t.redeem(&code, &verifier).await.status, StatusCode::OK);

    // After 60 s.
    let (code, verifier) = t.code(ada()).await;
    t.advance(Duration::seconds(61));
    assert_eq!(
        t.redeem(&code, &verifier).await.oauth_error(),
        invalid_grant
    );
}

#[tokio::test]
async fn a_disabled_user_is_refused_at_the_callback() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let user = t.user_of(&s.access).await;
    t.store
        .set_disabled(&user, true, t.now(), &AuditContext::system())
        .await
        .unwrap();

    let (reply, _) = t.browse(ada()).await;
    assert_eq!(reply.status, StatusCode::FOUND);
    let to = reply.location();
    assert!(to.as_str().starts_with(&format!("{REDIRECT}?")), "{to}");
    let q = query(&to);
    assert_eq!(q["error"], "access_denied");
    assert_eq!(q["state"], "client-state");
    assert_eq!(q["iss"], ISSUER);
    assert!(!q.contains_key("code"));
}

#[tokio::test]
async fn a_sign_in_without_a_dex_refresh_token_is_refused() {
    let t = setup().await;
    t.dex.withhold_refresh_tokens(true);
    let (reply, _) = t.browse(ada()).await;
    let q = query(&reply.location());
    assert_eq!(q["error"], "access_denied");
    assert_eq!(q["iss"], ISSUER);
    assert!(!q.contains_key("code"));
}

/// The end-to-end tests shorten access tokens; codes and refreshes both
/// issue the lifetime the state holds.
#[tokio::test]
async fn access_tokens_last_the_configured_lifetime() {
    let t = setup_with(time::Duration::seconds(20)).await;
    let (code, verifier) = t.code(ada()).await;
    let reply = t.redeem(&code, &verifier).await;
    assert_eq!(reply.json()["expires_in"], 20);
    let s = tokens(&reply);
    let claims = t.claims(&s.access).await;
    assert_eq!(claims.exp - claims.iat, 20);

    let reply = t.refresh(&s.refresh).await;
    assert_eq!(reply.json()["expires_in"], 20, "{:?}", reply.json());
    let claims = t.claims(&tokens(&reply).access).await;
    assert_eq!(claims.exp - claims.iat, 20);
}

/// Refreshed every day, a session still ends 7 days after its sign-in.
#[tokio::test]
async fn refreshing_never_moves_the_absolute_end() {
    let t = setup().await;
    let (mut s, user, session) = signed_in(&t, "ada").await;
    for _ in 1..7 {
        t.advance(Duration::days(1));
        s = t.refreshed(&s.refresh).await;
    }
    let ends = t.now() + Duration::days(1);
    t.advance(Duration::days(1));
    let reply = t.refresh(&s.refresh).await;
    assert_eq!(reply.oauth_error(), (400, "invalid_grant".to_owned()));
    // It has ended now: the same token again is one more refusal, no more.
    let again = t.refresh(&s.refresh).await;
    assert_eq!(again.oauth_error(), (400, "invalid_grant".to_owned()));

    let ended = t.events("session.ended").await;
    assert_eq!(ended.len(), 1, "{ended:#?}");
    assert_eq!(ended[0].reason.as_deref(), Some("absolute_limit"));
    assert_eq!(ended[0].actor_kind, "system");
    assert_eq!(ended[0].target_id, Some(user.to_string()));
    let expired_at = ends.format(&Rfc3339).unwrap();
    assert_eq!(
        details(&ended[0]),
        json!({"session": session, "client_id": CLI, "expired_at": expired_at})
    );
    let refused = t.events("token.refresh_refused").await;
    let reasons: Vec<_> = refused.iter().map(|r| r.reason.as_deref()).collect();
    assert_eq!(reasons, [Some("session_expired"), Some("session_ended")]);
    assert_eq!(refused[0].actor_id, Some(user));
    assert_eq!(refused[0].credential_id, Some(session));
}

/// The CLI trusts `expires_in`, and everyone else `exp`: both say when the
/// session ends, if that comes first.
#[tokio::test]
async fn an_access_token_never_outlives_its_session() {
    let t = setup().await;
    let signed_in_at = t.now();
    let (code, verifier) = t.code(ada()).await;
    let reply = t.redeem(&code, &verifier).await;
    assert_eq!(reply.json()["expires_in"], 3600);
    let first = tokens(&reply);
    let claims = t.claims(&first.access).await;
    assert_eq!(claims.exp, signed_in_at.unix_timestamp() + 3600);

    let end = signed_in_at + Duration::days(7);
    t.advance(Duration::days(7) - Duration::minutes(2));
    let reply = t.refresh(&first.refresh).await;
    assert_eq!(reply.json()["expires_in"], 120, "{}", reply.text());
    // How long the refresh token has isn't said, as before.
    assert!(reply.json().get("refresh_token_expires_in").is_none());
    let claims = t.claims(&tokens(&reply).access).await;
    assert_eq!(claims.exp, end.unix_timestamp());
    assert_eq!(claims.iat, t.now().unix_timestamp());
}

/// A session whose time is up while Dex answers ends there: nothing rotates,
/// and what Dex said about the person waits for their next sign-in.
#[tokio::test]
async fn a_refresh_that_crosses_the_end_is_refused() {
    let t = setup().await;
    let (s, user, session) = signed_in(&t, "ada").await;
    t.advance(Duration::days(7) - Duration::seconds(1));
    let moved = person("github-ada", "ada@example.com", &["eng", "ops"]);
    t.dex.set_identity(moved);
    let reply = t
        .refresh_racing(&s.refresh, async { t.advance(Duration::seconds(1)) })
        .await;
    assert_eq!(reply.oauth_error(), (400, "invalid_grant".to_owned()));
    assert!(reply.json().get("access_token").is_none());

    let ended = t.events("session.ended").await;
    assert_eq!(ended.len(), 1, "{ended:#?}");
    assert_eq!(ended[0].reason.as_deref(), Some("absolute_limit"));
    assert_eq!(ended[0].actor_kind, "system");
    let hidden = [s.refresh.clone(), s.access.clone()];
    let expected = [(
        "token.refresh_refused",
        "session_expired",
        Some(user),
        Some(session.clone()),
    )];
    assert_recorded(&t, &expected, &hidden).await;

    // The session's refresh token is the one it had.
    let (stored, rotated_at): (Vec<u8>, Option<OffsetDateTime>) =
        sqlx::query_as("select refresh_sha256, rotated_at from sessions where id = $1")
            .bind(session.parse::<Uuid>().unwrap())
            .fetch_one(t.store.pool())
            .await
            .unwrap();
    assert_eq!(stored, hash_secret(&s.refresh));
    assert_eq!(rotated_at, None);
    let known = t.store.user(&user).await.unwrap();
    assert_eq!(known.idp_groups, ["github/eng"]);
    // They were refused by no one: they sign in again.
    assert!(known.idp_refused_at.is_none());
    t.session(person("github-ada", "ada@example.com", &["eng"]))
        .await;
}

#[tokio::test]
async fn refresh_rechecks_dex_and_rotates() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let user = t.user_of(&s.access).await;
    let before = t.stored_dex_token(user).await.unwrap();

    // The identity provider moved Ada to another group.
    t.dex
        .set_identity(person("github-ada", "ada@example.com", &["eng", "ops"]));
    let next = t.refreshed(&s.refresh).await;
    assert_ne!(next.refresh, s.refresh);
    assert_eq!(t.dex.refreshes_shown(), vec![before.clone()]);
    let after = t.stored_dex_token(user).await.unwrap();
    assert_ne!(after, before);
    assert_eq!(Some(after), t.dex.live_token("github-ada"));
    assert_eq!(
        t.store.user(&user).await.unwrap().idp_groups,
        vec!["github/eng".to_owned(), "github/ops".to_owned()]
    );
    let claims = t.claims(&next.access).await;
    assert_eq!(claims.sid, t.claims(&s.access).await.sid);
    assert_eq!(claims.sub, user.to_string());

    // The old token, presented again at once, is only refused.
    let again = t.refresh(&s.refresh).await;
    assert_eq!(again.oauth_error(), (400, "invalid_grant".to_owned()));
    assert_eq!(
        again.json()["error_description"],
        "refresh token rotation in progress"
    );
    t.refreshed(&next.refresh).await;
}

#[tokio::test]
async fn a_dex_refusal_ends_every_session_of_the_user() {
    let t = setup().await;
    let first = t.session(ada()).await;
    let second = t.session(ada()).await;
    let user = t.user_of(&first.access).await;
    let key = t.key_for(user, "team").await;
    assert_eq!(t.key_state(&key).await, KeyState::Active);

    t.dex.revoke("github-ada");
    let reply = t.refresh(&first.refresh).await;
    assert_eq!(reply.oauth_error(), (400, "invalid_grant".to_owned()));
    let reply = t.refresh(&second.refresh).await;
    assert_eq!(reply.oauth_error(), (400, "invalid_grant".to_owned()));
    assert_eq!(t.key_state(&key).await, KeyState::Invalid);
    let stored = t.store.user(&user).await.unwrap();
    assert!(stored.idp_refused_at.is_some());
    assert_eq!(t.stored_dex_token(user).await, None);
    // Dex was asked once; the second session had already ended.
    assert_eq!(t.dex.refreshes_shown().len(), 1);

    // Signing in again brings the key back.
    t.session(ada()).await;
    assert_eq!(t.key_state(&key).await, KeyState::Active);
}

#[tokio::test]
async fn an_unreachable_dex_keeps_the_session() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let user = t.user_of(&s.access).await;
    let key = t.key_for(user, "team").await;
    for failure in [
        DexError::Unreachable("token endpoint: connection refused".into()),
        DexError::Unavailable("HTTP 500 from the token endpoint: invalid_request".into()),
    ] {
        t.dex.fail_refresh("github-ada", Some(failure.clone()));
        let reply = t.refresh(&s.refresh).await;
        assert_eq!(
            reply.oauth_error(),
            (503, "temporarily_unavailable".to_owned()),
            "{failure:?}"
        );
        assert_eq!(reply.header(header::CACHE_CONTROL), Some("no-store"));
    }
    assert_eq!(t.key_state(&key).await, KeyState::Active);
    assert!(t.store.user(&user).await.unwrap().idp_refused_at.is_none());

    // The same refresh token works once Dex is back.
    t.dex.fail_refresh("github-ada", None);
    t.refreshed(&s.refresh).await;
}

/// Dex rotated the token but its answer never arrived (the connection
/// dropped, or Sekisho stopped waiting). Asked again at once, within Dex's
/// reuse interval, Dex hands back the token it rotated to, so Sekisho keeps
/// it rather than meet Dex's refusal of the old one later.
#[tokio::test]
async fn a_lost_dex_answer_is_asked_again() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let user = t.user_of(&s.access).await;
    t.dex.reuse_interval(StdDuration::from_secs(30));
    t.dex.lose_refresh_answers(1);
    let next = t.refreshed(&s.refresh).await;
    let shown = t.dex.refreshes_shown();
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert_eq!(shown[0], shown[1]);
    assert_eq!(
        t.stored_dex_token(user).await,
        t.dex.live_token("github-ada")
    );

    // The token kept is Dex's live one, not one only the reuse interval
    // still takes.
    t.dex.reuse_interval(StdDuration::ZERO);
    t.refreshed(&next.refresh).await;
    assert!(t.store.user(&user).await.unwrap().idp_refused_at.is_none());
}

#[tokio::test]
async fn concurrent_refreshes_share_one_dex_token() {
    let t = setup().await;
    let mut a = t.session(ada()).await;
    let mut b = t.session(ada()).await;
    t.dex.delay_refresh(StdDuration::from_millis(20));
    for round in 0..10 {
        let (ra, rb) = tokio::join!(t.refresh(&a.refresh), t.refresh(&b.refresh));
        assert_eq!(ra.status, StatusCode::OK, "round {round}: {:?}", ra.json());
        assert_eq!(rb.status, StatusCode::OK, "round {round}: {:?}", rb.json());
        (a, b) = (tokens(&ra), tokens(&rb));
    }
    let shown = t.dex.refreshes_shown();
    assert_eq!(shown.len(), 20);
    let distinct: HashSet<&String> = shown.iter().collect();
    assert_eq!(distinct.len(), 20, "Dex saw a token twice: {shown:?}");
}

#[tokio::test]
async fn a_client_hanging_up_mid_refresh_keeps_the_rotated_dex_token() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let user = t.user_of(&s.access).await;
    let before = t.stored_dex_token(user).await.unwrap();
    t.dex.delay_refresh(StdDuration::from_millis(500));

    let hung_up = tokio::time::timeout(
        StdDuration::from_millis(100),
        t.app.clone().oneshot(T::refresh_request(&s.refresh)),
    )
    .await;
    assert!(hung_up.is_err(), "the refresh should still be waiting");
    tokio::time::sleep(StdDuration::from_millis(900)).await;

    let rotated = t.dex.live_token("github-ada").unwrap();
    assert_ne!(rotated, before);
    assert_eq!(t.stored_dex_token(user).await, Some(rotated));
    // The client never got a new refresh token, so its old one still works.
    t.dex.delay_refresh(StdDuration::ZERO);
    t.refreshed(&s.refresh).await;
    let shown = t.dex.refreshes_shown();
    let distinct: HashSet<&String> = shown.iter().collect();
    assert_eq!(distinct.len(), shown.len(), "{shown:?}");
}

#[tokio::test]
async fn a_browser_leaving_the_callback_keeps_dex_s_new_token() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let user = t.user_of(&s.access).await;
    t.dex.delay_sign_in(StdDuration::from_millis(500));

    // Ada signs in again and closes the tab while Dex answers: Dex has
    // already replaced the token Sekisho holds.
    let left = tokio::time::timeout(StdDuration::from_millis(100), t.browse(ada())).await;
    assert!(left.is_err(), "the callback should still be waiting");
    tokio::time::sleep(StdDuration::from_millis(900)).await;

    let live = t.dex.live_token("github-ada");
    assert!(live.is_some());
    assert_eq!(t.stored_dex_token(user).await, live);
    // So the first session still refreshes.
    t.refreshed(&s.refresh).await;
}

#[tokio::test]
async fn a_sign_in_during_a_refresh_ends_no_session() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let user = t.user_of(&s.access).await;
    t.dex.delay_refresh(StdDuration::from_millis(400));

    // Ada signs in on another machine while this session refreshes: Dex
    // replaces the refresh token Sekisho is replaying.
    let refresh = {
        let app = t.app.clone();
        let request = T::refresh_request(&s.refresh);
        tokio::spawn(async move { app.oneshot(request).await.unwrap().status() })
    };
    tokio::time::sleep(StdDuration::from_millis(100)).await;
    let other = t.session(ada()).await;
    assert_eq!(refresh.await.unwrap(), StatusCode::OK);

    t.dex.delay_refresh(StdDuration::ZERO);
    assert!(t.store.user(&user).await.unwrap().idp_refused_at.is_none());
    t.refreshed(&other.refresh).await;
}

/// Dex has replaced Ada's refresh token, and its answer to her sign-in is
/// still on its way: Sekisho holds only the old token, which Dex refuses.
/// The refresh waits for the sign-in instead of taking that for a refusal.
#[tokio::test]
async fn a_refresh_waits_for_a_sign_in_dex_has_already_answered() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let user = t.user_of(&s.access).await;
    let key = t.key_for(user, "team").await;
    let refreshed = t
        .while_dex_answers_a_sign_in(ada(), t.refresh(&s.refresh))
        .await;
    assert_eq!(refreshed.status, StatusCode::OK, "{:?}", refreshed.json());
    assert_eq!(t.end_reason(&s.access).await, None);
    assert_eq!(t.key_state(&key).await, KeyState::Active);
    assert!(t.store.user(&user).await.unwrap().idp_refused_at.is_none());
    assert_eq!(
        t.stored_dex_token(user).await,
        t.dex.live_token("github-ada")
    );
}

/// The same for the daily check, where nobody is there to sign in again.
#[tokio::test]
async fn the_daily_check_waits_for_a_sign_in_dex_has_already_answered() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let user = t.user_of(&s.access).await;
    let checked = t
        .while_dex_answers_a_sign_in(ada(), revalidate(&t.state, user))
        .await;
    assert_eq!(checked, Ok(()));
    assert_eq!(t.end_reason(&s.access).await, None);
}

/// A sign-in whose replica stopped holds nothing up.
#[tokio::test]
async fn a_sign_in_left_behind_doesn_t_delay_a_refusal() {
    let t = setup().await;
    let s = t.session(ada()).await;
    t.dex.revoke("github-ada");
    sqlx::query("insert into dex_exchanges (started_at) values (now() - interval '16 seconds')")
        .execute(t.store.pool())
        .await
        .unwrap();
    let reply = tokio::time::timeout(StdDuration::from_secs(5), t.refresh(&s.refresh))
        .await
        .expect("the refusal doesn't wait");
    assert_eq!(reply.oauth_error(), (400, "invalid_grant".to_owned()));
}

/// A refresh holds its session, so it waits only a few seconds for a sign-in
/// that takes long, and changes nothing.
#[tokio::test]
async fn a_refresh_gives_up_on_a_slow_sign_in() {
    let t = setup().await;
    let s = t.session(ada()).await;
    t.dex.fail_refresh(
        "github-ada",
        Some(DexError::Refused("invalid_grant".into())),
    );
    let slow = t.store.begin_dex_exchange().await.unwrap();
    let reply = tokio::time::timeout(StdDuration::from_secs(12), t.refresh(&s.refresh))
        .await
        .expect("it gives up before the sign-in runs out");
    assert_eq!(
        reply.oauth_error(),
        (503, "temporarily_unavailable".to_owned())
    );
    t.store.end_dex_exchange(&slow).await.unwrap();
    t.dex.fail_refresh("github-ada", None);
    t.refreshed(&s.refresh).await;
}

/// The person signs in while Dex's refusal is being recorded. It no longer
/// counts: a refresh is told to try again, and the daily check asks again.
#[tokio::test]
async fn a_refusal_overtaken_by_a_sign_in_ends_nothing() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let user = t.user_of(&s.access).await;
    // Dex refuses Ada's token, and her row is held by a sign-in.
    let sign_in = async || {
        t.dex.fail_refresh(
            "github-ada",
            Some(DexError::Refused("invalid_grant".into())),
        );
        let mut tx = t.store.pool().begin().await.unwrap();
        sqlx::query(
            "update users set last_sign_in_at = last_sign_in_at + interval '1 second' \
             where id = $1",
        )
        .bind(user)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx
    };
    // It commits once the refusal waits for that row.
    let finish = async |tx: sqlx::Transaction<'static, sqlx::Postgres>| {
        t.until_a_lock_is_waited_on().await;
        t.dex.fail_refresh("github-ada", None);
        tx.commit().await.unwrap();
    };

    let tx = sign_in().await;
    let (reply, ()) = tokio::join!(t.refresh(&s.refresh), finish(tx));
    assert_eq!(
        reply.oauth_error(),
        (503, "temporarily_unavailable".to_owned())
    );
    assert_eq!(t.end_reason(&s.access).await, None);
    let next = t.refreshed(&s.refresh).await;

    let tx = sign_in().await;
    let (checked, ()) = tokio::join!(revalidate(&t.state, user), finish(tx));
    assert_eq!(checked, Ok(()));
    t.refreshed(&next.refresh).await;
}

/// However a sign-in ends, its note goes with it.
#[tokio::test]
async fn a_finished_sign_in_leaves_nothing_pending() {
    let t = setup().await;
    t.session(ada()).await;
    assert!(t.store.pending_dex_exchanges().await.unwrap().is_empty());
    t.dex
        .fail_sign_in(Some(DexError::Unavailable("HTTP 500".into())));
    let (reply, _) = t.browse(ada()).await;
    assert!(query(&reply.location()).contains_key("error"));
    assert!(t.store.pending_dex_exchanges().await.unwrap().is_empty());
}

/// Somebody else's sign-in only delays a real refusal.
#[tokio::test]
async fn a_refusal_stands_once_anothers_sign_in_is_over() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let user = t.user_of(&s.access).await;
    t.dex.revoke("github-ada");
    let bob = person("github-bob", "bob@example.com", &["eng"]);
    let reply = t
        .while_dex_answers_a_sign_in(bob, t.refresh(&s.refresh))
        .await;
    assert_eq!(reply.oauth_error(), (400, "invalid_grant".to_owned()));
    assert_eq!(
        t.end_reason(&s.access).await.as_deref(),
        Some("idp_refused")
    );
    assert!(t.store.user(&user).await.unwrap().idp_refused_at.is_some());
}

#[tokio::test]
async fn disabling_a_person_mid_refresh_ends_the_refresh() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let user = t.user_of(&s.access).await;
    let reply = t
        .refresh_racing(&s.refresh, async {
            t.store
                .set_disabled(&user, true, t.now(), &AuditContext::system())
                .await
                .unwrap();
        })
        .await;
    assert_eq!(reply.oauth_error(), (400, "invalid_grant".to_owned()));
    assert_eq!(t.end_reason(&s.access).await.as_deref(), Some("disabled"));
}

#[tokio::test]
async fn offboarding_a_person_mid_refresh_ends_the_refresh() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let user = t.user_of(&s.access).await;
    let reply = t
        .refresh_racing(&s.refresh, async {
            t.store
                .offboard(&user, None, t.now(), &AuditContext::system())
                .await
                .unwrap();
        })
        .await;
    assert_eq!(reply.oauth_error(), (400, "invalid_grant".to_owned()));
    assert_eq!(t.end_reason(&s.access).await.as_deref(), Some("offboarded"));
    assert_eq!(t.stored_dex_token(user).await, None);
}

/// A connector deleted while a refresh waits on Dex refuses its people: what
/// Dex answers the refresh doesn't undo it.
#[tokio::test]
async fn a_connector_deleted_mid_refresh_still_refuses() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let user = t.user_of(&s.access).await;
    let key = t.key_for(user, "team").await;
    let reply = t
        .refresh_racing(&s.refresh, async {
            t.store
                .connector_deleted("github", t.now(), &AuditContext::system())
                .await
                .unwrap();
        })
        .await;
    assert_eq!(reply.oauth_error(), (400, "invalid_grant".to_owned()));
    assert_eq!(
        t.end_reason(&s.access).await.as_deref(),
        Some("connector_deleted")
    );
    assert!(t.store.user(&user).await.unwrap().idp_refused_at.is_some());
    assert_eq!(t.key_state(&key).await, KeyState::Invalid);
    assert_eq!(t.stored_dex_token(user).await, None);
}

#[tokio::test]
async fn revoking_a_refresh_token_ends_its_session() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let reply = t
        .post_form(
            "/oauth/revoke",
            &[("token", &s.refresh), ("client_id", CLI)],
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        t.refresh(&s.refresh).await.oauth_error(),
        (400, "invalid_grant".to_owned())
    );

    // An access token ends its session too.
    let s = t.session(ada()).await;
    let reply = t
        .post_form(
            "/oauth/revoke",
            &[
                ("token", &s.access),
                ("token_type_hint", "access_token"),
                ("client_id", CLI),
            ],
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        t.refresh(&s.refresh).await.oauth_error(),
        (400, "invalid_grant".to_owned())
    );

    // Unknown tokens are fine.
    for token in ["not-a-token", "eyJhbGciOiJub25lIn0.e30.x"] {
        let reply = t
            .post_form("/oauth/revoke", &[("token", token), ("client_id", CLI)])
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{token}");
    }
}

#[tokio::test]
async fn revoking_a_resource_token_ends_its_session_for_its_own_client() {
    let t = setup().await;
    let s = t.session(ada()).await;
    let aud = format!("{ISSUER}/env/pay/mcp");
    let bound = sekisho_testkit::people::rebound(&t.store, &t.sb, &s.access, &aud).await;
    let foreign = sekisho_testkit::people::rebound(
        &t.store,
        &t.sb,
        &s.access,
        "https://evil.test/env/pay/mcp",
    )
    .await;
    // Neither another gateway's audience nor an unknown client ends it.
    for (token, client) in [(&foreign, CLI), (&bound, "someone-else")] {
        let reply = t
            .post_form("/oauth/revoke", &[("token", token), ("client_id", client)])
            .await;
        assert_eq!(reply.status, StatusCode::OK);
    }
    let refreshed = t.refresh(&s.refresh).await;
    assert_eq!(refreshed.status, StatusCode::OK);
    let next = refreshed.json()["refresh_token"]
        .as_str()
        .unwrap()
        .to_owned();

    let reply = t
        .post_form("/oauth/revoke", &[("token", &bound), ("client_id", CLI)])
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        t.refresh(&next).await.oauth_error(),
        (400, "invalid_grant".to_owned())
    );
}

#[tokio::test]
async fn the_sweep_makes_a_dropped_owners_keys_invalid() {
    let t = setup().await;
    let bob = person("github-bob", "bob@example.com", &["eng"]);
    let carol = person("github-carol", "carol@example.com", &["eng"]);
    let ada_session = t.session(ada()).await;
    let ada_id = t.user_of(&ada_session.access).await;
    let bob_id = t.user_of(&t.session(bob).await.access).await;
    let carol_id = t.user_of(&t.session(carol).await.access).await;
    let ada_key = t.key_for(ada_id, "team-a").await;
    t.key_for(bob_id, "team-b").await;
    let carol_key = t.key_for(carol_id, "team-c").await;

    // Dex refuses Ada's token; Bob's check fails on Dex's side (HTTP 500,
    // as Dex v2.46.1 answers a connector's refusal); Carol passes.
    t.dex.revoke("github-ada");
    t.dex.fail_refresh(
        "github-bob",
        Some(DexError::Unavailable(
            "HTTP 500 from the token endpoint".into(),
        )),
    );
    let report = check_key_owners(&t.state, t.now()).await.unwrap();
    assert_eq!(
        report,
        SweepReport {
            claimed: 3,
            passed: 1,
            refused: 1,
            kept: 1,
            released: 0
        }
    );
    assert_eq!(t.key_state(&ada_key).await, KeyState::Invalid);
    assert_eq!(t.key_state(&carol_key).await, KeyState::Active);
    assert_eq!(
        t.refresh(&ada_session.refresh).await.oauth_error(),
        (400, "invalid_grant".to_owned())
    );

    // Nobody is due again today: Bob keeps his claim after Dex's 500.
    t.advance(Duration::minutes(10));
    let report = check_key_owners(&t.state, t.now()).await.unwrap();
    assert_eq!(report.claimed, 0, "{report:?}");

    // A day later Dex can't be reached: the claims go back, and the sweep
    // stops at the first unreachable answer.
    t.advance(Duration::hours(25));
    t.dex.fail_refresh(
        "github-bob",
        Some(DexError::Unreachable(
            "token endpoint: connection refused".into(),
        )),
    );
    t.dex.fail_refresh(
        "github-carol",
        Some(DexError::Unreachable(
            "token endpoint: connection refused".into(),
        )),
    );
    let asked = t.dex.refreshes_shown().len();
    let report = check_key_owners(&t.state, t.now()).await.unwrap();
    assert_eq!(
        report,
        SweepReport {
            claimed: 2,
            passed: 0,
            refused: 0,
            kept: 0,
            released: 2
        }
    );
    // One person, asked twice: once more in case Dex's answer was lost.
    assert_eq!(t.dex.refreshes_shown().len(), asked + 2);

    // The next sweep tries them again, and Dex is back.
    t.dex.fail_refresh("github-bob", None);
    t.dex.fail_refresh("github-carol", None);
    t.advance(Duration::minutes(10));
    let report = check_key_owners(&t.state, t.now()).await.unwrap();
    assert_eq!((report.claimed, report.passed), (2, 2), "{report:?}");
    assert_eq!(t.key_state(&carol_key).await, KeyState::Active);
}

#[tokio::test]
async fn a_forwarded_dex_link_signs_nobody_in() {
    let t = setup().await;
    let (_, challenge) = pkce();
    // The sign-in is bound to the browser that started it.
    let to_dex = t.authorize_ok(&challenge).await;
    let binding = to_dex.header(header::SET_COOKIE).unwrap().to_owned();
    assert!(binding.starts_with("__Host-sekisho_signin_"), "{binding}");
    for attribute in ["HttpOnly", "Secure", "SameSite=Lax", "Path=/"] {
        assert!(binding.contains(attribute), "{binding}");
    }

    // An attacker forwards Dex's link; the victim signs in to Dex in a
    // browser without the cookie, or with another sign-in's.
    let other = t.authorize_ok(&challenge).await;
    for cookies in [String::new(), other.cookies()] {
        let to_dex = t.authorize_ok(&challenge).await;
        let reply = t.back_from_dex(&to_dex.location(), ada(), &cookies).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{cookies:?}");
        assert!(reply.header(header::LOCATION).is_none(), "{cookies:?}");
    }
    assert!(t.store.list_users().await.unwrap().is_empty());
    assert!(t.dex.live_token("github-ada").is_none());

    // The browser that started it signs in.
    let reply = t
        .back_from_dex(&to_dex.location(), ada(), &to_dex.cookies())
        .await;
    assert_eq!(reply.status, StatusCode::FOUND);
    assert!(query(&reply.location()).contains_key("code"));
}

#[tokio::test]
async fn dex_errors_reach_the_client_for_what_they_are() {
    let t = setup().await;
    let (_, challenge) = pkce();
    // RFC 6749 section 4.1.2.1: a refusal is access_denied; Dex failing is
    // server_error or temporarily_unavailable, which a client may retry.
    for (dex_says, client_gets) in [
        (Some("access_denied"), "access_denied"),
        (Some("temporarily_unavailable"), "temporarily_unavailable"),
        (Some("server_error"), "server_error"),
        (Some("invalid_scope"), "server_error"),
        (Some("<script>"), "server_error"),
        // Neither a code nor an error.
        (None, "server_error"),
    ] {
        let to_dex = t.authorize_ok(&challenge).await;
        let state = query(&to_dex.location())["state"].clone();
        let mut back = url::Url::parse("http://in-process/oauth/callback").unwrap();
        back.query_pairs_mut().append_pair("state", &state);
        if let Some(error) = dex_says {
            back.query_pairs_mut().append_pair("error", error);
        }
        let reply = t
            .get_with(
                &format!("/oauth/callback?{}", back.query().unwrap()),
                &to_dex.cookies(),
            )
            .await;
        assert_eq!(reply.status, StatusCode::FOUND, "{dex_says:?}");
        let to = reply.location();
        assert!(to.as_str().starts_with(&format!("{REDIRECT}?")), "{to}");
        let q = query(&to);
        assert_eq!(q["error"], client_gets, "{dex_says:?}");
        assert_eq!(q["state"], "client-state");
        assert_eq!(q["iss"], ISSUER);
        assert!(!q.contains_key("code"));
    }
}

/// A token's header `alg`.
fn alg_of(token: &str) -> String {
    use base64::Engine;
    let header = token.split('.').next().unwrap();
    let header: serde_json::Value = serde_json::from_slice(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(header)
            .unwrap(),
    )
    .unwrap();
    header["alg"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_session_started_before_the_switch_keeps_working() {
    use sekisho_core::session_token::{SigningAlgorithm, SigningKey};
    let t = setup().await;
    // An install from before ES384 (D327): its one signing key is Ed25519.
    sqlx::query("delete from signing_keys")
        .execute(t.store.pool())
        .await
        .unwrap();
    let old = SigningKey::generate_with(SigningAlgorithm::EdDsa);
    sqlx::query(
        "insert into signing_keys (kid, alg, seed_ciphertext, public_x, not_before) \
         values ($1, 'EdDSA', $2, $3, $4)",
    )
    .bind(old.kid())
    .bind(t.sb.seal(&old.private_bytes()))
    .bind(old.public().key)
    .bind(t.now() - Duration::days(3))
    .execute(t.store.pool())
    .await
    .unwrap();
    t.state.cache.reload(&t.store).await.unwrap();
    let s = t.session(ada()).await;
    assert_eq!(alg_of(&s.access), "EdDSA");
    let sid = t.claims(&s.access).await.sid;

    // The first start after the upgrade publishes an ES384 key at once...
    assert!(
        t.store
            .rotate_signing_key(&t.sb, t.now(), false, &AuditContext::system())
            .await
            .unwrap()
    );
    let jwks = t.get("/oauth/jwks").await.json();
    let mut kinds: Vec<&str> = jwks["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["kty"].as_str().unwrap())
        .collect();
    kinds.sort();
    assert_eq!(kinds, ["EC", "OKP"]);
    // ...and until it signs, a minute later, the EdDSA key does: the
    // session's refresh gets an EdDSA access token still, and the one issued
    // before the switch verifies.
    assert_eq!(t.claims(&s.access).await.sid, sid);
    let mid = t.refreshed(&s.refresh).await;
    assert_eq!(alg_of(&mid.access), "EdDSA");

    // From then on a refresh gets an ES384 token, in the same session, and
    // the tokens made before the switch verify until they expire.
    t.advance(Duration::seconds(61));
    let next = t.refreshed(&mid.refresh).await;
    assert_eq!(alg_of(&next.access), "ES384");
    assert_eq!(t.claims(&next.access).await.sid, sid);
    t.advance(Duration::minutes(30));
    assert_eq!(t.claims(&s.access).await.sid, sid);
    assert_eq!(t.claims(&mid.access).await.sid, sid);
    assert_eq!(t.claims(&next.access).await.sid, sid);
}

/// A refresh token presented again is recorded with its session and person,
/// and then the ended session is (D359). No token is in any row.
#[tokio::test]
async fn a_reused_refresh_token_is_recorded() {
    let t = setup().await;
    let first = t.session(ada()).await;
    let ada_id = t.user_of(&first.access).await;
    let session = t.claims(&first.access).await.sid;
    let next = t.refreshed(&first.refresh).await;
    t.advance(Duration::seconds(11));
    for token in [&first.refresh, &next.refresh] {
        assert_eq!(
            t.refresh(token).await.oauth_error(),
            (400, "invalid_grant".to_owned())
        );
    }

    let rows = t.refusals().await;
    let seen: Vec<_> = rows
        .iter()
        .map(|r| (r.event.as_str(), r.reason.as_deref().unwrap()))
        .collect();
    assert_eq!(
        seen,
        [
            ("token.refresh_refused", "refresh_reused"),
            ("token.refresh_refused", "session_ended"),
        ]
    );
    for row in rows {
        assert_eq!(row.outcome, "failure");
        assert_eq!(row.actor_kind, "person");
        assert_eq!(row.actor_id, Some(ada_id));
        assert_eq!(row.actor_name.as_deref(), Some("ada@example.com"));
        assert_eq!(row.credential_kind.as_deref(), Some("session"));
        assert_eq!(row.credential_id.as_deref(), Some(session.as_str()));
        assert_eq!(row.route.as_deref(), Some("oauth"));
        for token in [&first.refresh, &next.refresh, &first.access, &next.access] {
            assert!(!row.text.contains(token.as_str()), "{}", row.text);
        }
    }
}

/// A resource that names no MCP endpoint, or two of them, is refused before
/// the subject token is read: the record names nobody.
#[tokio::test]
async fn an_exchange_for_no_endpoint_is_recorded() {
    let t = setup().await;
    let cli = t.session(ada()).await;
    let one = format!("{ISSUER}/env/nowhere-zq4711/mcp");
    let elsewhere = "https://elsewhere.example.com/nowhere-zq4712";
    for resources in [vec![elsewhere], vec![one.as_str(), one.as_str()]] {
        let mut form = vec![
            (
                "grant_type",
                "urn:ietf:params:oauth:grant-type:token-exchange",
            ),
            ("client_id", CLI),
            ("subject_token", cli.access.as_str()),
            (
                "subject_token_type",
                "urn:ietf:params:oauth:token-type:access_token",
            ),
        ];
        form.extend(resources.iter().map(|resource| ("resource", *resource)));
        let reply = t.post_form("/oauth/token", &form).await;
        assert_eq!(reply.oauth_error(), (400, "invalid_target".to_owned()));
    }
    let rows = t.refusals().await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    let row = &rows[0];
    assert_eq!(row.event, "token.exchange_refused");
    assert_eq!(row.reason.as_deref(), Some("invalid_target"));
    assert_eq!(row.count, 2);
    assert_eq!(row.actor_kind, "anonymous");
    assert_eq!(row.credential_id, None);
    for hidden in [cli.access.as_str(), "zq4711", "zq4712"] {
        assert!(!row.text.contains(hidden), "{}", row.text);
    }
}

/// A refused token exchange is recorded with who asked and why.
#[tokio::test]
async fn a_refused_exchange_is_recorded() {
    let t = setup().await;
    let cli = t.session(ada()).await;
    let ada_id = t.user_of(&cli.access).await;
    let session = t.claims(&cli.access).await.sid;
    let resource = format!("{ISSUER}/env/nowhere-zq4711/mcp");
    let reply = t
        .post_form(
            "/oauth/token",
            &[
                (
                    "grant_type",
                    "urn:ietf:params:oauth:grant-type:token-exchange",
                ),
                ("client_id", CLI),
                ("subject_token", &cli.access),
                (
                    "subject_token_type",
                    "urn:ietf:params:oauth:token-type:access_token",
                ),
                ("resource", &resource),
            ],
        )
        .await;
    assert_eq!(reply.oauth_error(), (400, "invalid_target".to_owned()));

    let rows = t.refusals().await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    let row = &rows[0];
    assert_eq!(row.event, "token.exchange_refused");
    assert_eq!(row.reason.as_deref(), Some("no_access"));
    assert_eq!(row.actor_id, Some(ada_id));
    assert_eq!(row.credential_id.as_deref(), Some(session.as_str()));
    for hidden in [cli.access.as_str(), "zq4711"] {
        assert!(!row.text.contains(hidden), "{}", row.text);
    }
}

#[tokio::test]
async fn a_code_used_twice_is_recorded() {
    let t = setup().await;
    let (code, verifier) = t.code(ada()).await;
    let first = t.redeem(&code, &verifier).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text());
    assert_eq!(
        t.redeem(&code, &verifier).await.oauth_error(),
        (400, "invalid_grant".to_owned())
    );

    let rows = t.refusals().await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    let row = &rows[0];
    assert_eq!(row.event, "auth.refused");
    assert_eq!(row.reason.as_deref(), Some("invalid_grant"));
    assert_eq!(row.actor_name.as_deref(), Some("ada@example.com"));
    assert_eq!(row.credential_kind.as_deref(), Some("session"));
    assert!(row.credential_id.is_some());
    for hidden in [&code, &verifier] {
        assert!(!row.text.contains(hidden.as_str()), "{}", row.text);
    }
}

#[tokio::test]
async fn an_unknown_client_and_a_bad_device_code_are_recorded() {
    let t = setup().await;
    let unknown = t
        .post_form(
            "/oauth/token",
            &[
                ("grant_type", "refresh_token"),
                ("client_id", "nosuch-zq4711"),
                ("refresh_token", "guess-zq4711"),
            ],
        )
        .await;
    assert_eq!(unknown.oauth_error(), (401, "invalid_client".to_owned()));
    let device = t
        .post_form(
            "/oauth/token",
            &[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", CLI),
                ("device_code", "guess-zq4711"),
            ],
        )
        .await;
    assert_eq!(device.oauth_error(), (400, "invalid_grant".to_owned()));

    let rows = t.refusals().await;
    let seen: Vec<_> = rows
        .iter()
        .map(|r| (r.event.as_str(), r.reason.as_deref().unwrap()))
        .collect();
    assert_eq!(
        seen,
        [
            ("auth.refused", "invalid_client"),
            ("auth.refused", "invalid_grant"),
        ]
    );
    for row in &rows {
        assert_eq!(row.actor_kind, "anonymous");
        assert_eq!(row.credential_id, None);
        assert!(!row.text.contains("zq4711"), "{}", row.text);
    }
}

/// The record of one refusal: its event and reason, and the person and
/// session it names, if any.
type Recorded = (&'static str, &'static str, Option<Uuid>, Option<String>);

/// That the rows are exactly `expected`, in order, and none holds any of
/// `hidden`.
async fn assert_recorded(t: &T, expected: &[Recorded], hidden: &[String]) {
    let rows = t.refusals().await;
    assert_eq!(rows.len(), expected.len(), "{rows:#?}");
    for (row, (event, reason, user, session)) in rows.iter().zip(expected) {
        assert_eq!(
            (row.event.as_str(), row.reason.as_deref()),
            (*event, Some(*reason))
        );
        assert_eq!(row.outcome, "failure", "{reason}");
        assert_eq!(row.route.as_deref(), Some("oauth"), "{reason}");
        let actor = if user.is_some() {
            "person"
        } else {
            "anonymous"
        };
        assert_eq!((row.actor_kind.as_str(), row.actor_id), (actor, *user));
        assert_eq!(&row.credential_id, session, "{reason}");
        for secret in hidden {
            assert!(!row.text.contains(secret), "{reason}: {}", row.text);
        }
    }
}

/// A signed-in person of their own, so that what happens to them touches no
/// one else: their tokens, ID and session ID.
async fn signed_in(t: &T, name: &str) -> (Tokens, Uuid, String) {
    let who = person(
        &format!("github-{name}"),
        &format!("{name}@example.com"),
        &["eng"],
    );
    let tokens = t.session(who).await;
    let user = t.user_of(&tokens.access).await;
    let session = t.claims(&tokens.access).await.sid;
    (tokens, user, session)
}

async fn disable_alone(t: &T, user: Uuid) {
    // Only the mark: disabling a person through the store ends their
    // sessions, and the refusal would be for that.
    sqlx::query("update users set disabled_at = now() where id = $1")
        .bind(user)
        .execute(t.store.pool())
        .await
        .unwrap();
}

/// Dex sends the browser back with `error`, in the browser that started.
async fn back_with(t: &T, error: &str) -> Reply {
    let (_, challenge) = pkce();
    let to_dex = t.authorize_ok(&challenge).await;
    let state = query(&to_dex.location())["state"].clone();
    t.get_with(
        &format!("/oauth/callback?state={state}&error={error}"),
        &to_dex.cookies(),
    )
    .await
}

#[tokio::test]
async fn a_session_leads_to_its_sign_in() {
    let t = setup().await;
    let (code, verifier) = t.code(ada()).await;
    let reply = t.redeem(&code, &verifier).await;
    let tokens = tokens(&reply);
    let user = t.user_of(&tokens.access).await;
    let session = t.claims(&tokens.access).await.sid;

    let rows = t.sign_in_rows().await;
    let seen: Vec<_> = rows
        .iter()
        .map(|r| (r.event.as_str(), r.outcome.as_str(), r.actor_id))
        .collect();
    assert_eq!(
        seen,
        [
            ("auth.succeeded", "success", Some(user)),
            ("session.opened", "success", Some(user)),
        ]
    );
    // The session's own record names it; the person, the client and the time
    // lead back to how they signed in.
    let [signed_in, opened] = &rows[..] else {
        unreachable!()
    };
    assert_eq!(opened.credential_kind.as_deref(), Some("session"));
    assert_eq!(opened.credential_id.as_deref(), Some(session.as_str()));
    assert_eq!(details(opened), json!({"client_id": CLI}));
    assert_eq!(signed_in.actor_name.as_deref(), Some("ada@example.com"));
    assert_eq!(signed_in.credential_id, None);
    assert_eq!(
        details(signed_in),
        json!({"connector": "github", "flow": "code", "client_id": CLI})
    );

    // Signing out: the person's own session is what they acted with.
    t.post_form(
        "/oauth/revoke",
        &[("client_id", CLI), ("token", &tokens.refresh)],
    )
    .await;
    let ended = t.events("session.ended").await;
    assert_eq!(ended.len(), 1, "{ended:#?}");
    assert_eq!(ended[0].reason.as_deref(), Some("revoked"));
    assert_eq!(ended[0].actor_id, Some(user));
    assert_eq!(ended[0].credential_id.as_deref(), Some(session.as_str()));
    assert_eq!(ended[0].target_id, Some(user.to_string()));
    let secrets = [&code, &verifier, &tokens.access, &tokens.refresh];
    assert_hidden(&t, &secrets.map(String::as_str)).await;
}

/// The access token's revocation names its person too, and a code used twice
/// ends the session it opened as Sekisho's own doing.
#[tokio::test]
async fn a_revoked_and_a_stolen_session_end_by_different_hands() {
    let t = setup().await;
    let (revoked, ada_id, revoked_id) = signed_in(&t, "ada").await;
    t.post_form(
        "/oauth/revoke",
        &[("client_id", CLI), ("token", &revoked.access)],
    )
    .await;
    let bob = person("github-bob", "bob@example.com", &["eng"]);
    let (code, verifier) = t.code(bob).await;
    assert_eq!(t.redeem(&code, &verifier).await.status, StatusCode::OK);
    t.redeem(&code, &verifier).await;

    let ended = t.events("session.ended").await;
    assert_eq!(ended.len(), 2, "{ended:#?}");
    assert_eq!(ended[0].reason.as_deref(), Some("revoked"));
    assert_eq!(ended[0].actor_id, Some(ada_id));
    assert_eq!(ended[0].actor_name.as_deref(), Some("ada@example.com"));
    assert_eq!(ended[0].credential_id, Some(revoked_id));
    assert_eq!(ended[1].reason.as_deref(), Some("code_reused"));
    assert_eq!(ended[1].actor_kind, "system");
    assert_eq!(ended[1].credential_id, None);
    assert_eq!(ended[1].target_name.as_deref(), Some("bob@example.com"));
    assert_hidden(&t, &[&code, &verifier, &revoked.access]).await;
}

/// Signing in is one record, written with its last write: when that fails, so
/// did the sign-in, and nobody is told they were refused.
#[tokio::test]
async fn a_sign_in_whose_dex_token_isnt_kept_is_not_a_success() {
    let t = setup().await;
    sqlx::query("alter table dex_tokens rename to away")
        .execute(t.store.pool())
        .await
        .unwrap();
    let (reply, _) = t.browse(ada()).await;
    assert_eq!(query(&reply.location())["error"], "server_error");
    let rows = t.sign_in_rows().await;
    assert!(rows.is_empty(), "{rows:#?}");
}

#[tokio::test]
async fn each_refused_sign_in_has_its_reason() {
    let t = setup().await;
    let (_, challenge) = pkce();
    // Somebody Dex and Sekisho know, now disabled.
    let user = t.user_of(&t.session(ada()).await.access).await;
    disable_alone(&t, user).await;
    let mut hidden = Vec::new();

    // The callback's `state` is unknown: used up, or too old.
    let gone = t.get("/oauth/callback?state=zq-unknown&code=zq-code").await;
    assert_eq!(gone.status, StatusCode::BAD_REQUEST);
    // Another browser.
    let to_dex = t.authorize_ok(&challenge).await;
    hidden.push(query(&to_dex.location())["state"].clone());
    hidden.push(to_dex.cookies());
    t.back_from_dex(&to_dex.location(), ada(), "").await;
    // Dex says no, or can't say.
    back_with(&t, "access_denied").await;
    back_with(&t, "server_error").await;
    t.browse(ada()).await;
    // Dex knows a local account that Sekisho doesn't.
    let local = DexIdentity {
        connector_id: "local".into(),
        ..person("local-eve", "eve@example.com", &[])
    };
    t.browse(local).await;
    // Dex refuses the code, then doesn't answer. What is written so far keeps
    // these from being counted into it.
    t.audit_rows().await;
    for (error, reason) in [
        (DexError::Refused("zq-dex said this".into()), "idp_refused"),
        (
            DexError::Unavailable("zq-dex said this".into()),
            "unavailable",
        ),
    ] {
        t.dex.fail_sign_in(Some(error));
        t.browse(ada()).await;
        t.dex.fail_sign_in(None);
        let rows = t.events("auth.failed").await;
        assert_eq!(rows.last().unwrap().reason.as_deref(), Some(reason));
    }
    // Neither has a session to keep.
    t.dex.withhold_refresh_tokens(true);
    t.browse(person("github-cy", "cy@example.com", &[])).await;

    let rows = t.events("auth.failed").await;
    let seen: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.reason.as_deref().unwrap(),
                r.actor_kind.as_str(),
                details(r),
            )
        })
        .collect();
    let code = json!({"flow": "code", "client_id": CLI});
    assert_eq!(
        seen,
        [
            ("expired", "anonymous", json!({})),
            ("other_browser", "anonymous", code.clone()),
            ("idp_refused", "anonymous", code.clone()),
            ("unavailable", "anonymous", code.clone()),
            ("user_disabled", "person", code.clone()),
            ("unknown_account", "anonymous", code.clone()),
            ("idp_refused", "anonymous", code.clone()),
            ("unavailable", "anonymous", code.clone()),
            ("idp_refused", "anonymous", code),
        ]
    );
    let disabled = &rows[4];
    assert_eq!(disabled.actor_id, Some(user));
    assert_eq!(disabled.actor_name.as_deref(), Some("ada@example.com"));
    for row in &rows {
        assert_eq!(row.outcome, "failure");
        assert_eq!(row.route.as_deref(), Some("oauth"));
    }
    // Only Ada's first sign-in worked.
    assert_eq!(t.events("auth.succeeded").await.len(), 1);
    let mut hidden: Vec<&str> = hidden.iter().map(String::as_str).collect();
    hidden.extend(["zq-", "eve@example.com", "cy@example.com", &challenge]);
    assert_hidden(&t, &hidden).await;
}

/// A malformed callback says nothing about a sign-in.
#[tokio::test]
async fn a_callback_without_a_state_is_not_recorded() {
    let t = setup().await;
    let reply = t.get("/oauth/callback?code=x").await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert!(t.sign_in_rows().await.is_empty());
}

#[tokio::test]
async fn refused_sign_ins_collapse() {
    let t = setup().await;
    for _ in 0..100 {
        assert_eq!(
            back_with(&t, "access_denied").await.status,
            StatusCode::FOUND
        );
    }
    let rows = t.sign_in_rows().await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0].event, "auth.failed");
    assert_eq!(rows[0].reason.as_deref(), Some("idp_refused"));
    assert_eq!(rows[0].count, 100);
}

/// A provider may send an email longer than a record's names: the record
/// keeps the start of it.
#[tokio::test]
async fn a_person_with_a_long_email_revokes_their_session() {
    let t = setup().await;
    let email = format!("{}@example.com", "a".repeat(300));
    let tokens = t.session(person("long", &email, &["eng"])).await;
    let revoked = t
        .post_form(
            "/oauth/revoke",
            &[("client_id", CLI), ("token", &tokens.access)],
        )
        .await;
    assert_eq!(revoked.status, StatusCode::OK, "{}", revoked.text());
    let rows = t.events("session.ended").await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0].actor_name.as_deref(), Some(&email[..256]));
}

/// Every way a refresh is refused, apart from the reuse and the ended session
/// above, is recorded with its reason.
#[tokio::test]
async fn each_refused_refresh_is_recorded_with_its_reason() {
    let t = setup().await;
    let mut expected: Vec<Recorded> = Vec::new();
    let mut hidden = vec!["guess-zq4711".to_owned()];
    let mut expect = |reason, who: Option<(Uuid, &String)>| {
        let (user, session) = who.unzip();
        expected.push(("token.refresh_refused", reason, user, session.cloned()));
    };

    // A token Sekisho never gave.
    assert_eq!(
        t.refresh("guess-zq4711").await.oauth_error(),
        (400, "invalid_grant".to_owned())
    );
    expect("invalid_grant", None);

    let (ada, ada_id, ada_session) = signed_in(&t, "ada").await;
    // Another client's, and for a resource the session isn't bound to.
    let reply = t
        .post_form(
            "/oauth/token",
            &[
                ("grant_type", "refresh_token"),
                ("client_id", "sekisho-claude-code"),
                ("refresh_token", &ada.refresh),
            ],
        )
        .await;
    assert_eq!(reply.oauth_error(), (400, "invalid_grant".to_owned()));
    expect("invalid_grant", Some((ada_id, &ada_session)));
    let resource = format!("{ISSUER}/env/nowhere-zq4711/mcp");
    let reply = t
        .post_form(
            "/oauth/token",
            &[
                ("grant_type", "refresh_token"),
                ("client_id", CLI),
                ("refresh_token", &ada.refresh),
                ("resource", &resource),
            ],
        )
        .await;
    assert_eq!(reply.oauth_error(), (400, "invalid_target".to_owned()));
    expect("invalid_target", Some((ada_id, &ada_session)));
    hidden.extend([ada.refresh, ada.access]);

    let (bo, bo_id, bo_session) = signed_in(&t, "bo").await;
    t.dex.fail_refresh(
        "github-bo",
        Some(DexError::Unavailable(
            "HTTP 500 from the token endpoint".into(),
        )),
    );
    assert_eq!(t.refresh(&bo.refresh).await.status.as_u16(), 503);
    expect("unavailable", Some((bo_id, &bo_session)));
    hidden.extend([bo.refresh, bo.access]);

    let (cy, cy_id, cy_session) = signed_in(&t, "cy").await;
    t.dex.revoke("github-cy");
    assert_eq!(
        t.refresh(&cy.refresh).await.oauth_error(),
        (400, "invalid_grant".to_owned())
    );
    expect("idp_refused", Some((cy_id, &cy_session)));
    hidden.extend([cy.refresh, cy.access]);

    let (di, di_id, di_session) = signed_in(&t, "di").await;
    disable_alone(&t, di_id).await;
    assert_eq!(
        t.refresh(&di.refresh).await.oauth_error(),
        (400, "invalid_grant".to_owned())
    );
    expect("user_disabled", Some((di_id, &di_session)));
    hidden.extend([di.refresh, di.access]);

    let (ed, ed_id, ed_session) = signed_in(&t, "ed").await;
    t.advance(Duration::days(31));
    assert_eq!(
        t.refresh(&ed.refresh).await.oauth_error(),
        (400, "invalid_grant".to_owned())
    );
    expect("session_expired", Some((ed_id, &ed_session)));
    hidden.extend([ed.refresh, ed.access]);

    assert_recorded(&t, &expected, &hidden).await;
}

/// A code redeemed for something it wasn't given for, or by a person since
/// disabled, is recorded with its reason.
#[tokio::test]
async fn each_refused_code_redemption_is_recorded_with_its_reason() {
    let t = setup().await;
    let (_, ada_id, _) = signed_in(&t, "ada").await;
    let (code, verifier) = t.code(ada()).await;
    let resource = format!("{ISSUER}/env/nowhere-zq4711/mcp");
    let reply = t
        .post_form(
            "/oauth/token",
            &[
                ("grant_type", "authorization_code"),
                ("client_id", CLI),
                ("code", &code),
                ("redirect_uri", REDIRECT),
                ("code_verifier", &verifier),
                ("resource", &resource),
            ],
        )
        .await;
    assert_eq!(reply.oauth_error(), (400, "invalid_target".to_owned()));

    let (second, second_verifier) = t.code(ada()).await;
    disable_alone(&t, ada_id).await;
    assert_eq!(
        t.redeem(&second, &second_verifier).await.oauth_error(),
        (400, "invalid_grant".to_owned())
    );

    assert_recorded(
        &t,
        &[
            ("access.refused", "invalid_target", Some(ada_id), None),
            ("auth.refused", "user_disabled", Some(ada_id), None),
        ],
        &[code, verifier, second, second_verifier, "zq4711".to_owned()],
    )
    .await;
}

/// A token exchange whose subject token isn't good any more is recorded with
/// why; a token that doesn't verify names no one.
#[tokio::test]
async fn each_refused_subject_token_is_recorded_with_its_reason() {
    let t = setup().await;
    let resource = format!("{ISSUER}/env/pay/mcp");
    let exchange = async |subject: &str| {
        let reply = t
            .post_form(
                "/oauth/token",
                &[
                    (
                        "grant_type",
                        "urn:ietf:params:oauth:grant-type:token-exchange",
                    ),
                    ("client_id", CLI),
                    ("subject_token", subject),
                    (
                        "subject_token_type",
                        "urn:ietf:params:oauth:token-type:access_token",
                    ),
                    ("resource", &resource),
                ],
            )
            .await;
        assert_eq!(reply.status.as_u16(), 400, "{}", reply.text());
    };
    let (ada, ada_id, ada_session) = signed_in(&t, "ada").await;
    let (bo, bo_id, bo_session) = signed_in(&t, "bo").await;
    let (cy, _, _) = signed_in(&t, "cy").await;

    exchange("junk-zq4711").await;
    t.store
        .end_session(
            &ada_session.parse().unwrap(),
            "revoked",
            t.now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    exchange(&ada.access).await;
    disable_alone(&t, bo_id).await;
    exchange(&bo.access).await;
    t.advance(Duration::hours(2));
    exchange(&cy.access).await;

    assert_recorded(
        &t,
        &[
            ("token.exchange_refused", "invalid_token", None, None),
            (
                "token.exchange_refused",
                "session_ended",
                Some(ada_id),
                Some(ada_session),
            ),
            (
                "token.exchange_refused",
                "user_disabled",
                Some(bo_id),
                Some(bo_session),
            ),
            ("token.exchange_refused", "token_expired", None, None),
        ],
        &["junk-zq4711".to_owned(), ada.access, bo.access, cy.access],
    )
    .await;
}
