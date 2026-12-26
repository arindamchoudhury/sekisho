//! The CLI's token exchange (D281): its own access token for one MCP
//! endpoint's, at the public token endpoint.

mod common;

use axum::http::{StatusCode, header};
use common::app::*;
use sekisho_core::audit::AuditContext;
use sekisho_core::caller_token::{self, CallerClaims, CallerKind};
use sekisho_core::names::EnvName;
use sekisho_core::session_token::{SessionClaims, issue};
use sekisho_core::subject_token::{self, Subject, SubjectCredential, SubjectKey};
use sekisho_hooks::cache::AuthCache;
use sekisho_hooks::credential::{Accept, Authenticated, Delegation, Refusal, authenticate};
use sekisho_store::EnvironmentSpec;
use serde_json::Value;
use time::Duration;
use uuid::Uuid;

const GATEWAY: &str = "https://gw.test";
const GRANT: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
const ACCESS_TOKEN: &str = "urn:ietf:params:oauth:token-type:access_token";

fn resource(env: &str) -> String {
    format!("{GATEWAY}/env/{env}/mcp")
}

async fn environment(t: &T, owner: Uuid, name: &str, group: &str) {
    let spec = EnvironmentSpec {
        access_groups: vec![group.to_owned()],
        ..EnvironmentSpec::new(EnvName::parse(name).unwrap())
    };
    t.store
        .upsert_environment(spec, owner, &AuditContext::system())
        .await
        .unwrap();
}

/// Ada signed in to the CLI; `dev` is hers to use and `other` isn't.
async fn world() -> (T, Tokens) {
    let mut t = setup().await;
    t.state.cache = AuthCache::load(&t.store, ISSUER.to_owned(), GATEWAY.to_owned())
        .await
        .unwrap();
    t.app = sekisho_auth::router(t.state.clone());
    let cli = t.session(ada()).await;
    let user = t.user_of(&cli.access).await;
    environment(&t, user, "dev", "github/eng").await;
    environment(&t, user, "other", "github/ops").await;
    (t, cli)
}

fn ask<'a>(subject: &'a str, resource: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("grant_type", GRANT),
        ("client_id", CLI),
        ("subject_token", subject),
        ("subject_token_type", ACCESS_TOKEN),
        ("resource", resource),
    ]
}

async fn exchange(t: &T, form: &[(&str, &str)]) -> Reply {
    t.post_form("/oauth/token", form).await
}

/// A token Sekisho signs with its current key.
async fn signed(t: &T, claims: &SessionClaims) -> String {
    let key = t
        .store
        .active_signing_key(&t.sb, t.now())
        .await
        .unwrap()
        .unwrap();
    issue(&key, claims)
}

/// The endpoint's answer to `token`, as the gateway's hooks see it now.
async fn at_endpoint(t: &T, token: &str, env: &str) -> Authenticated {
    t.state.cache.reload(&t.store).await.unwrap();
    authenticate(
        &t.state.cache,
        &t.store,
        Some(&format!("Bearer {token}")),
        t.now(),
        Accept::Resource(&resource(env)),
        Delegation::Accepted,
    )
    .await
}

fn assert_refused(reply: &Reply, error: &str) {
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.text());
    assert_eq!(reply.json()["error"], error, "{}", reply.text());
    assert_eq!(reply.header(header::CACHE_CONTROL), Some("no-store"));
}

/// RFC 8693 section 2.2.2: a subject token that can't be used is
/// `invalid_request`, and says so.
fn assert_unusable(reply: &Reply) {
    assert_refused(reply, "invalid_request");
    assert_eq!(
        reply.json()["error_description"],
        "the subject token can't be used: sign in again"
    );
}

#[tokio::test]
async fn the_cli_gets_a_token_for_one_endpoint_of_its_own_session() {
    let (t, cli) = world().await;
    let subject = t.claims(&cli.access).await;
    t.advance(Duration::minutes(10));
    let reply = exchange(&t, &ask(&cli.access, &resource("dev"))).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.header(header::CACHE_CONTROL), Some("no-store"));
    let body = reply.json();
    assert_eq!(body["issued_token_type"], ACCESS_TOKEN);
    assert_eq!(body["token_type"], "Bearer");
    assert!(body.get("refresh_token").is_none(), "{body}");
    assert!(body.get("scope").is_none(), "{body}");
    // The subject had 50 minutes left: so has the new token.
    assert_eq!(body["expires_in"], 50 * 60);

    let token = body["access_token"].as_str().unwrap();
    let claims = sekisho_core::session_token::verify_for_resource(
        token,
        |kid| t.state.cache.public_key(kid),
        ISSUER,
        &resource("dev"),
        t.now(),
    )
    .unwrap();
    assert_eq!(
        claims,
        SessionClaims {
            iss: ISSUER.to_owned(),
            sub: subject.sub.clone(),
            aud: resource("dev"),
            sid: subject.sid.clone(),
            client_id: CLI.to_owned(),
            iat: t.now().unix_timestamp(),
            exp: subject.exp,
        }
    );
    assert!(matches!(
        at_endpoint(&t, token, "dev").await,
        Authenticated::Session { .. }
    ));
    // Only that endpoint: not another environment's, not Sekisho's API.
    assert!(matches!(
        at_endpoint(&t, token, "other").await,
        Authenticated::Refused(Refusal::InvalidToken)
    ));
    assert!(
        sekisho_core::session_token::verify(
            token,
            |kid| t.state.cache.public_key(kid),
            ISSUER,
            t.now()
        )
        .is_err()
    );
}

