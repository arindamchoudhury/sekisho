//! Acting as an agent (D342): the CLI's session token for a delegated token
//! that lets a person who holds Run on an agent work as it, in one
//! environment, for up to an hour.

mod common;

use axum::http::{StatusCode, header};
use common::app::*;
use sekisho_core::agents::{AgentLevel, Subject};
use sekisho_core::audit::AuditContext;
use sekisho_core::delegated_token::{self, DelegatedClaims};
use sekisho_core::names::{AgentName, EnvName, GroupName};
use sekisho_hooks::cache::AuthCache;
use sekisho_hooks::credential::{Accept, Authenticated, Delegation, Refusal, authenticate};
use sekisho_store::EnvironmentSpec;
use serde_json::json;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

const GATEWAY: &str = "https://gw.test";
const GRANT: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
const ACCESS_TOKEN: &str = "urn:ietf:params:oauth:token-type:access_token";

struct World {
    t: T,
    cli: Tokens,
    ada: Uuid,
    bot: Uuid,
}

/// Ada, who holds Run on `report-bot`, signed in to the CLI. `dev` is open to
/// `github/eng` and the agent's group `bots`; `ops` only to `github/ops`.
async fn world() -> World {
    let mut t = setup().await;
    t.state.cache = AuthCache::load(&t.store, ISSUER.to_owned(), GATEWAY.to_owned())
        .await
        .unwrap();
    t.app = sekisho_auth::router(t.state.clone());
    let cli = t.session(ada()).await;
    let ada = t.user_of(&cli.access).await;
    let name = AgentName::parse("report-bot").unwrap();
    let bot = t
        .store
        .create_agent(&name, "", ada, &AuditContext::system())
        .await
        .unwrap()
        .id;
    let bots = GroupName::parse("bots").unwrap();
    t.store
        .create_group(&bots, &AuditContext::system())
        .await
        .unwrap();
    t.store
        .add_member(&bots, &bot, &AuditContext::system())
        .await
        .unwrap();
    t.store
        .grant_access(
            &name,
            AgentLevel::Run,
            &Subject::User(ada),
            ada,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    for (env, groups) in [
        ("dev", vec!["github/eng", "bots"]),
        ("ops", vec!["github/ops", "bots"]),
    ] {
        let spec = EnvironmentSpec {
            access_groups: groups.into_iter().map(str::to_owned).collect(),
            ..EnvironmentSpec::new(EnvName::parse(env).unwrap())
        };
        t.store
            .upsert_environment(spec, ada, &AuditContext::system())
            .await
            .unwrap();
    }
    t.state.cache.reload(&t.store).await.unwrap();
    World { t, cli, ada, bot }
}

fn ask<'a>(subject: &'a str, agent: &'a str, environment: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("grant_type", GRANT),
        ("client_id", CLI),
        ("subject_token", subject),
        ("subject_token_type", ACCESS_TOKEN),
        ("agent", agent),
        ("environment", environment),
    ]
}

async fn exchange(t: &T, form: &[(&str, &str)]) -> Reply {
    t.post_form("/oauth/token", form).await
}

/// What the gateway's hooks make of `token` now.
async fn at_hooks(t: &T, token: &str) -> Authenticated {
    t.state.cache.reload(&t.store).await.unwrap();
    authenticate(
        &t.state.cache,
        &t.store,
        Some(&format!("Bearer {token}")),
        t.now(),
        Accept::Sekisho,
        Delegation::Accepted,
    )
    .await
}

fn assert_refused(reply: &Reply, error: &str) {
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.text());
    assert_eq!(reply.json()["error"], error, "{}", reply.text());
    assert_eq!(reply.header(header::CACHE_CONTROL), Some("no-store"));
}

#[tokio::test]
async fn a_run_holder_gets_a_token_for_one_agent_in_one_environment() {
    let w = world().await;
    let subject = w.t.claims(&w.cli.access).await;
    w.t.advance(Duration::minutes(10));
    let reply = exchange(&w.t, &ask(&w.cli.access, "report-bot", "dev")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.header(header::CACHE_CONTROL), Some("no-store"));
    let body = reply.json();
    assert_eq!(body["issued_token_type"], ACCESS_TOKEN);
    assert_eq!(body["token_type"], "Bearer");
    assert!(body.get("refresh_token").is_none(), "{body}");
    // The subject had 50 minutes left, and the token never outlives it.
    assert_eq!(body["expires_in"], 50 * 60);

    let token = body["access_token"].as_str().unwrap();
    let claims = delegated_token::verify(
        token,
        |kid| w.t.state.cache.public_key(kid),
        ISSUER,
        GATEWAY,
        w.t.now(),
        None,
    )
    .unwrap();
    assert_eq!(claims.sub, w.bot.to_string());
    assert_eq!(claims.act.sub, w.ada.to_string());
    assert_eq!(claims.sid, subject.sid);
    assert_eq!(claims.env, "dev");
    assert_eq!(claims.exp, subject.exp);
    assert_eq!(claims.iat, w.t.now().unix_timestamp());

    // The hooks take it as the agent, with the person behind it.
    let Authenticated::Delegated {
        agent,
        person,
        session,
        environment,
        ..
    } = at_hooks(&w.t, token).await
    else {
        panic!("not delegated");
    };
    assert_eq!((agent.id, person.id), (w.bot, w.ada));
    assert_eq!(session.to_string(), subject.sid);
    assert_eq!(environment.as_str(), "dev");
}

