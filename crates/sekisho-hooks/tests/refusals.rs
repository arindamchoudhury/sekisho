//! Every refusal of the `extAuthz` hook is recorded with its reason (D354,
//! D359), and the row never holds what the caller presented (D357). The
//! answer the caller gets is the one they got before.

use std::sync::Arc;

use axum::http::Request;
use base64::Engine;
use sekisho_core::PEER_HEADER;
use sekisho_core::agents::AgentLevel;
use sekisho_core::agents::Subject;
use sekisho_core::audit::AuditContext;
use sekisho_core::delegated_token::{DelegatedClaims, issue};
use sekisho_core::formats::ProviderKind;
use sekisho_core::keys::EnvKeyId;
use sekisho_core::money::MicroUsd;
use sekisho_core::names::{AgentName, EnvName, ModelName, ProviderName};
use sekisho_core::request_fields::FIELDS_HEADER;
use sekisho_core::secret_box::SecretBox;
use sekisho_core::subject_token::SubjectKey;
use sekisho_core::window::{BudgetWindow, WindowKind};
use sekisho_hooks::a2a::CallerSigner;
use sekisho_hooks::authz::{A2aAuthz, HooksState, McpAuthz, ROUTE_MODEL_HEADER, router};
use sekisho_hooks::cache::AuthCache;
use sekisho_store::audit::AuditWriter;
use sekisho_store::{
    Agent, BudgetScope, EnvironmentSpec, LimitsSpec, NewBudget, NewModel, NewProvider,
};
use sekisho_testkit::TestStore;
use sekisho_testkit::audit::{AuditRow, rows_but_changes};
use sekisho_testkit::keys::in_a_month;
use sekisho_testkit::people::{person, session_token};
use sekisho_testkit::route_fields::{ONLY_MODEL, encoded};
use serde_json::{Value, json};
use time::OffsetDateTime;
use tower::ServiceExt;
use uuid::Uuid;

const ISSUER: &str = "https://sekisho.test";
const GPT5: &str = "gpt-5";
const GPT4: &str = "gpt-4";
/// The client's address, as the gateway names its peer.
const PEER: &str = "203.0.113.7";

struct Rig {
    store: TestStore,
    secret_box: SecretBox,
    cache: Arc<AuthCache>,
    routes: axum::Router,
    audit: AuditWriter,
    /// In `eng`, so may use `team` and `other`.
    alice: Uuid,
    /// In no group.
    mallory: Uuid,
    /// The owner of the agent.
    owen: Uuid,
    /// alice's key in `team`.
    key: EnvKeyId,
    token: String,
    bot: Agent,
}

fn env(name: &str) -> EnvName {
    EnvName::parse(name).unwrap()
}

fn secret_of(token: &str) -> &str {
    token.splitn(3, '_').nth(2).expect("a sek_ token")
}