#[tokio::test]
async fn the_metadata_lists_the_grant() {
    let (t, _) = world().await;
    let m = t
        .get("/.well-known/oauth-authorization-server")
        .await
        .json();
    let grants = m["grant_types_supported"].as_array().unwrap();
    assert!(grants.contains(&Value::from(GRANT)), "{grants:?}");
}

#[tokio::test]
async fn only_the_cli_exchanges_and_only_as_rfc_8693_says() {
    let (t, cli) = world().await;
    let dev = resource("dev");
    let base = ask(&cli.access, &dev);
    let with = |extra: &[(&'static str, &'static str)]| {
        let mut form = base.clone();
        form.extend_from_slice(extra);
        form
    };
    let without = |name: &str| {
        base.iter()
            .copied()
            .filter(|(k, _)| *k != name)
            .collect::<Vec<_>>()
    };
    let replace = |name: &'static str, value: &'static str| {
        let mut form = without(name);
        form.push((name, value));
        form
    };

    // Another client: a coding tool's, and one nobody knows.
    let tool = exchange(&t, &replace("client_id", "sekisho-claude-code")).await;
    assert_refused(&tool, "unauthorized_client");
    let unknown = exchange(&t, &replace("client_id", "nobody")).await;
    assert_eq!(unknown.status, StatusCode::UNAUTHORIZED);
    assert_eq!(unknown.json()["error"], "invalid_client");

    for (form, error) in [
        (
            replace("subject_token_type", "urn:ietf:params:oauth:token-type:jwt"),
            "invalid_request",
        ),
        (without("subject_token_type"), "invalid_request"),
        (without("subject_token"), "invalid_request"),
        (
            with(&[(
                "requested_token_type",
                "urn:ietf:params:oauth:token-type:refresh_token",
            )]),
            "invalid_request",
        ),
        (
            with(&[("audience", "https://gw.test/env/dev/mcp")]),
            "invalid_request",
        ),
        (with(&[("scope", "mcp")]), "invalid_scope"),
        (
            with(&[("actor_token", "x"), ("actor_token_type", ACCESS_TOKEN)]),
            "invalid_request",
        ),
        (without("resource"), "invalid_request"),
        (
            with(&[("resource", "https://gw.test/env/other/mcp")]),
            "invalid_target",
        ),
        (
            replace("resource", "https://gw.test/env/dev/mcp/"),
            "invalid_target",
        ),
        (
            replace("resource", "https://elsewhere.test/env/dev/mcp"),
            "invalid_target",
        ),
        (
            replace("resource", "https://gw.test/env/dev/a2a/x"),
            "invalid_target",
        ),
    ] {
        let reply = exchange(&t, &form).await;
        assert_refused(&reply, error);
    }
    // Asking for an access token by name is fine.
    let named = exchange(&t, &with(&[("requested_token_type", ACCESS_TOKEN)])).await;
    assert_eq!(named.status, StatusCode::OK, "{}", named.text());
}

#[tokio::test]
async fn an_unknown_environment_and_one_they_cant_use_answer_alike() {
    let (t, cli) = world().await;
    let other = exchange(&t, &ask(&cli.access, &resource("other"))).await;
    let missing = exchange(&t, &ask(&cli.access, &resource("nowhere"))).await;
    assert_refused(&other, "invalid_target");
    assert_eq!(other.status, missing.status);
    assert_eq!(other.body, missing.body);
}

