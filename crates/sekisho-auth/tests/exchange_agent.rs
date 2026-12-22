//! Acting as an agent (D342): the CLI's session token for a delegated token
//! that lets a person who holds Run on an agent work as it, in one
//! environment, for up to an hour.

mod common;

use axum::http::{StatusCode, header};
use common::app::*;
use sekisho_core::agents::{AgentLevel, Subject};
use sekisho_core::delegated_token::{self, DelegatedClaims};
use sekisho_core::names::{AgentName, EnvName, GroupName};
use sekisho_hooks::cache::AuthCache;
use sekisho_hooks::credential::{Accept, Authenticated, Delegation, Refusal, authenticate};
use sekisho_store::EnvironmentSpec;
use time::Duration;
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
    let bot = t.store.create_agent(&name, "", ada).await.unwrap().id;
    let bots = GroupName::parse("bots").unwrap();
    t.store.create_group(&bots).await.unwrap();
    t.store.add_member(&bots, &bot).await.unwrap();
    t.store
        .grant_access(&name, AgentLevel::Run, &Subject::User(ada), ada)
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
        t.store.upsert_environment(spec, ada).await.unwrap();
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
            .grant_access(&name, level, &Subject::User(grace_id), w.ada)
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
        .grant_access(&name, AgentLevel::Run, &Subject::User(grace_id), w.ada)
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
    w.t.store.upsert_environment(spec, w.ada).await.unwrap();
    w.t.state.cache.reload(&w.t.store).await.unwrap();
    let reply = exchange(&w.t, &ask(&w.cli.access, "report-bot", "dev")).await;
    assert_eq!(reply.body, ops.body);
}

#[tokio::test]
async fn a_disabled_agent_is_refused_like_the_rest() {
    let w = world().await;
    let name = AgentName::parse("report-bot").unwrap();
    w.t.store.set_agent_disabled(&name, true).await.unwrap();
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

// ---- the audit events of the current thread ----

mod audit {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::fmt::Debug;
    use std::sync::{Arc, Mutex, Once};

    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata, Subscriber};

    pub type Fields = BTreeMap<String, String>;

    #[derive(Clone, Default)]
    pub struct Audit {
        events: Arc<Mutex<Vec<Fields>>>,
    }

    struct Collect<'a>(&'a mut Fields);

    impl Visit for Collect<'_> {
        fn record_str(&mut self, field: &Field, value: &str) {
            self.0.insert(field.name().to_owned(), value.to_owned());
        }
        fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
            self.0.insert(field.name().to_owned(), format!("{value:?}"));
        }
    }

    thread_local! {
        static SINK: RefCell<Option<Audit>> = const { RefCell::new(None) };
    }

    struct Router;

    impl Subscriber for Router {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            metadata.target() == "audit"
        }
        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, event: &Event<'_>) {
            SINK.with(|sink| {
                if let Some(audit) = sink.borrow().as_ref() {
                    let mut fields = Fields::new();
                    event.record(&mut Collect(&mut fields));
                    audit.events.lock().unwrap().push(fields);
                }
            });
        }
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
    }

    pub struct Capture;

    impl Drop for Capture {
        fn drop(&mut self) {
            SINK.with(|sink| *sink.borrow_mut() = None);
        }
    }

    impl Audit {
        pub fn capture() -> (Self, Capture) {
            static INSTALL: Once = Once::new();
            INSTALL.call_once(|| {
                let _ = tracing::subscriber::set_global_default(Router);
            });
            let audit = Self::default();
            SINK.with(|sink| *sink.borrow_mut() = Some(audit.clone()));
            (audit, Capture)
        }

        pub fn of(&self, action: &str) -> Vec<Fields> {
            self.events
                .lock()
                .unwrap()
                .iter()
                .filter(|f| f.get("action").is_some_and(|a| a == action))
                .cloned()
                .collect()
        }
    }
}

#[tokio::test]
async fn issuing_a_delegated_token_is_audited_and_a_refusal_is_not() {
    let w = world().await;
    let (audit, _guard) = audit::Audit::capture();
    // A refusal writes nothing.
    let refused = exchange(&w.t, &ask(&w.cli.access, "no-such-bot", "dev")).await;
    assert_refused(&refused, "invalid_target");
    assert!(audit.of("delegated_token.issued").is_empty());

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
    let issued = audit.of("delegated_token.issued");
    assert_eq!(issued.len(), 1, "{issued:?}");
    let event = &issued[0];
    assert_eq!(event["agent"], "report-bot");
    assert_eq!(event["person"], w.ada.to_string());
    assert_eq!(event["session"], claims.sid);
    assert_eq!(event["environment"], "dev");
    // The id the hooks' uses name too, and when it ends; never the token.
    assert_eq!(event["jti"], claims.jti);
    assert_eq!(event["expires_at"], claims.exp.to_string());
    assert!(!event.values().any(|v| v.contains(&token)), "{event:?}");
}

#[tokio::test]
async fn a_refused_delegation_is_recorded() {
    let w = world().await;
    let refused = exchange(&w.t, &ask(&w.cli.access, "no-such-bot", "dev")).await;
    assert_refused(&refused, "invalid_target");

    let rows = w.t.audit_rows().await;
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