async fn rig() -> Rig {
    let (store, secret_box) = sekisho_testkit::store().await;
    let alice = person(&store, "alice@example.com", &["eng"]).await;
    let mallory = person(&store, "mallory@example.com", &[]).await;
    let owen = person(&store, "owen@example.com", &["eng"]).await;
    store
        .create_provider(
            &secret_box,
            NewProvider::keyed(
                ProviderName::parse("openai").unwrap(),
                ProviderKind::OpenAi,
                None,
                "k",
            ),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    for model in [GPT5, GPT4] {
        store
            .create_model(
                NewModel {
                    name: ModelName::parse(model).unwrap(),
                    provider: ProviderName::parse("openai").unwrap(),
                    input_price: None,
                    output_price: None,
                    cache_read_price: None,
                    cache_write_price: None,
                },
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    for name in ["team", "other"] {
        store
            .upsert_environment(
                EnvironmentSpec {
                    access_groups: vec!["github/eng".into()],
                    models: [GPT5, GPT4]
                        .iter()
                        .map(|m| ModelName::parse(m).unwrap())
                        .collect(),
                    ..EnvironmentSpec::new(env(name))
                },
                owen,
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    let bot = store
        .create_agent(
            &AgentName::parse("report-bot").unwrap(),
            "",
            owen,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (key, token) = store
        .create_key(
            &env("team"),
            alice,
            "ci",
            in_a_month(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    let audit = AuditWriter::start(store.clone(), 10_000).0;
    let routes = router(HooksState {
        cache: Arc::clone(&cache),
        store: store.clone(),
        clock: Arc::new(OffsetDateTime::now_utc),
        mcp: McpAuthz {
            subject_key: SubjectKey::new([7; 32]),
            gateway_url: ISSUER.into(),
        },
        a2a: A2aAuthz {
            signer: CallerSigner::new(secret_box.clone()),
        },
        audit: audit.clone(),
        trusted_proxies: Vec::new().into(),
    });
    Rig {
        store,
        secret_box,
        cache,
        routes,
        audit,
        alice,
        mallory,
        owen,
        key: key.id,
        token,
        bot,
    }
}

impl Rig {
    async fn reload(&self) {
        self.cache.reload(&self.store).await.unwrap();
    }

    async fn send(&self, request: Request<axum::body::Body>) -> (u16, Value) {
        let resp = self.routes.clone().oneshot(request).await.unwrap();
        let status = resp.status().as_u16();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// A model call in `environment` for `model`, with `token` if given.
    async fn model(&self, environment: &str, model: &str, token: Option<&str>) -> (u16, Value) {
        let mut request = Request::builder()
            .method("POST")
            .uri(format!("/env/{environment}/openai/v1/chat/completions"))
            .header(PEER_HEADER, PEER)
            .header("user-agent", "curl/8")
            .header("x-sekisho-env", environment)
            .header(ROUTE_MODEL_HEADER, model)
            .header(FIELDS_HEADER, ONLY_MODEL);
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        self.send(request.body(axum::body::Body::empty()).unwrap())
            .await
    }

    async fn rows(&self) -> Vec<AuditRow> {
        self.audit.flush().await;
        rows_but_changes(self.store.pool()).await
    }

    /// The one row there is, which holds none of `secrets`.
    async fn only_row(&self, secrets: &[&str]) -> AuditRow {
        let rows = self.rows().await;
        assert_eq!(rows.len(), 1, "{rows:#?}");
        let row = rows.into_iter().next().unwrap();
        for secret in secrets {
            assert!(!row.text.contains(secret), "{}", row.text);
        }
        assert_eq!(row.outcome, "failure");
        row
    }
}

#[tokio::test]
async fn a_revoked_key_is_recorded() {
    let rig = rig().await;
    rig.store
        .revoke_key(&rig.key, &AuditContext::system())
        .await
        .unwrap();
    rig.reload().await;
    let (status, body) = rig.model("team", GPT5, Some(&rig.token)).await;
    assert_eq!((status, &body["reason"]), (403, &Value::from("revoked")));

    let row = rig.only_row(&[&rig.token, secret_of(&rig.token)]).await;
    assert_eq!(row.event, "auth.refused");
    assert_eq!(row.reason.as_deref(), Some("revoked"));
    assert_eq!(row.credential_kind.as_deref(), Some("key"));
    assert_eq!(row.credential_id.as_deref(), Some(rig.key.as_str()));
    assert_eq!(row.actor_kind, "person");
    assert_eq!(row.actor_id, Some(rig.alice));
    assert_eq!(row.actor_name.as_deref(), Some("alice@example.com"));
    assert_eq!(row.environment_name.as_deref(), Some("team"));
    assert_eq!(row.client_address.as_deref(), Some(PEER));
    assert_eq!(row.route.as_deref(), Some("model"));
    // extAuthz runs before anything gives the request an ID.
    assert_eq!(row.request_id, None);
}

#[tokio::test]
async fn an_unknown_key_names_no_one() {
    let rig = rig().await;
    let never = format!("sek_zzzzzzzzzzzz_{}", "a".repeat(43));
    let wrong = format!("sek_{}_{}", rig.key.as_str(), "b".repeat(43));
    for token in [&never, &wrong] {
        let (status, body) = rig.model("team", GPT5, Some(token)).await;
        assert_eq!(
            (status, &body["reason"]),
            (403, &Value::from("unknown_key"))
        );
    }
    let rows = rig.rows().await;
    assert_eq!(rows.len(), 2, "{rows:#?}");
    for row in &rows {
        assert_eq!(row.event, "auth.refused");
        assert_eq!(row.reason.as_deref(), Some("unknown_key"));
        assert_eq!(row.actor_kind, "anonymous");
        assert_eq!(row.actor_id, None);
        assert!(!row.text.contains(secret_of(&never)));
        assert!(!row.text.contains(&"b".repeat(43)));
    }
    // An ID Sekisho never issued is the client's own words: not recorded, so
    // it can't vary it to make a row of each try.
    let ids: Vec<_> = rows.iter().map(|r| r.credential_id.clone()).collect();
    assert!(ids.contains(&None), "{ids:?}");
    assert!(ids.contains(&Some(rig.key.to_string())), "{ids:?}");
    assert!(!rows.iter().any(|r| r.text.contains("zzzzzzzzzzzz")));
}

#[tokio::test]
async fn no_credential_is_anonymous() {
    let rig = rig().await;
    let (status, _) = rig.model("team", GPT5, None).await;
    assert_eq!(status, 401);
    let row = rig.only_row(&[]).await;
    assert_eq!(row.event, "auth.refused");
    assert_eq!(row.reason.as_deref(), Some("no_credential"));
    assert_eq!(row.actor_kind, "anonymous");
    assert_eq!(row.credential_id, None);
    assert_eq!(row.client_address.as_deref(), Some(PEER));
    assert_eq!(row.route.as_deref(), Some("model"));
}

#[tokio::test]
async fn a_malformed_credential_is_recorded() {
    let rig = rig().await;
    let (status, _) = rig.model("team", GPT5, Some("not-a-credential-4711")).await;
    assert_eq!(status, 401);
    let row = rig.only_row(&["not-a-credential-4711"]).await;
    assert_eq!(row.reason.as_deref(), Some("malformed_credential"));
    assert_eq!(row.actor_kind, "anonymous");
}

/// Each environment's record counts its own: a bad credential tried in one
/// doesn't hide the same one tried in another (D359).
#[tokio::test]
async fn a_bad_credential_in_two_environments_is_two_records() {
    let rig = rig().await;
    for environment in ["team", "other", "other"] {
        let (status, _) = rig
            .model(environment, GPT5, Some("not-a-credential-4711"))
            .await;
        assert_eq!(status, 401);
    }
    let mut counts: Vec<_> = rig
        .rows()
        .await
        .into_iter()
        .map(|row| (row.environment_name, row.reason, row.count))
        .collect();
    counts.sort();
    let reason = Some("malformed_credential".to_owned());
    assert_eq!(
        counts,
        [
            (Some("other".to_owned()), reason.clone(), 2),
            (Some("team".to_owned()), reason, 1),
        ]
    );
}

impl Rig {
    /// A delegated token of alice's for the bot in `team`, from `from` for an
    /// hour, with the session it was made in and its `jti`.
    async fn delegated(&self, from: OffsetDateTime) -> (String, Uuid, String) {
        let (_, session) = session_token(&self.store, &self.secret_box, ISSUER, self.alice).await;
        let now = OffsetDateTime::now_utc();
        let key = self
            .store
            .active_signing_key(&self.secret_box, now)
            .await
            .unwrap()
            .unwrap();
        self.reload().await;
        let claims = DelegatedClaims::new(
            ISSUER,
            ISSUER,
            &self.bot.id.to_string(),
            &self.alice.to_string(),
            &session.to_string(),
            "team",
            from,
            from + time::Duration::HOUR,
        );
        (issue(&key, &claims), session, claims.jti.clone())
    }
}

#[tokio::test]
async fn an_expired_delegated_token_names_only_its_key() {
    let rig = rig().await;
    let (token, _, jti) = rig
        .delegated(OffsetDateTime::now_utc() - time::Duration::hours(2))
        .await;
    let (status, body) = rig.model("team", GPT5, Some(&token)).await;
    assert_eq!(
        (status, &body["reason"]),
        (401, &Value::from("token_expired"))
    );

    let signature = token.rsplit('.').next().unwrap();
    let payload = token.split('.').nth(1).unwrap();
    let row = rig.only_row(&[&token, signature, payload, &jti]).await;
    assert_eq!(row.event, "auth.refused");
    assert_eq!(row.reason.as_deref(), Some("token_expired"));
    // Claims of a token that failed verification are no identity.
    assert_eq!(row.actor_kind, "anonymous");
    assert_eq!((row.actor_id, row.on_behalf_of_id), (None, None));
    assert_eq!(row.credential_id, None);
    let header = token.split('.').next().unwrap();
    let header = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(header)
        .unwrap();
    let header: Value = serde_json::from_slice(&header).unwrap();
    let details: Value = serde_json::from_str(&row.details).unwrap();
    assert_eq!(details["kid"], header["kid"]);
}

/// A token's `kid` is whatever its sender wrote: a long one, or one with a
/// NUL (which PostgreSQL refuses in `jsonb`), must not lose the row.
#[tokio::test]
async fn a_hostile_kid_is_bounded_and_the_row_survives() {
    let rig = rig().await;
    let part = |v: &Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(serde_json::to_vec(v).unwrap())
    };
    let kid = format!("a\u{0}b\n{}", "k".repeat(5_000));
    let token = format!(
        "{}.{}.c2lnbmF0dXJl",
        part(&serde_json::json!({"alg": "ES384", "typ": "at+jwt", "kid": kid})),
        part(&serde_json::json!({"sub": "someone-4711"})),
    );
    let (status, _) = rig.model("team", GPT5, Some(&token)).await;
    assert_eq!(status, 401);
    let row = rig.only_row(&[&token, "someone-4711"]).await;
    assert_eq!(row.actor_kind, "anonymous");
    let details: Value = serde_json::from_str(&row.details).unwrap();
    let recorded = details["kid"].as_str().unwrap();
    assert!(recorded.starts_with("abk"), "{recorded}");
    assert!(recorded.len() <= 128, "{}", recorded.len());
    assert_eq!(rig.audit.lost(), 0);
}

#[tokio::test]
async fn a_delegation_refused_names_the_agent_and_who_acts() {
    let rig = rig().await;
    // The bot is in no group `team` allows, so it may not be acted as there.
    rig.store
        .grant_access(
            &AgentName::parse("report-bot").unwrap(),
            AgentLevel::Run,
            &Subject::User(rig.alice),
            rig.owen,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (token, _, jti) = rig.delegated(OffsetDateTime::now_utc()).await;
    let (status, body) = rig.model("team", GPT5, Some(&token)).await;
    assert_eq!(
        (status, &body["reason"]),
        (403, &Value::from("delegation_refused"))
    );
    let row = rig.only_row(&[&token]).await;
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.reason.as_deref(), Some("delegation_refused"));
    assert_eq!(row.actor_kind, "agent");
    assert_eq!(row.actor_id, Some(rig.bot.id));
    assert_eq!(row.actor_name.as_deref(), Some("report-bot"));
    assert_eq!(row.on_behalf_of_id, Some(rig.alice));
    assert_eq!(row.credential_kind.as_deref(), Some("delegated"));
    assert_eq!(row.credential_id, Some(jti));
    assert_eq!(row.environment_name.as_deref(), Some("team"));
}

#[tokio::test]
async fn a_key_on_another_environment_is_recorded() {
    let rig = rig().await;
    let (status, body) = rig.model("other", GPT5, Some(&rig.token)).await;
    assert_eq!(
        (status, &body["reason"]),
        (403, &Value::from("wrong_environment"))
    );
    let row = rig.only_row(&[secret_of(&rig.token)]).await;
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.reason.as_deref(), Some("wrong_environment"));
    assert_eq!(row.actor_id, Some(rig.alice));
    assert_eq!(row.credential_id.as_deref(), Some(rig.key.as_str()));
    assert_eq!(row.environment_name.as_deref(), Some("other"));
}

/// An environment the client names that isn't one is its own words: not
/// recorded, so it can't vary it to make a row of each try.
#[tokio::test]
async fn an_environment_that_is_none_is_not_recorded() {
    let rig = rig().await;
    for name in ["ghost-1", "ghost-2"] {
        let (status, _) = rig.model(name, GPT5, Some(&rig.token)).await;
        assert_eq!(status, 403);
    }
    let row = rig.only_row(&["ghost"]).await;
    assert_eq!(row.environment_name, None);
    assert_eq!(row.count, 2);
}

#[tokio::test]
async fn a_model_outside_the_keys_limits_is_recorded() {
    let rig = rig().await;
    let limits = LimitsSpec {
        models: Some(vec![ModelName::parse(GPT5).unwrap()]),
        ..LimitsSpec::default()
    };
    let (key, token) = rig
        .store
        .create_key_limited(
            &env("team"),
            rig.alice,
            "narrow",
            in_a_month(),
            false,
            &limits,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    rig.reload().await;
    let (status, _) = rig.model("team", GPT4, Some(&token)).await;
    assert_eq!(status, 404);
    let row = rig.only_row(&[secret_of(&token)]).await;
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.reason.as_deref(), Some("model_not_allowed"));
    assert_eq!(row.credential_id.as_deref(), Some(key.id.as_str()));
    assert_eq!(row.actor_id, Some(rig.alice));
}

/// The model a request names is the client's own words: two of them are one
/// kind of refusal, and neither name is stored.
#[tokio::test]
async fn a_model_that_is_not_listed_is_not_recorded_by_name() {
    let rig = rig().await;
    for model in ["made-up-1", "made-up-2"] {
        let (status, _) = rig.model("team", model, Some(&rig.token)).await;
        assert_eq!(status, 404);
    }
    let row = rig.only_row(&["made-up"]).await;
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.reason.as_deref(), Some("model_not_found"));
    assert_eq!(row.count, 2);
}

#[tokio::test]
async fn a_session_without_access_is_recorded() {
    let rig = rig().await;
    let (token, session) = session_token(&rig.store, &rig.secret_box, ISSUER, rig.mallory).await;
    rig.reload().await;
    let (status, body) = rig.model("team", GPT5, Some(&token)).await;
    assert_eq!((status, &body["reason"]), (403, &Value::from("no_access")));
    let row = rig.only_row(&[&token]).await;
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.reason.as_deref(), Some("no_access"));
    assert_eq!(row.actor_id, Some(rig.mallory));
    assert_eq!(row.actor_name.as_deref(), Some("mallory@example.com"));
    assert_eq!(row.credential_kind.as_deref(), Some("session"));
    assert_eq!(row.credential_id, Some(session.to_string()));
}

/// The session's end is checked after the token verifies, so its claims name
/// who it was.
#[tokio::test]
async fn an_ended_session_names_its_person() {
    let rig = rig().await;
    let (token, session) = session_token(&rig.store, &rig.secret_box, ISSUER, rig.alice).await;
    rig.store
        .end_session(
            &session,
            "revoked",
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    rig.reload().await;
    let (status, body) = rig.model("team", GPT5, Some(&token)).await;
    assert_eq!(
        (status, &body["reason"]),
        (401, &Value::from("session_ended"))
    );
    let row = rig.only_row(&[&token]).await;
    assert_eq!(row.event, "auth.refused");
    assert_eq!(row.reason.as_deref(), Some("session_ended"));
    assert_eq!(row.actor_id, Some(rig.alice));
    assert_eq!(row.credential_id, Some(session.to_string()));
}

#[tokio::test]
async fn a_used_up_budget_is_recorded_by_name() {
    let rig = rig().await;
    let budget = rig
        .store
        .create_budget(
            NewBudget {
                name: "team-month".into(),
                scope: BudgetScope::Environment(env("team")),
                limit: MicroUsd::from_usd_str("0.01").unwrap(),
                window: BudgetWindow {
                    kind: WindowKind::Month,
                    calendar: true,
                },
            },
            &AuditContext::system(),
        )
        .await
        .unwrap();
    rig.store
        .charge(&[budget.id], MicroUsd(13_500), OffsetDateTime::now_utc())
        .await
        .unwrap();
    let (status, _) = rig.model("team", GPT5, Some(&rig.token)).await;
    assert_eq!(status, 402);
    let row = rig.only_row(&[secret_of(&rig.token)]).await;
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.reason.as_deref(), Some("budget_exhausted"));
    let details: Value = serde_json::from_str(&row.details).unwrap();
    assert_eq!(details["budget"], "team-month");
}

/// An MCP route's refusals are recorded too, with their route.
#[tokio::test]
async fn an_mcp_route_refusal_is_recorded() {
    let rig = rig().await;
    let request = Request::builder()
        .method("POST")
        .uri("/env/team/mcp")
        .header(PEER_HEADER, PEER)
        .header("origin", "https://elsewhere.example")
        .header("authorization", format!("Bearer {}", rig.token))
        .body(axum::body::Body::empty())
        .unwrap();
    let (status, body) = rig.send(request).await;
    assert_eq!((status, &body["reason"]), (403, &Value::from("bad_origin")));
    let row = rig.only_row(&[secret_of(&rig.token)]).await;
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.reason.as_deref(), Some("bad_origin"));
    assert_eq!(row.route.as_deref(), Some("mcp"));
    assert_eq!(row.environment_name.as_deref(), Some("team"));
    // Refused before the credential is read.
    assert_eq!(row.actor_kind, "anonymous");
    assert_eq!((row.actor_id, row.credential_id), (None, None));
}

/// One row for one of alice's keys in `team`, refused with `reason`.
fn assert_key_row(rig: &Rig, row: &AuditRow, reason: &str, key: &EnvKeyId, token: &str) {
    assert_eq!(row.event, "auth.refused", "{reason}");
    assert_eq!(row.reason.as_deref(), Some(reason));
    assert_eq!(row.outcome, "failure");
    assert_eq!(row.actor_kind, "person");
    assert_eq!(row.actor_id, Some(rig.alice));
    assert_eq!(row.credential_kind.as_deref(), Some("key"));
    assert_eq!(row.credential_id.as_deref(), Some(key.as_str()));
    assert_eq!(row.environment_name.as_deref(), Some("team"));
    for secret in [token, secret_of(token)] {
        assert!(!row.text.contains(secret), "{}", row.text);
    }
}

/// An expired key, a suspended one and one whose owner lost the environment
/// are each recorded as such.
#[tokio::test]
async fn an_expired_a_suspended_and_an_invalid_key_are_recorded() {
    let rig = rig().await;
    let (expired, expired_token) = rig
        .store
        .create_key(
            &env("team"),
            rig.alice,
            "old",
            in_a_month(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    sqlx::query("update env_keys set expires_at = now() - interval '1 minute' where id = $1")
        .bind(expired.id.as_str())
        .execute(rig.store.pool())
        .await
        .unwrap();
    let (suspended, suspended_token) = rig
        .store
        .create_key(
            &env("team"),
            rig.alice,
            "paused",
            in_a_month(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    rig.store
        .set_suspended(&suspended.id, true, &AuditContext::system())
        .await
        .unwrap();
    rig.reload().await;
    for (token, reason) in [(&expired_token, "expired"), (&suspended_token, "suspended")] {
        let (status, body) = rig.model("team", GPT5, Some(token)).await;
        assert_eq!((status, &body["reason"]), (403, &Value::from(reason)));
    }
    rig.store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/ops".into()],
                ..EnvironmentSpec::new(env("team"))
            },
            rig.owen,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    rig.reload().await;
    let (status, body) = rig.model("team", GPT5, Some(&rig.token)).await;
    assert_eq!((status, &body["reason"]), (403, &Value::from("invalid")));

    let rows = rig.rows().await;
    assert_eq!(rows.len(), 3, "{rows:#?}");
    assert_key_row(&rig, &rows[0], "expired", &expired.id, &expired_token);
    assert_key_row(&rig, &rows[1], "suspended", &suspended.id, &suspended_token);
    assert_key_row(&rig, &rows[2], "invalid", &rig.key, &rig.token);
}

#[tokio::test]
async fn an_api_the_model_cant_be_reached_through_is_recorded() {
    let rig = rig().await;
    let request = Request::builder()
        .method("POST")
        .uri(format!(
            "/env/team/gemini/v1beta/models/{GPT5}:generateContent"
        ))
        .header(PEER_HEADER, PEER)
        .header("x-sekisho-env", "team")
        .header(ROUTE_MODEL_HEADER, GPT5)
        .header("authorization", format!("Bearer {}", rig.token))
        .body(axum::body::Body::empty())
        .unwrap();
    let (status, body) = rig.send(request).await;
    assert_eq!(
        (status, &body["error"]),
        (400, &Value::from("api_not_served"))
    );
    let row = rig.only_row(&[&rig.token, secret_of(&rig.token)]).await;
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.reason.as_deref(), Some("api_not_served"));
    assert_eq!(row.actor_id, Some(rig.alice));
    assert_eq!(row.credential_id.as_deref(), Some(rig.key.as_str()));
    assert_eq!(row.environment_name.as_deref(), Some("team"));
}

/// D393: each way a request's fields are refused is its own reason.
#[tokio::test]
async fn a_second_model_or_a_respelled_key_is_recorded() {
    let rig = rig().await;
    let cases = [
        (Some(json!({ "keys": ["model", "Model"] })), "respelled_key"),
        (
            Some(json!({ "models": ["gpt-9"] })),
            "second_model_not_allowed",
        ),
        (
            Some(json!({ "fallbacks": "default" })),
            "second_model_hidden",
        ),
        (None, "unreadable_fields"),
    ];
    for (fields, _) in &cases {
        let mut request = Request::builder()
            .method("POST")
            .uri("/env/team/openai/v1/chat/completions")
            .header(PEER_HEADER, PEER)
            .header("x-sekisho-env", "team")
            .header(ROUTE_MODEL_HEADER, GPT5)
            .header("authorization", format!("Bearer {}", rig.token));
        if let Some(fields) = fields {
            request = request.header(FIELDS_HEADER, encoded(fields.clone()));
        }
        let (status, _) = rig
            .send(request.body(axum::body::Body::empty()).unwrap())
            .await;
        assert_eq!(status, 400, "{fields:?}");
    }
    let rows = rig.rows().await;
    let seen: Vec<_> = rows
        .iter()
        .map(|row| (row.event.as_str(), row.reason.as_deref().unwrap()))
        .collect();
    assert_eq!(seen, cases.map(|(_, reason)| ("access.refused", reason)));
    for row in &rows {
        assert_eq!(row.actor_id, Some(rig.alice));
        // What a client named isn't kept.
        assert!(!row.text.contains("gpt-9"), "{}", row.text);
    }
}

/// The caller is known and only the budget can't be read.
#[tokio::test]
async fn a_budget_that_cant_be_checked_is_recorded_as_unavailable() {
    let rig = rig().await;
    sqlx::query("alter table budgets rename to budgets_gone")
        .execute(rig.store.pool())
        .await
        .unwrap();
    let (status, body) = rig.model("team", GPT5, Some(&rig.token)).await;
    assert_eq!(status, 503, "{body}");
    let row = rig.only_row(&[&rig.token, secret_of(&rig.token)]).await;
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.reason.as_deref(), Some("unavailable"));
    assert_eq!(row.actor_id, Some(rig.alice));
    assert_eq!(row.credential_id.as_deref(), Some(rig.key.as_str()));
}

/// The person the credential is for can't be read, so no one is known yet.
#[tokio::test]
async fn a_caller_who_cant_be_read_is_recorded_as_unavailable() {
    let rig = rig().await;
    // The signing key is made and cached; the second person is not.
    session_token(&rig.store, &rig.secret_box, ISSUER, rig.alice).await;
    rig.reload().await;
    let newcomer = person(&rig.store, "new@example.com", &["eng"]).await;
    let (token, _) = session_token(&rig.store, &rig.secret_box, ISSUER, newcomer).await;
    sqlx::query("alter table users rename to users_gone")
        .execute(rig.store.pool())
        .await
        .unwrap();
    let (status, _) = rig.model("team", GPT5, Some(&token)).await;
    assert_eq!(status, 503);
    let signature = token.rsplit('.').next().unwrap();
    let row = rig.only_row(&[&token, signature]).await;
    assert_eq!(row.event, "auth.refused");
    assert_eq!(row.reason.as_deref(), Some("unavailable"));
    assert_eq!(row.actor_kind, "anonymous");
    assert_eq!((row.actor_id, row.credential_id), (None, None));
}

#[tokio::test]
async fn a_refusal_storm_is_one_row_with_a_count() {
    let rig = rig().await;
    rig.store
        .revoke_key(&rig.key, &AuditContext::system())
        .await
        .unwrap();
    rig.reload().await;
    for _ in 0..1_000 {
        let (status, _) = rig.model("team", GPT5, Some(&rig.token)).await;
        assert_eq!(status, 403);
    }
    let row = rig.only_row(&[secret_of(&rig.token)]).await;
    assert_eq!(row.count, 1_000);
    assert_eq!(rig.audit.lost(), 0);
}

/// An allowed request leaves no row in `audit_events`.
#[tokio::test]
async fn an_allowed_request_records_nothing() {
    let rig = rig().await;
    let (status, _) = rig.model("team", GPT5, Some(&rig.token)).await;
    assert_eq!(status, 200);
    assert_eq!(rig.rows().await.len(), 0);
}