#[tokio::test]
async fn no_other_kind_of_token_is_a_subject() {
    let (t, cli) = world().await;
    let dev = resource("dev");
    let mine = t.claims(&cli.access).await;

    // The endpoint's own token, from an exchange.
    let reply = exchange(&t, &ask(&cli.access, &dev)).await;
    let endpoint = reply.json()["access_token"].as_str().unwrap().to_owned();
    // Another client's token for Sekisho itself.
    let web = signed(
        &t,
        &SessionClaims {
            client_id: "sekisho-web".to_owned(),
            ..mine.clone()
        },
    )
    .await;
    // A coding tool's token for the endpoint.
    let tool = signed(
        &t,
        &SessionClaims {
            client_id: "sekisho-claude-code".to_owned(),
            aud: dev.clone(),
            ..mine.clone()
        },
    )
    .await;
    // A caller token, even one whose audience is Sekisho.
    let key = t
        .store
        .active_signing_key(&t.sb, t.now())
        .await
        .unwrap()
        .unwrap();
    let caller = caller_token::issue(
        &key,
        &CallerClaims::new(
            ISSUER,
            &mine.sub,
            CallerKind::Person,
            "dev",
            None,
            "sekisho",
            t.now(),
        ),
    );
    // Task 9's subject token.
    let subject = subject_token::issue(
        &SubjectKey::new([7; 32]),
        &Subject {
            user: mine.sub.parse().unwrap(),
            credential: SubjectCredential::Session(mine.sid.parse().unwrap()),
            env: EnvName::parse("dev").unwrap(),
        },
        t.now(),
    );
    // Expired.
    let old = signed(
        &t,
        &SessionClaims {
            exp: t.now().unix_timestamp(),
            ..mine.clone()
        },
    )
    .await;
    for token in [
        &endpoint,
        &web,
        &tool,
        &caller,
        &subject,
        &old,
        "not-a-token",
    ] {
        assert_unusable(&exchange(&t, &ask(token, &dev)).await);
    }
}

#[tokio::test]
async fn an_ended_session_or_a_disabled_person_exchanges_nothing() {
    let (t, cli) = world().await;
    let dev = resource("dev");
    let user = t.user_of(&cli.access).await;
    t.store
        .set_disabled(&user, true, t.now(), &AuditContext::system())
        .await
        .unwrap();
    assert_unusable(&exchange(&t, &ask(&cli.access, &dev)).await);

    let (t, cli) = world().await;
    let sid: Uuid = t.claims(&cli.access).await.sid.parse().unwrap();
    t.store
        .end_session(&sid, "revoked", t.now(), &AuditContext::system())
        .await
        .unwrap();
    assert_unusable(&exchange(&t, &ask(&cli.access, &dev)).await);
}

/// Two minutes before a session's end, a token for an endpoint has two
/// minutes; from its end on there is none, whatever the subject token says.
#[tokio::test]
async fn an_exchanged_token_ends_with_the_session() {
    let (t, cli) = world().await;
    let dev = resource("dev");
    let first = t.claims(&cli.access).await;
    let end = first.iat + 7 * 24 * 3600;
    t.advance(Duration::days(7) - Duration::minutes(2));
    let cli = t.refreshed(&cli.refresh).await;
    let reply = exchange(&t, &ask(&cli.access, &dev)).await;
    assert_eq!(reply.json()["expires_in"], 120, "{}", reply.text());
    let token = reply.json()["access_token"].as_str().unwrap().to_owned();
    let claims = sekisho_core::session_token::verify_for_resource(
        &token,
        |kid| t.state.cache.public_key(kid),
        ISSUER,
        &dev,
        t.now(),
    )
    .unwrap();
    assert_eq!(claims.exp, end);

    // A subject token from before sessions had an end can say more.
    let older = SessionClaims {
        exp: end + 3000,
        ..t.claims(&cli.access).await
    };
    let older = signed(&t, &older).await;
    t.advance(Duration::minutes(2));
    assert_unusable(&exchange(&t, &ask(&older, &dev)).await);
    let refused = t.refusals().await;
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert_eq!(refused[0].event, "token.exchange_refused");
    assert_eq!(refused[0].reason.as_deref(), Some("session_ended"));
    assert_eq!(refused[0].credential_id, Some(first.sid));
}

#[tokio::test]
async fn many_exchanges_at_once_rotate_nothing_and_never_ask_dex() {
    let (t, cli) = world().await;
    let dev = resource("dev");
    let form = ask(&cli.access, &dev);
    let mut all = tokio::task::JoinSet::new();
    for _ in 0..20 {
        let request = T::form_request("/oauth/token", &form);
        all.spawn(tower::ServiceExt::oneshot(t.app.clone(), request));
    }
    for reply in all.join_all().await {
        assert_eq!(reply.unwrap().status(), StatusCode::OK);
    }
    assert!(t.dex.refreshes_shown().is_empty());
    // The CLI's refresh token still works: nothing rotated it.
    t.refreshed(&cli.refresh).await;
}

#[tokio::test]
async fn ending_the_session_ends_the_exchanged_tokens() {
    let (t, cli) = world().await;
    let reply = exchange(&t, &ask(&cli.access, &resource("dev"))).await;
    let token = reply.json()["access_token"].as_str().unwrap().to_owned();
    assert!(matches!(
        at_endpoint(&t, &token, "dev").await,
        Authenticated::Session { .. }
    ));
    // `sekisho logout` revokes the CLI's refresh token.
    let out = t
        .post_form(
            "/oauth/revoke",
            &[("token", &cli.refresh), ("client_id", CLI)],
        )
        .await;
    assert_eq!(out.status, StatusCode::OK);
    assert!(matches!(
        at_endpoint(&t, &token, "dev").await,
        Authenticated::Refused(Refusal::SessionEnded)
    ));
}