#[tokio::test]
async fn it_lasts_an_hour_at_most() {
    let w = world().await;
    // A subject token with more than an hour left is as good as it gets: the
    // longest it can be is the hour.
    let reply = exchange(&w.t, &ask(&w.cli.access, "report-bot", "dev")).await;
    let expires_in = reply.json()["expires_in"].as_i64().unwrap();
    assert!(expires_in <= 3600, "{expires_in}");
    let token = reply.json()["access_token"].as_str().unwrap().to_owned();
    let claims: DelegatedClaims = delegated_token::verify(
        &token,
        |kid| w.t.state.cache.public_key(kid),
        ISSUER,
        GATEWAY,
        w.t.now(),
        None,
    )
    .unwrap();
    assert!(claims.exp - claims.iat <= 3600);
}

/// Acting as an agent ends with the person's session, at its limit too.
#[tokio::test]
async fn it_ends_with_the_session() {
    let w = world().await;
    let end = w.t.claims(&w.cli.access).await.iat + 7 * 24 * 3600;
    w.t.advance(Duration::days(7) - Duration::minutes(2));
    let cli = w.t.refreshed(&w.cli.refresh).await;
    let reply = exchange(&w.t, &ask(&cli.access, "report-bot", "dev")).await;
    assert_eq!(reply.json()["expires_in"], 120, "{}", reply.text());
    let claims = delegated_token::verify(
        reply.json()["access_token"].as_str().unwrap(),
        |kid| w.t.state.cache.public_key(kid),
        ISSUER,
        GATEWAY,
        w.t.now(),
        None,
    )
    .unwrap();
    assert_eq!(claims.exp, end);
}

#[tokio::test]
async fn a_stranger_a_call_only_holder_and_an_unknown_agent_are_refused_alike() {
    let w = world().await;
    let name = AgentName::parse("report-bot").unwrap();
    // Grace holds Call, and Manage, but not Run; Stan holds nothing.
    let grace =
        w.t.session(person("grace-subject", "grace@example.com", &["eng"]))
            .await;
    let grace_id = w.t.user_of(&grace.access).await;
    for level in [AgentLevel::Call, AgentLevel::Manage] {
        w.t.store
            .grant_access(
                &name,
                level,
                &Subject::User(grace_id),
                w.ada,
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    let stan =
        w.t.session(person("stan-subject", "stan@example.com", &["eng"]))
            .await;
    w.t.state.cache.reload(&w.t.store).await.unwrap();

    let unknown = exchange(&w.t, &ask(&w.cli.access, "no-such-bot", "dev")).await;
    assert_refused(&unknown, "invalid_target");
    for who in [&grace, &stan] {
        let reply = exchange(&w.t, &ask(&who.access, "report-bot", "dev")).await;
        assert_refused(&reply, "invalid_target");
        assert_eq!(reply.body, unknown.body);
    }
    // Run does it, and only Run: the same person, once granted.
    w.t.store
        .grant_access(
            &name,
            AgentLevel::Run,
            &Subject::User(grace_id),
            w.ada,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.t.state.cache.reload(&w.t.store).await.unwrap();
    let reply = exchange(&w.t, &ask(&grace.access, "report-bot", "dev")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
}

#[tokio::test]
async fn an_environment_either_may_not_use_or_that_is_missing_is_refused_alike() {
    let w = world().await;
    // Ada isn't in `github/ops`; the agent is in `bots`, which `ops` admits.
    let ops = exchange(&w.t, &ask(&w.cli.access, "report-bot", "ops")).await;
    let missing = exchange(&w.t, &ask(&w.cli.access, "report-bot", "nowhere")).await;
    let unknown = exchange(&w.t, &ask(&w.cli.access, "no-such-bot", "dev")).await;
    assert_refused(&ops, "invalid_target");
    assert_eq!(ops.body, missing.body);
    assert_eq!(ops.body, unknown.body);

    // The agent can't use `dev` either: nobody may act as it there.
    let spec = EnvironmentSpec {
        access_groups: vec!["github/eng".to_owned()],
        ..EnvironmentSpec::new(EnvName::parse("dev").unwrap())
    };
    w.t.store
        .upsert_environment(spec, w.ada, &AuditContext::system())
        .await
        .unwrap();
    w.t.state.cache.reload(&w.t.store).await.unwrap();
    let reply = exchange(&w.t, &ask(&w.cli.access, "report-bot", "dev")).await;
    assert_eq!(reply.body, ops.body);
}

#[tokio::test]
async fn a_disabled_agent_is_refused_like_the_rest() {
    let w = world().await;
    let name = AgentName::parse("report-bot").unwrap();
    w.t.store
        .set_agent_disabled(&name, true, &AuditContext::system())
        .await
        .unwrap();
    w.t.state.cache.reload(&w.t.store).await.unwrap();
    let reply = exchange(&w.t, &ask(&w.cli.access, "report-bot", "dev")).await;
    let unknown = exchange(&w.t, &ask(&w.cli.access, "no-such-bot", "dev")).await;
    assert_refused(&reply, "invalid_target");
    assert_eq!(reply.body, unknown.body);
}

#[tokio::test]
async fn only_the_cli_exchanges_and_only_as_the_rules_say() {
    let w = world().await;
    let base = ask(&w.cli.access, "report-bot", "dev");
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
    let tool = exchange(&w.t, &replace("client_id", "sekisho-claude-code")).await;
    assert_refused(&tool, "unauthorized_client");

    for (form, error) in [
        // Both are needed, and neither a resource nor the other options.
        (without("environment"), "invalid_request"),
        (without("agent"), "invalid_request"),
        (
            with(&[("resource", "https://gw.test/env/dev/mcp")]),
            "invalid_request",
        ),
        (with(&[("audience", "https://gw.test")]), "invalid_request"),
        (with(&[("scope", "mcp")]), "invalid_scope"),
        (
            with(&[("actor_token", "x"), ("actor_token_type", ACCESS_TOKEN)]),
            "invalid_request",
        ),
        // Not names at all.
        (replace("agent", "Not A Name!"), "invalid_target"),
        (replace("environment", "Not A Name!"), "invalid_target"),
    ] {
        assert_refused(&exchange(&w.t, &form).await, error);
    }
}

#[tokio::test]
async fn a_delegated_token_is_no_subject_for_another_exchange() {
    let w = world().await;
    let reply = exchange(&w.t, &ask(&w.cli.access, "report-bot", "dev")).await;
    let delegated = reply.json()["access_token"].as_str().unwrap().to_owned();
    // Neither for another delegated token nor for an MCP endpoint's.
    let again = exchange(&w.t, &ask(&delegated, "report-bot", "dev")).await;
    assert_eq!(again.status, StatusCode::BAD_REQUEST);
    assert_eq!(again.json()["error"], "invalid_request");
    let endpoint = exchange(
        &w.t,
        &[
            ("grant_type", GRANT),
            ("client_id", CLI),
            ("subject_token", &delegated),
            ("subject_token_type", ACCESS_TOKEN),
            ("resource", "https://gw.test/env/dev/mcp"),
        ],
    )
    .await;
    assert_eq!(endpoint.status, StatusCode::BAD_REQUEST);
    assert_eq!(endpoint.json()["error"], "invalid_request");
}

#[tokio::test]
async fn an_ended_session_or_a_disabled_person_exchanges_nothing_and_ends_the_token() {
    let w = world().await;
    let reply = exchange(&w.t, &ask(&w.cli.access, "report-bot", "dev")).await;
    let token = reply.json()["access_token"].as_str().unwrap().to_owned();
    assert!(matches!(
        at_hooks(&w.t, &token).await,
        Authenticated::Delegated { .. }
    ));
    // `sekisho logout` revokes the CLI's refresh token.
    let out =
        w.t.post_form(
            "/oauth/revoke",
            &[("token", &w.cli.refresh), ("client_id", CLI)],
        )
        .await;
    assert_eq!(out.status, StatusCode::OK);
    assert!(matches!(
        at_hooks(&w.t, &token).await,
        Authenticated::Refused(Refusal::SessionEnded)
    ));
    let again = exchange(&w.t, &ask(&w.cli.access, "report-bot", "dev")).await;
    assert_eq!(again.status, StatusCode::BAD_REQUEST);
    assert_eq!(again.json()["error"], "invalid_request");
}

/// Whoever finds their delegated token leaked can end it with the token alone
/// (#74, RFC 7009).
#[tokio::test]
async fn revoking_a_delegated_token_ends_the_session_behind_it() {
    let w = world().await;
    let session: Uuid = w.t.claims(&w.cli.access).await.sid.parse().unwrap();
    let reply = exchange(&w.t, &ask(&w.cli.access, "report-bot", "dev")).await;
    let token = reply.json()["access_token"].as_str().unwrap().to_owned();
    let revoke = async |token: &str, client: &str| {
        let form = [("token", token), ("client_id", client)];
        let out = w.t.post_form("/oauth/revoke", &form).await;
        assert_eq!(out.status, StatusCode::OK, "{}", out.text());
    };

    // Another client's request, and a token whose signature doesn't hold, are
    // answered alike and end nothing.
    revoke(&token, "sekisho-claude-code").await;
    let (signed, signature) = token.rsplit_once('.').unwrap();
    let flipped = if signature.starts_with('A') { 'B' } else { 'A' };
    revoke(&format!("{signed}.{flipped}{}", &signature[1..]), CLI).await;
    assert!(matches!(
        at_hooks(&w.t, &token).await,
        Authenticated::Delegated { .. }
    ));

    revoke(&token, CLI).await;
    assert!(matches!(
        at_hooks(&w.t, &token).await,
        Authenticated::Refused(Refusal::SessionEnded)
    ));
    // The session it came from has ended, its own tokens with it.
    let again = exchange(&w.t, &ask(&w.cli.access, "report-bot", "dev")).await;
    assert_refused(&again, "invalid_request");

    // On the record it is the person's doing, not the agent's.
    let ended = w.t.events("session.ended").await;
    assert_eq!(ended.len(), 1, "{ended:#?}");
    assert_eq!(ended[0].reason.as_deref(), Some("revoked"));
    assert_eq!(ended[0].actor_kind, "person");
    assert_eq!(ended[0].actor_id, Some(w.ada));
    assert_eq!(
        ended[0].credential_id.as_deref(),
        Some(session.to_string().as_str())
    );
}

#[tokio::test]
async fn an_expired_delegated_token_revokes_nothing() {
    let w = world().await;
    let reply = exchange(&w.t, &ask(&w.cli.access, "report-bot", "dev")).await;
    let token = reply.json()["access_token"].as_str().unwrap().to_owned();
    w.t.advance(Duration::hours(1));
    let out =
        w.t.post_form("/oauth/revoke", &[("token", &token), ("client_id", CLI)])
            .await;
    assert_eq!(out.status, StatusCode::OK, "{}", out.text());
    assert!(w.t.events("session.ended").await.is_empty());
    w.t.refreshed(&w.cli.refresh).await;
}

#[tokio::test]
async fn a_delegated_token_is_recorded_without_the_token() {
    let w = world().await;
    // A refusal starts no delegation.
    let refused = exchange(&w.t, &ask(&w.cli.access, "no-such-bot", "dev")).await;
    assert_refused(&refused, "invalid_target");
    assert!(w.t.events("token.delegated_issued").await.is_empty());

    let reply = exchange(&w.t, &ask(&w.cli.access, "report-bot", "dev")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let token = reply.json()["access_token"].as_str().unwrap().to_owned();
    let claims = delegated_token::verify(
        &token,
        |kid| w.t.state.cache.public_key(kid),
        ISSUER,
        GATEWAY,
        w.t.now(),
        None,
    )
    .unwrap();
    let issued = w.t.events("token.delegated_issued").await;
    assert_eq!(issued.len(), 1, "{issued:#?}");
    let row = &issued[0];
    assert_eq!(row.outcome, "success");
    assert_eq!(row.actor_kind, "agent");
    assert_eq!(row.actor_id, Some(claims.sub.parse().unwrap()));
    assert_eq!(row.actor_name.as_deref(), Some("report-bot"));
    assert_eq!(row.on_behalf_of_id, Some(w.ada));
    assert_eq!(row.environment_name.as_deref(), Some("dev"));
    // The ID the hooks' records of its uses name too.
    assert_eq!(row.credential_kind.as_deref(), Some("delegated"));
    assert_eq!(row.credential_id.as_deref(), Some(claims.jti.as_str()));
    let expires = OffsetDateTime::from_unix_timestamp(claims.exp).unwrap();
    assert_eq!(
        details(row),
        json!({"session": claims.sid, "expires_at": expires.format(&Rfc3339).unwrap()})
    );
    assert_hidden(&w.t, &[&token, &w.cli.access, "no-such-bot"]).await;
}

#[tokio::test]
async fn a_refused_delegation_is_recorded() {
    let w = world().await;
    let refused = exchange(&w.t, &ask(&w.cli.access, "no-such-bot", "dev")).await;
    assert_refused(&refused, "invalid_target");

    let rows = w.t.refusals().await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    let row = &rows[0];
    assert_eq!(row.event, "token.exchange_refused");
    assert_eq!(row.reason.as_deref(), Some("delegation_refused"));
    assert_eq!(row.actor_id, Some(w.ada));
    assert_eq!(row.credential_kind.as_deref(), Some("session"));
    for hidden in [w.cli.access.as_str(), "no-such-bot"] {
        assert!(!row.text.contains(hidden), "{}", row.text);
    }
}
