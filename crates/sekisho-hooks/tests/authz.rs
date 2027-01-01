use std::sync::{Arc, LazyLock};
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{
    CheckedEntry, ConfigField, ConfigTarget, EntrySpec, McpRuntime, McpServerSpec,
    ServerInstructions, SignIn,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::audit::AuditContext;
use sekisho_core::formats::{AzureEndpoint, ProviderKind};
use sekisho_core::keys::EnvKeyId;
use sekisho_core::money::MicroUsd;
use sekisho_core::names::{EnvName, ModelName, ProviderName};
use sekisho_core::request_fields::{FIELDS_HEADER, GUARDED_KEYS};
use sekisho_core::secret::Secret;
use sekisho_core::secret_box::SecretBox;
use sekisho_core::session_token::{AUDIENCE, SessionClaims, SigningKey, issue};
use sekisho_core::subject_token::{self, Subject, SubjectCredential, SubjectKey};
use sekisho_core::window::{BudgetWindow, WindowKind};
use sekisho_hooks::a2a::CallerSigner;
use sekisho_hooks::authz::{A2aAuthz, HooksState, McpAuthz, ROUTE_MODEL_HEADER, router};
use sekisho_hooks::cache::AuthCache;
use sekisho_store::{
    BudgetScope, ConnectionKey, EntryKey, EnvironmentSpec, FoundEntry, NewBudget, NewConnection,
    NewModel, NewProvider, NewSource, ProviderCredential, ProviderOptions, Store, SyncFound,
    SyncOutcome, SyncRecord, effective_cap,
};
use sekisho_testkit::TestStore;
use sekisho_testkit::keys::in_a_month;
use sekisho_testkit::people::{person, session_token_at};
use sekisho_testkit::route_fields::{ONLY_MODEL, encoded};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::time::{Instant, sleep};
use tower::ServiceExt;
use uuid::Uuid;

/// The hook's clock: a day after the real now (whole seconds), so a key can
/// be created to expire exactly at it. Fixed for the whole test run.
static NOW: LazyLock<OffsetDateTime> = LazyLock::new(|| {
    (OffsetDateTime::now_utc() + time::Duration::DAY)
        .replace_nanosecond(0)
        .unwrap()
});
/// A Chat Completions call in data-team, which lists [`MODEL`].
const PATH: &str = "/env/data-team/openai/v1/chat/completions";
/// The model every call names unless it says otherwise: an OpenAI model
/// data-team lists.
const MODEL: &str = "gpt-5";
/// Claude on the Anthropic provider, in data-team.
const CLAUDE: &str = "claude-sonnet-4-5";
/// A Gemini model, in data-team.
const GEMINI: &str = "gemini-2.5-pro";
/// Claude on Azure Foundry, in data-team.
const FOUNDRY_CLAUDE: &str = "claude-sonnet";
const ISSUER: &str = "https://sekisho.test";

struct Hook {
    base: String,
    /// The same router, for calls made in process.
    routes: axum::Router,
    http: reqwest::Client,
    store: TestStore,
    secret_box: SecretBox,
    cache: Arc<AuthCache>,
    /// The owner of `token`.
    alice: Uuid,
    /// alice's active key in data-team.
    token: String,
    key: EnvKeyId,
    /// A key for ml-team.
    other_env_token: String,
    /// A data-team key that expires at `NOW`.
    expiring_now_token: String,
}

struct Reply {
    status: u16,
    json: Value,
    /// The body as sent.
    text: String,
    headers: HeaderMap,
}

async fn env(store: &Store, name: &str, models: &[&str]) -> EnvName {
    let spec = EnvironmentSpec {
        description: String::new(),
        notice: String::new(),
        access_groups: vec!["github/eng".into()],
        models: models
            .iter()
            .map(|m| ModelName::parse(m).unwrap())
            .collect(),
        owner: None,
        ..EnvironmentSpec::new(EnvName::parse(name).unwrap())
    };
    store
        .upsert_environment(
            spec,
            sekisho_testkit::people::person(store, "admin@example.com", &["eng"]).await,
            &AuditContext::system(),
        )
        .await
        .unwrap()
        .spec
        .name
}

/// Providers of four kinds and their models: `openai` (gpt-5, ml-model),
/// `anthropic` (claude-sonnet-4-5), `gemini` (gemini-2.5-pro) and an Azure
/// Foundry project with a service principal, `foundry` (claude-sonnet).
async fn providers(store: &Store, secret_box: &SecretBox) {
    let keyed =
        |name: &str, kind| NewProvider::keyed(ProviderName::parse(name).unwrap(), kind, None, "k");
    let foundry = NewProvider {
        options: ProviderOptions::Azure {
            endpoint: AzureEndpoint::parse(
                "https://my-foundry.services.ai.azure.com/api/projects/team",
            )
            .unwrap(),
        },
        credential: ProviderCredential::AzureClientSecret {
            tenant_id: "11111111-2222-3333-4444-555555555555".into(),
            client_id: "66666666-7777-8888-9999-000000000000".into(),
            client_secret: "s".into(),
        },
        // The tests make no DNS lookups.
        allow_private_network: true,
        ..keyed("foundry", ProviderKind::Azure)
    };
    for (provider, models) in [
        (
            keyed("openai", ProviderKind::OpenAi),
            &["gpt-5", "ml-model"][..],
        ),
        (keyed("anthropic", ProviderKind::Anthropic), &[CLAUDE][..]),
        (keyed("gemini", ProviderKind::Gemini), &[GEMINI][..]),
        (foundry, &[FOUNDRY_CLAUDE][..]),
    ] {
        let name = provider.name.clone();
        store
            .create_provider(secret_box, provider, &AuditContext::system())
            .await
            .unwrap();
        for model in models {
            store
                .create_model(
                    NewModel {
                        name: ModelName::parse(model).unwrap(),
                        provider: name.clone(),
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
    }
}

/// The hook, its cache reloaded on change notifications as in `serve`.
async fn hook() -> Hook {
    let app = hook_without_refresh().await;
    app.cache.spawn_refresh(app.store.clone());
    app
}

/// The hook with a cache that changes only when the test reloads it.
async fn hook_without_refresh() -> Hook {
    let (store, secret_box) = sekisho_testkit::store().await;
    providers(&store, &secret_box).await;
    let data = env(
        &store,
        "data-team",
        &[MODEL, CLAUDE, GEMINI, FOUNDRY_CLAUDE],
    )
    .await;
    let ml = env(&store, "ml-team", &["ml-model"]).await;
    let (key, token) = store
        .create_key(
            &data,
            sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await,
            "ci",
            in_a_month(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (_, other_env_token) = store
        .create_key(
            &ml,
            sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await,
            "ci",
            in_a_month(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (_, expiring_now_token) = store
        .create_key(
            &data,
            sekisho_testkit::people::person(&store, "bob@example.com", &["eng"]).await,
            "short",
            Some(*NOW),
            &AuditContext::system(),
        )
        .await
        .unwrap();

    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    let state = HooksState {
        cache: Arc::clone(&cache),
        store: store.clone(),
        clock: Arc::new(|| *NOW),
        mcp: McpAuthz {
            subject_key: SubjectKey::new([7; 32]),
            gateway_url: ISSUER.into(),
        },
        a2a: A2aAuthz {
            signer: CallerSigner::new(secret_box.clone()),
        },
        audit: sekisho_store::audit::AuditWriter::start(store.clone(), 1_000).0,
        trusted_proxies: Vec::new().into(),
    };
    let routes = router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = routes.clone();
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });
    Hook {
        base: format!("http://{addr}"),
        routes,
        http: reqwest::Client::new(),
        store,
        secret_box,
        cache,
        alice: key.owner,
        token,
        key: key.id,
        other_env_token,
        expiring_now_token,
    }
}

/// The environment of the route a well-formed `/env/<name>/…` path matches.
fn route_env(path: &str) -> Option<&str> {
    path.strip_prefix("/env/")?.split('/').next()
}

/// Calls the hook as agentgateway's `llm:` block does for the path: the
/// client's method and path, an empty body, the Authorization header, the
/// path's `x-sekisho-env` and [`MODEL`] as `x-sekisho-model`.
async fn call_with(app: &Hook, method: &str, path: &str, authorization: &[HeaderValue]) -> Reply {
    call_model(app, method, path, Some(MODEL), authorization).await
}

/// [`call_with`] naming `model`, or no model.
async fn call_model(
    app: &Hook,
    method: &str,
    path: &str,
    model: Option<&str>,
    authorization: &[HeaderValue],
) -> Reply {
    let env: Vec<HeaderValue> = route_env(path)
        .map(|e| HeaderValue::from_str(e).unwrap())
        .into_iter()
        .collect();
    let model: Vec<HeaderValue> = model
        .map(|m| HeaderValue::from_str(m).unwrap())
        .into_iter()
        .collect();
    send(app, method, path, &env, &model, authorization).await
}

/// Calls the hook with explicit `x-sekisho-env` values and [`MODEL`].
async fn call_route(
    app: &Hook,
    method: &str,
    path: &str,
    env: &[HeaderValue],
    authorization: &[HeaderValue],
) -> Reply {
    let model = [HeaderValue::from_static(MODEL)];
    send(app, method, path, env, &model, authorization).await
}

/// Calls the hook with explicit `x-sekisho-env` and `x-sekisho-model`
/// values.
async fn send(
    app: &Hook,
    method: &str,
    path: &str,
    env: &[HeaderValue],
    model: &[HeaderValue],
    authorization: &[HeaderValue],
) -> Reply {
    let fields = [HeaderValue::from_static(ONLY_MODEL)];
    send_fields(app, method, path, (env, model, &fields), authorization).await
}

/// [`send`] with explicit [`FIELDS_HEADER`] values too.
async fn send_fields(
    app: &Hook,
    method: &str,
    path: &str,
    (env, model, fields): (&[HeaderValue], &[HeaderValue], &[HeaderValue]),
    authorization: &[HeaderValue],
) -> Reply {
    let mut headers = HeaderMap::new();
    for value in fields {
        headers.append(FIELDS_HEADER, value.clone());
    }
    for value in authorization {
        headers.append(AUTHORIZATION, value.clone());
    }
    for value in env {
        headers.append("x-sekisho-env", value.clone());
    }
    for value in model {
        headers.append(ROUTE_MODEL_HEADER, value.clone());
    }
    let resp = app
        .http
        .request(method.parse().unwrap(), format!("{}{path}", app.base))
        .headers(headers)
        .send()
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let text = resp.text().await.unwrap();
    Reply {
        status,
        json: serde_json::from_str(&text).unwrap_or(Value::Null),
        text,
        headers,
    }
}

async fn call(app: &Hook, path: &str, header: Option<&str>) -> Reply {
    let values: Vec<HeaderValue> = header
        .map(|h| HeaderValue::from_str(h).unwrap())
        .into_iter()
        .collect();
    call_with(app, "POST", path, &values).await
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

async fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "{what} not cached within 1 s"
        );
        sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn authz_allows_active_key() {
    let app = hook().await;
    let r = call(&app, PATH, Some(&bearer(&app.token))).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.headers["x-sekisho-key"], app.key.as_str());
    let alice = sekisho_testkit::people::person(&app.store, "alice@example.com", &["eng"]).await;
    assert_eq!(r.headers["x-sekisho-person"], alice.to_string().as_str());
    assert_eq!(r.headers["x-sekisho-env"], "data-team");
    // A lowercase scheme, and the two queries the gateway lets through.
    for path in [
        PATH,
        "/env/data-team/anthropic/v1/messages?beta=true",
        "/env/data-team/openai/v1/responses",
    ] {
        let value = HeaderValue::from_str(&format!("bearer {}", app.token)).unwrap();
        let r = call_with(&app, "POST", path, &[value]).await;
        assert_eq!(r.status, 200, "{path}: {}", r.json);
    }
}

#[tokio::test]
async fn authz_rejects_malformed_and_foreign_credentials() {
    let app = hook().await;
    let other_env_token = bearer(&app.other_env_token);
    let expiring_now_token = bearer(&app.expiring_now_token);
    for (hdr, status) in [
        (None, 401),
        (Some("Basic abc"), 401),
        (Some("Bearer garbage"), 401),
        (Some(other_env_token.as_str()), 403),
        (Some(expiring_now_token.as_str()), 403),
    ] {
        let r = call(&app, PATH, hdr).await;
        assert_eq!(r.status, status, "{hdr:?}");
        assert!(r.json["error"].is_string());
    }
    assert_eq!(
        call(&app, PATH, Some(&other_env_token)).await.json["reason"],
        "wrong_environment"
    );
    assert_eq!(
        call(&app, PATH, Some(&expiring_now_token)).await.json["reason"],
        "expired"
    );

    // More odd headers: always a JSON 401 or 403, never 200 or 500.
    let (id, _) = sekisho_core::keys::parse_token(&app.token).unwrap();
    let wrong_secret = format!("Bearer sek_{id}_{}", "A".repeat(43));
    let unknown_key = format!("Bearer sek_aaaaaaaaaaaa_{}", "A".repeat(43));
    let two = [
        HeaderValue::from_str(&bearer(&app.token)).unwrap(),
        HeaderValue::from_str(&bearer(&app.token)).unwrap(),
    ];
    let cases: Vec<(Vec<HeaderValue>, u16, Option<&str>)> = vec![
        (vec![HeaderValue::from_static("Bearer")], 401, None),
        (vec![HeaderValue::from_static("Bearer ")], 401, None),
        (vec![HeaderValue::from_str(&app.token).unwrap()], 401, None), // no scheme
        (
            vec![HeaderValue::from_bytes(b"Bearer sek_\xff").unwrap()],
            401,
            None,
        ),
        (two.to_vec(), 401, None),
        (
            vec![HeaderValue::from_str(&wrong_secret).unwrap()],
            403,
            Some("unknown_key"),
        ),
        (
            vec![HeaderValue::from_str(&unknown_key).unwrap()],
            403,
            Some("unknown_key"),
        ),
    ];
    for (values, status, reason) in cases {
        let r = call_with(&app, "POST", PATH, &values).await;
        assert_eq!(r.status, status, "{values:?}");
        assert!(r.json["error"].is_string(), "{values:?}");
        if let Some(reason) = reason {
            assert_eq!(r.json["reason"], reason, "{values:?}");
        }
    }
    // The right key on a route of no or another environment.
    for path in [
        "/v1/chat/completions",
        "/env/ml-team/openai/v1/chat/completions",
        "/env/Not_An_Env/openai",
        "/env/ghost-team/openai",
    ] {
        let r = call(&app, path, Some(&bearer(&app.token))).await;
        assert_eq!(
            (r.status, &r.json["reason"]),
            (403, &Value::from("wrong_environment")),
            "{path}"
        );
    }
}

#[tokio::test]
async fn suspended_and_revoked_keys_are_refused() {
    let app = hook().await;
    let token = bearer(&app.token);
    app.store
        .set_suspended(&app.key, true, &AuditContext::system())
        .await
        .unwrap();
    wait_for("suspension", || app.cache.key(&app.key).unwrap().suspended).await;
    let r = call(&app, PATH, Some(&token)).await;
    assert_eq!(
        (r.status, &r.json["reason"]),
        (403, &Value::from("suspended"))
    );
    app.store
        .set_suspended(&app.key, false, &AuditContext::system())
        .await
        .unwrap();
    wait_for("resumption", || !app.cache.key(&app.key).unwrap().suspended).await;
    assert_eq!(call(&app, PATH, Some(&token)).await.status, 200);
}

#[tokio::test]
async fn revoked_key_is_403_reason_revoked() {
    let app = hook().await;
    app.store
        .revoke_key(&app.key, &AuditContext::system())
        .await
        .unwrap();
    wait_for("revocation", || app.cache.key(&app.key).unwrap().revoked).await;
    let r = call(&app, PATH, Some(&bearer(&app.token))).await;
    assert_eq!(r.status, 403);
    assert_eq!(
        (&r.json["error"], &r.json["reason"]),
        (&Value::from("forbidden"), &Value::from("revoked"))
    );
}

async fn budget(store: &Store, name: &str, scope: BudgetScope, usd: &str) -> uuid::Uuid {
    store
        .create_budget(
            NewBudget {
                name: name.into(),
                scope,
                limit: MicroUsd::from_usd_str(usd).unwrap(),
                window: BudgetWindow {
                    kind: WindowKind::Month,
                    calendar: true,
                },
            },
            &AuditContext::system(),
        )
        .await
        .unwrap()
        .id
}

#[tokio::test]
/// D234: 402 with `x-should-retry: false`, so coding tools stop at once
/// and show the message rather than retry for minutes.
async fn budget_exhausted_is_402_with_message() {
    let app = hook().await;
    let path = PATH;
    let token = bearer(&app.token);
    let data = EnvName::parse("data-team").unwrap();
    // environment budget $0.01, pre-charged 13500 micro-USD
    let team = budget(
        &app.store,
        "team",
        BudgetScope::Environment(data.clone()),
        "0.01",
    )
    .await;
    assert_eq!(call(&app, path, Some(&token)).await.status, 200); // not used up yet
    app.store
        .charge(&[team], MicroUsd(13_500), *NOW)
        .await
        .unwrap();
    let r = call(&app, path, Some(&token)).await;
    assert_eq!(r.status, 402);
    assert_eq!(r.json["error"], "budget_exhausted");
    assert_eq!(
        r.headers
            .get("x-should-retry")
            .and_then(|v| v.to_str().ok()),
        Some("false")
    );
    // The calendar month after NOW starts at UTC midnight on the 1st.
    let month = BudgetWindow {
        kind: WindowKind::Month,
        calendar: true,
    };
    let resets_at = month.current(*NOW, *NOW).1.format(&Rfc3339).unwrap();
    assert!(resets_at.ends_with("-01T00:00:00Z"), "{resets_at}");
    assert_eq!(
        (&r.json["budget"], &r.json["resets_at"]),
        (&Value::from("team"), &Value::from(resets_at.as_str()))
    );
    assert!(
        r.json["message"]
            .as_str()
            .unwrap()
            .contains(&format!("until {resets_at}"))
    );
    assert_eq!(
        r.json["message"],
        format!("Budget 'team' is used up until {resets_at}.")
    );
}

#[tokio::test]
async fn only_applicable_budgets_refuse() {
    let app = hook().await;
    let token = bearer(&app.token);
    let ml = EnvName::parse("ml-team").unwrap();
    // Used-up budgets of someone else and of another environment do not apply.
    let other_person = budget(
        &app.store,
        "bob",
        BudgetScope::Person {
            person: sekisho_testkit::people::person(&app.store, "bob@example.com", &["eng"]).await,
            environment: None,
        },
        "0",
    )
    .await;
    let other_env = budget(&app.store, "ml", BudgetScope::Environment(ml.clone()), "0").await;
    let alice_in_ml = budget(
        &app.store,
        "alice-ml",
        BudgetScope::Person {
            person: sekisho_testkit::people::person(&app.store, "alice@example.com", &["eng"])
                .await,
            environment: Some(ml),
        },
        "0",
    )
    .await;
    let _ = (other_person, other_env, alice_in_ml);
    assert_eq!(call(&app, PATH, Some(&token)).await.status, 200);
    // alice's own budget across environments does.
    budget(
        &app.store,
        "alice",
        BudgetScope::Person {
            person: sekisho_testkit::people::person(&app.store, "alice@example.com", &["eng"])
                .await,
            environment: None,
        },
        "0",
    )
    .await;
    let r = call(&app, PATH, Some(&token)).await;
    assert_eq!((r.status, &r.json["budget"]), (402, &Value::from("alice")));
    // So does a budget on the key itself.
    let app2 = hook().await;
    budget(
        &app2.store,
        "ci-key",
        BudgetScope::Key(app2.key.clone()),
        "0",
    )
    .await;
    let r = call(&app2, PATH, Some(&bearer(&app2.token))).await;
    assert_eq!((r.status, &r.json["budget"]), (402, &Value::from("ci-key")));
}

#[tokio::test]
async fn budget_check_failure_fails_closed() {
    let app = hook().await;
    app.store.pool().close().await;
    let r = call(&app, PATH, Some(&bearer(&app.token))).await;
    assert_eq!(r.status, 503);
    assert_eq!(r.json["error"], "unavailable");
}

/// agentgateway may match routes on a normalised path while forwarding the
/// original one, so the hook trusts the environment the route adds
/// (`x-sekisho-env`), never the path.
#[tokio::test]
async fn environment_comes_from_the_route_not_the_path() {
    let app = hook().await;
    let key = [HeaderValue::from_str(&bearer(&app.token)).unwrap()];
    let data = [HeaderValue::from_static("data-team")];
    let ml = [HeaderValue::from_static("ml-team")];
    // data-team's route, whatever the path says.
    let r = call_route(
        &app,
        "POST",
        "/env/ml-team/openai/v1/chat/completions",
        &data,
        &key,
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.json);
    // reqwest resolves the dot segments before sending.
    let r = call_route(
        &app,
        "POST",
        "/env/ml-team/../data-team/openai/v1/chat/completions",
        &data,
        &key,
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.json);
    // ml-team's route with a path that claims data-team.
    let r = call_route(&app, "POST", PATH, &ml, &key).await;
    assert_eq!(
        (r.status, &r.json["reason"]),
        (403, &Value::from("wrong_environment"))
    );
    // No route environment, or two of them: refused.
    for env in [
        &[][..],
        &[data[0].clone(), ml[0].clone()][..],
        &[data[0].clone(), data[0].clone()][..],
    ] {
        let r = call_route(&app, "POST", PATH, env, &key).await;
        assert_eq!(
            (r.status, &r.json["reason"]),
            (403, &Value::from("wrong_environment")),
            "{env:?}"
        );
    }
}

/// A session for `user` and its token, issued at the hook's clock, with the
/// cache reloaded so it knows the signing key.
async fn session(app: &Hook, user: Uuid) -> (String, Uuid) {
    let made = session_token_at(&app.store, &app.secret_box, ISSUER, user, *NOW).await;
    app.cache.reload(&app.store).await.unwrap();
    made
}

fn reason(r: &Reply) -> &str {
    r.json["reason"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn a_session_token_is_allowed_and_names_its_person() {
    let app = hook().await;
    let (token, _) = session(&app, app.alice).await;
    let r = call(&app, PATH, Some(&bearer(&token))).await;
    assert_eq!(r.status, 200, "{}", r.json);
    assert_eq!(r.headers["x-sekisho-key"], "none");
    assert_eq!(
        r.headers["x-sekisho-person"],
        app.alice.to_string().as_str()
    );
    assert_eq!(r.headers["x-sekisho-env"], "data-team");
}

#[tokio::test]
async fn forged_and_foreign_tokens_are_refused() {
    let app = hook().await;
    let (_, session) = session(&app, app.alice).await;
    let key = app
        .store
        .active_signing_key(&app.secret_box, *NOW)
        .await
        .unwrap()
        .unwrap();
    let claims = |iss: &str, exp: i64| SessionClaims {
        iss: iss.into(),
        sub: app.alice.to_string(),
        aud: AUDIENCE.into(),
        sid: session.to_string(),
        client_id: "sekisho-cli".into(),
        iat: NOW.unix_timestamp(),
        exp,
    };
    let later = NOW.unix_timestamp() + 3600;
    // Another ES384 key under the same kid.
    let same_kid = SigningKey::from_private(
        key.kid().to_owned(),
        key.alg(),
        &SigningKey::generate().private_bytes(),
    )
    .unwrap();
    let hs256 = {
        let mut header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256);
        header.kid = Some(key.kid().to_owned());
        jsonwebtoken::encode(
            &header,
            &claims(ISSUER, later),
            &jsonwebtoken::EncodingKey::from_secret(&key.public().key).unwrap(),
        )
        .unwrap()
    };
    let tampered = {
        let good = issue(&key, &claims(ISSUER, later));
        let other = issue(
            &key,
            &SessionClaims {
                sub: Uuid::nil().to_string(),
                ..claims(ISSUER, later)
            },
        );
        let signature = good.rsplit('.').next().unwrap().to_owned();
        format!("{}.{signature}", other.rsplit_once('.').unwrap().0)
    };
    let cases = [
        (
            "another key with the same kid",
            issue(&same_kid, &claims(ISSUER, later)),
            "invalid_token",
        ),
        (
            "an unknown key",
            issue(&SigningKey::generate(), &claims(ISSUER, later)),
            "invalid_token",
        ),
        (
            "another issuer",
            issue(&key, &claims("https://evil.test", later)),
            "invalid_token",
        ),
        ("HS256 keyed with the public key", hs256, "invalid_token"),
        (
            "alg none",
            "eyJhbGciOiJub25lIn0.eyJzdWIiOiJ4In0.c2ln".to_owned(),
            "invalid_token",
        ),
        ("a signature over other claims", tampered, "invalid_token"),
        (
            "expired",
            issue(&key, &claims(ISSUER, NOW.unix_timestamp())),
            "token_expired",
        ),
    ];
    for (what, token, want) in &cases {
        let r = call(&app, PATH, Some(&bearer(token))).await;
        assert_eq!((r.status, reason(&r)), (401, *want), "{what}: {}", r.json);
        assert_eq!(r.json["error"], "unauthorized", "{what}");
    }
    // A token is checked before any database read: with the database gone,
    // the answers are the same.
    app.store.pool().close().await;
    for (what, token, want) in &cases {
        let r = call(&app, PATH, Some(&bearer(token))).await;
        assert_eq!(
            (r.status, reason(&r)),
            (401, *want),
            "{what} without a database"
        );
    }
}

#[tokio::test]
async fn an_ended_session_or_disabled_user_is_401_session_ended() {
    let app = hook().await;
    let (ended, session_id) = session(&app, app.alice).await;
    app.store
        .end_session(
            &session_id,
            "revoked",
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    app.cache.reload(&app.store).await.unwrap();
    let r = call(&app, PATH, Some(&bearer(&ended))).await;
    assert_eq!((r.status, reason(&r)), (401, "session_ended"), "{}", r.json);

    let bob = person(&app.store, "bob@example.com", &["eng"]).await;
    let (token, _) = session(&app, bob).await;
    assert_eq!(call(&app, PATH, Some(&bearer(&token))).await.status, 200);
    app.store
        .set_disabled(
            &bob,
            true,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    app.cache.reload(&app.store).await.unwrap();
    let r = call(&app, PATH, Some(&bearer(&token))).await;
    assert_eq!((r.status, reason(&r)), (401, "session_ended"), "{}", r.json);

    // Disabling ends sessions too; a disabled user is refused even where
    // their session row was left open.
    let carol = person(&app.store, "carol@example.com", &["eng"]).await;
    let (token, _) = session(&app, carol).await;
    sqlx::query("update users set disabled_at = now() where id = $1")
        .bind(carol)
        .execute(app.store.pool())
        .await
        .unwrap();
    app.cache.reload(&app.store).await.unwrap();
    let r = call(&app, PATH, Some(&bearer(&token))).await;
    assert_eq!((r.status, reason(&r)), (401, "session_ended"), "{}", r.json);
}

#[tokio::test]
async fn a_session_without_access_is_403_no_access() {
    let app = hook().await;
    let carol = person(&app.store, "carol@example.com", &["ops"]).await;
    let (token, _) = session(&app, carol).await;
    let r = call(&app, PATH, Some(&bearer(&token))).await;
    assert_eq!((r.status, reason(&r)), (403, "no_access"), "{}", r.json);
}

#[tokio::test]
async fn a_key_whose_owner_lost_access_is_403_invalid_until_access_returns() {
    let app = hook().await;
    let token = bearer(&app.token);
    person(&app.store, "alice@example.com", &[]).await; // left eng
    app.cache.reload(&app.store).await.unwrap();
    let r = call(&app, PATH, Some(&token)).await;
    assert_eq!((r.status, reason(&r)), (403, "invalid"), "{}", r.json);
    person(&app.store, "alice@example.com", &["eng"]).await;
    app.cache.reload(&app.store).await.unwrap();
    assert_eq!(call(&app, PATH, Some(&token)).await.status, 200);
    app.store
        .set_disabled(
            &app.alice,
            true,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    app.cache.reload(&app.store).await.unwrap();
    let r = call(&app, PATH, Some(&token)).await;
    assert_eq!((r.status, reason(&r)), (403, "invalid"), "{}", r.json);
}

#[tokio::test]
async fn a_new_users_first_request_is_found() {
    // No refresh task: a reload after the insert below would load dave
    // before his request does.
    let app = hook_without_refresh().await;
    // The signing key first, made and cached by `session`.
    session(&app, app.alice).await;
    // A user the cache hasn't loaded: written without a notification, as if
    // they signed in on another replica a moment ago.
    let dave: Uuid = sqlx::query_scalar(
        "insert into users (email, dex_subject, idp_groups) \
         values ('dave@example.com', 'test|dave', '{github/eng}') returning id",
    )
    .fetch_one(app.store.pool())
    .await
    .unwrap();
    let (token, _) = session_token_at(&app.store, &app.secret_box, ISSUER, dave, *NOW).await;
    assert!(app.cache.user(&dave).is_none());
    let r = call(&app, PATH, Some(&bearer(&token))).await;
    assert_eq!(r.status, 200, "{}", r.json);
    // The hook keeps the user it read until the next reload.
    assert!(app.cache.user(&dave).is_some());
}

#[tokio::test]
async fn person_budgets_refuse_a_session() {
    let app = hook().await;
    let (token, _) = session(&app, app.alice).await;
    assert_eq!(call(&app, PATH, Some(&bearer(&token))).await.status, 200);
    budget(
        &app.store,
        "alice",
        BudgetScope::Person {
            person: app.alice,
            environment: None,
        },
        "0",
    )
    .await;
    let r = call(&app, PATH, Some(&bearer(&token))).await;
    assert_eq!(
        (r.status, &r.json["error"]),
        (402, &serde_json::json!("budget_exhausted")),
        "{}",
        r.json
    );
}

/// A POST through the key's route of data-team, naming `model`.
async fn post(app: &Hook, path: &str, model: Option<&str>) -> Reply {
    let key = [HeaderValue::from_str(&bearer(&app.token)).unwrap()];
    call_model(app, "POST", path, model, &key).await
}

/// The refusal's error, and that it carries no `reason`: the e2e helper
/// `wait_route_at` reads a `reason` as the hook not knowing the key yet.
fn error(r: &Reply) -> &str {
    assert!(r.json.get("reason").is_none(), "{}", r.json);
    r.json["error"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn a_model_the_environment_lists_is_allowed() {
    let app = hook().await;
    for (path, model) in [
        (PATH, MODEL),
        ("/env/data-team/openai/v1/responses", MODEL),
        ("/env/data-team/anthropic/v1/messages", CLAUDE),
        ("/env/data-team/anthropic/v1/messages/count_tokens", CLAUDE),
        ("/env/data-team/anthropic/v1/messages", MODEL),
        ("/env/data-team/openai/v1/chat/completions", CLAUDE),
        ("/env/data-team/anthropic/v1/messages", FOUNDRY_CLAUDE),
        (
            "/env/data-team/gemini/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse",
            GEMINI,
        ),
        (
            "/env/data-team/gemini/v1/models/gemini-2.5-pro:countTokens",
            GEMINI,
        ),
        ("/env/data-team/openai/v1/responses", GEMINI),
    ] {
        let r = post(&app, path, Some(model)).await;
        assert_eq!(r.status, 200, "{model} at {path}: {}", r.json);
    }
    let (token, _) = session(&app, app.alice).await;
    let session = [HeaderValue::from_str(&bearer(&token)).unwrap()];
    let r = call_model(&app, "POST", PATH, Some(MODEL), &session).await;
    assert_eq!(r.status, 200, "{}", r.json);
}

#[tokio::test]
async fn a_model_outside_the_environment_is_not_found() {
    let app = hook().await;
    // ml-team's model, and a name Sekisho has nowhere.
    let elsewhere = post(&app, PATH, Some("ml-model")).await;
    let nowhere = post(&app, PATH, Some("ml-modex")).await;
    for r in [&elsewhere, &nowhere] {
        assert_eq!((r.status, error(r)), (404, "model_not_found"), "{}", r.json);
    }
    assert_eq!(
        elsewhere.json["message"],
        "this environment has no model named ml-model"
    );
    // Byte for byte the same answer, but for the name.
    assert_eq!(elsewhere.text.replace("ml-model", "ml-modex"), nowhere.text);
    assert_eq!(
        elsewhere.headers.get("content-type"),
        nowhere.headers.get("content-type")
    );
    // Names are exact.
    let r = post(&app, PATH, Some("GPT-5")).await;
    assert_eq!((r.status, error(&r)), (404, "model_not_found"));
    // No model, an empty one, or two: refused the same way.
    let key = [HeaderValue::from_str(&bearer(&app.token)).unwrap()];
    let env = [HeaderValue::from_static("data-team")];
    for model in [
        &[][..],
        &[HeaderValue::from_static("")][..],
        &[
            HeaderValue::from_static(MODEL),
            HeaderValue::from_static(MODEL),
        ][..],
        &[
            HeaderValue::from_static(MODEL),
            HeaderValue::from_static("ml-model"),
        ][..],
    ] {
        let r = send(&app, "POST", PATH, &env, model, &key).await;
        assert_eq!(
            (r.status, error(&r)),
            (404, "model_not_found"),
            "{model:?}: {}",
            r.json
        );
    }
    // A session too.
    let (token, _) = session(&app, app.alice).await;
    let session = [HeaderValue::from_str(&bearer(&token)).unwrap()];
    let r = call_model(&app, "POST", PATH, Some("ml-model"), &session).await;
    assert_eq!(r.status, 404);
    assert_eq!(r.text, elsewhere.text);
}

/// A POST naming `model` whose body had `fields` too ([`encoded`]).
async fn post_fields(app: &Hook, token: &str, path: &str, model: &str, fields: Value) -> Reply {
    let env = [HeaderValue::from_static("data-team")];
    let model = [HeaderValue::from_str(model).unwrap()];
    let fields = [HeaderValue::from_str(&encoded(fields)).unwrap()];
    let token = [HeaderValue::from_str(&bearer(token)).unwrap()];
    send_fields(app, "POST", path, (&env, &model, &fields), &token).await
}

const MESSAGES: &str = "/env/data-team/anthropic/v1/messages";
/// A second model of [`MODEL`]'s provider, and one of [`CLAUDE`]'s.
const MODEL_B: &str = "gpt-5-mini";
const CLAUDE_B: &str = "claude-opus-4-5";

/// data-team with [`MODEL_B`] and [`CLAUDE_B`] listed as well.
async fn hook_with_second_models() -> Hook {
    let app = hook().await;
    for (name, provider) in [(MODEL_B, "openai"), (CLAUDE_B, "anthropic")] {
        app.store
            .create_model(
                NewModel {
                    name: ModelName::parse(name).unwrap(),
                    provider: ProviderName::parse(provider).unwrap(),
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
    let models = [MODEL, CLAUDE, GEMINI, FOUNDRY_CLAUDE, MODEL_B, CLAUDE_B];
    env(&app.store, "data-team", &models).await;
    wait_for("the second models", || {
        app.cache
            .environment(&EnvName::parse("data-team").unwrap())
            .is_some_and(|e| e.models.contains_key(CLAUDE_B))
    })
    .await;
    app
}

/// A provider written in Go reads `Model` as `model`, and the last one wins
/// (D393).
#[tokio::test]
async fn a_respelled_key_is_400() {
    let app = hook().await;
    for key in [
        "Model",
        "MODEL",
        "Models",
        "Fallbacks",
        "Preset",
        "\u{17f}tream",
        // The Kelvin sign.
        "fallbac\u{212a}s",
        "Stream_Options",
        "Tools",
        "Input",
        "Messages",
    ] {
        let r = post_fields(
            &app,
            &app.token,
            PATH,
            MODEL,
            json!({ "keys": ["model", key] }),
        )
        .await;
        assert_eq!(
            (r.status, error(&r)),
            (400, "respelled_key"),
            "{key}: {}",
            r.json
        );
        assert!(
            r.json["message"].as_str().unwrap().contains(key),
            "{}",
            r.json
        );
    }
    for fields in [
        json!({ "tools": [{ "type": "advisor_20260301", "Model": MODEL_B }] }),
        json!({ "tools": [{ "type": "image_generation", "model": MODEL, "svg": { "model": MODEL, "Model": "x" } }] }),
        json!({ "tools": [{ "type": "openrouter:fusion", "parameters": { "analysis_models": [MODEL], "Analysis_model\u{17f}": ["x"] } }] }),
        json!({ "tools": [{ "type": "openrouter:subagent", "parameters": { "TOOLS": [] } }] }),
        json!({ "fallbacks": [{ "model": MODEL, "Model": "x" }] }),
        json!({ "tools": [{ "type": "openrouter:subagent", "parameters": { "Model": "x" } }] }),
        json!({ "tools": [{ "Type": "image_generation" }] }),
        json!({ "tools": [{ "type": "function", "Type": "image_generation" }] }),
        json!({ "tools": [{ "type": "image_generation", "model": MODEL, "Svg": { "model": "x" } }] }),
        json!({ "tools": [{ "type": "openrouter:subagent", "Parameters": { "model": "x" } }] }),
        json!({ "tools": [{ "type": "image_generation", "model": MODEL, "Output_Format": "svg" }] }),
    ] {
        let r = post_fields(&app, &app.token, PATH, MODEL, fields.clone()).await;
        assert_eq!(
            (r.status, error(&r)),
            (400, "respelled_key"),
            "{fields}: {}",
            r.json
        );
    }
    // Every guarded key as it should be.
    let all = json!({ "keys": GUARDED_KEYS, "tools": [] });
    let r = post_fields(&app, &app.token, PATH, MODEL, all).await;
    assert_eq!(r.status, 200, "{}", r.json);
}

#[tokio::test]
async fn a_second_model_the_environment_lists_is_allowed() {
    let app = hook_with_second_models().await;
    let (session, _) = session(&app, app.alice).await;
    for (path, model, fields) in [
        (PATH, MODEL, json!({ "models": [MODEL, MODEL_B] })),
        (
            PATH,
            MODEL,
            json!({ "models": [], "fallbacks": [], "tools": [] }),
        ),
        (
            MESSAGES,
            CLAUDE,
            json!({ "fallbacks": [{ "model": CLAUDE_B, "max_tokens": 5 }] }),
        ),
        (
            MESSAGES,
            CLAUDE,
            json!({ "tools": [{ "type": "advisor_20260301", "model": CLAUDE_B }, { "type": "web_search_20250305" }] }),
        ),
        (
            PATH,
            MODEL,
            json!({ "tools": [
                { "type": "image_generation", "model": MODEL_B, "svg": { "model": MODEL } },
                { "type": "openrouter:advisor", "parameters": { "model": MODEL_B } },
                { "type": "openrouter:fusion", "parameters": { "model": MODEL, "analysis_models": [MODEL_B] } },
                // It runs the request's own model unless it names one.
                { "type": "openrouter:subagent" },
                { "type": "openrouter:subagent", "parameters": null },
                { "type": "openrouter:subagent", "parameters": { "model": null } },
                // Only OpenRouter reads a tool's `parameters`.
                { "type": "web_search", "parameters": { "model": "gpt-9" } },
                { "type": "openrouter:web_search", "parameters": {} },
                // So does this one's judge; only its analysts have a default.
                { "type": "openrouter:fusion", "parameters": { "analysis_models": [MODEL_B] } },
                { "type": "openrouter:image_generation", "parameters": { "model": MODEL_B } },
                { "type": "image_generation", "model": MODEL_B, "output_format": "png" },
            ] }),
        ),
        // Tools nested in a tool, an input item or a message. A nested one
        // still has all its keys.
        (
            PATH,
            MODEL,
            json!({
                "tools": [{ "type": "openrouter:subagent", "parameters": { "tools": [
                    { "type": "openrouter:advisor", "name": "a", "parameters": { "model": MODEL_B } },
                    { "type": "openrouter:web_search" }
                ] } }],
                "input_tools": [[{ "type": "image_generation", "model": MODEL_B }], [{ "type": "web_search" }]]
            }),
        ),
        (
            MESSAGES,
            CLAUDE,
            json!({ "message_tools": [[[], [{ "type": "advisor_20260301", "model": CLAUDE_B }]]] }),
        ),
    ] {
        for token in [&app.token, &session] {
            let r = post_fields(&app, token, path, model, fields.clone()).await;
            assert_eq!(r.status, 200, "{fields}: {}", r.json);
        }
    }
}

#[tokio::test]
async fn a_second_model_that_isnt_allowed_is_400() {
    let app = hook_with_second_models().await;
    // Another environment's model of the same provider, one Sekisho has
    // nowhere, and one this environment lists from another provider, which
    // would get the name as it is.
    for second in ["ml-model", "gpt-9", CLAUDE] {
        for fields in [
            json!({ "models": [MODEL_B, second] }),
            json!({ "fallbacks": [{ "model": second }] }),
            json!({ "tools": [{ "type": "advisor_20260301", "model": second }] }),
            json!({ "tools": [{ "type": "image_generation", "model": MODEL_B, "svg": { "model": second } }] }),
            json!({ "tools": [{ "type": "openrouter:subagent", "parameters": { "model": second } }] }),
            json!({ "tools": [{ "type": "openrouter:fusion", "parameters": { "model": MODEL, "analysis_models": [second] } }] }),
            // A tool Sekisho doesn't know, and one without a type.
            json!({ "tools": [{ "type": "new_tool", "model": second }] }),
            json!({ "tools": [{ "model": second }] }),
            json!({ "tools": [{ "type": "openrouter:subagent", "parameters": { "tools": [
                { "type": "openrouter:advisor", "parameters": { "model": second } }
            ] } }] }),
            // A model beside `parameters` doesn't stand for the one in it.
            json!({ "tools": [{ "type": "openrouter:advisor", "model": MODEL_B, "parameters": { "model": second } }] }),
            json!({ "input_tools": [[], [{ "type": "image_generation", "model": second }]] }),
            json!({ "message_tools": [[[{ "type": "advisor_20260301", "model": second }]]] }),
        ] {
            let r = post_fields(&app, &app.token, PATH, MODEL, fields.clone()).await;
            assert_eq!(
                (r.status, error(&r)),
                (400, "second_model_not_allowed"),
                "{fields}: {}",
                r.json
            );
            assert!(
                r.json["message"].as_str().unwrap().contains(second),
                "{}",
                r.json
            );
        }
    }
    // Claude Code tries again without its advisor when it reads this.
    let advisor = json!({ "tools": [{ "type": "advisor_20260301", "model": "claude-9" }] });
    let r = post_fields(&app, &app.token, MESSAGES, CLAUDE, advisor).await;
    let message = r.json["message"].as_str().unwrap();
    assert!(
        message.contains("Input tag 'advisor_20260301'"),
        "{message}"
    );
    // And without its fallbacks when it reads one of these.
    for (fallbacks, code, words) in [
        (
            json!([{ "model": "claude-9" }]),
            "second_model_not_allowed",
            "claude-9 is not a valid fallback target for",
        ),
        (
            json!("default"),
            "second_model_hidden",
            "The `fallbacks` parameter is not supported",
        ),
    ] {
        let fields = json!({ "fallbacks": fallbacks });
        let r = post_fields(&app, &app.token, MESSAGES, CLAUDE, fields).await;
        assert_eq!((r.status, error(&r)), (400, code));
        let message = r.json["message"].as_str().unwrap();
        assert!(message.contains(words), "{message}");
    }
    // The refusal for a hidden model names the tool too.
    for (tool, words) in [
        (
            json!({ "type": "advisor_20260301" }),
            "Input tag 'advisor_20260301'",
        ),
        (json!({ "model": 5 }), "A tool without a type"),
    ] {
        let fields = json!({ "tools": [tool] });
        let r = post_fields(&app, &app.token, MESSAGES, CLAUDE, fields).await;
        assert_eq!((r.status, error(&r)), (400, "second_model_hidden"));
        let message = r.json["message"].as_str().unwrap();
        assert!(message.contains(words), "{message}");
    }
}

/// The provider would pick the model, or a stored setting, and nothing says
/// which.
#[tokio::test]
async fn a_field_that_hides_the_second_model_is_400() {
    let app = hook_with_second_models().await;
    for fields in [
        json!({ "fallbacks": "default" }),
        json!({ "fallbacks": [{}] }),
        json!({ "fallbacks": ["default"] }),
        json!({ "models": MODEL }),
        json!({ "models": [5] }),
        json!({ "models": { "0": MODEL } }),
        json!({ "preset": "p" }),
        json!({ "tools": "not_a_list" }),
        json!({ "tools": ["not_an_object"] }),
        json!({ "tools": [{ "type": "web_search", "model": 5 }] }),
        // What the gateway sends for a list that is too long to look through.
        json!({ "tools": ["too_many"] }),
        json!({ "input_tools": ["too_long"] }),
        json!({ "message_tools": [["too_many"]] }),
        json!({ "tools": [{ "type": "advisor_20260301" }] }),
        json!({ "tools": [{ "type": "advisor_20270101" }] }),
        json!({ "tools": [{ "type": "image_generation" }] }),
        json!({ "tools": [{ "type": "image_generation", "model": MODEL_B, "svg": {} }] }),
        json!({ "tools": [{ "type": "openrouter:advisor" }] }),
        json!({ "tools": [{ "type": "openrouter:image_generation", "parameters": {} }] }),
        json!({ "tools": [{ "type": "openrouter:fusion", "parameters": { "model": MODEL } }] }),
        json!({ "tools": [{ "type": "openrouter:fusion", "parameters": { "analysis_models": [] } }] }),
        json!({ "tools": [{ "type": "image_generation", "model": MODEL_B, "output_format": "svg" }] }),
        // OpenRouter reads neither `model`.
        json!({ "tools": [{ "type": "openrouter:advisor", "model": MODEL_B, "parameters": {} }] }),
        json!({ "tools": [{ "type": "openrouter:image_generation", "model": MODEL_B }] }),
        json!({ "tools": [{ "type": "openrouter:subagent", "parameters": { "tools": "x" } }] }),
        json!({ "tools": [{ "type": "openrouter:subagent", "parameters": { "tools": [
            { "type": "openrouter:image_generation" }
        ] } }] }),
        json!({ "input_tools": [["not_a_list"]] }),
        json!({ "input_tools": [[{ "type": "image_generation" }]] }),
        json!({ "message_tools": [[[{ "type": "advisor_20260301" }]]] }),
        json!({ "tools": [{ "type": "openrouter:web_search", "parameters": "x" }] }),
    ] {
        let r = post_fields(&app, &app.token, PATH, MODEL, fields.clone()).await;
        assert_eq!(
            (r.status, error(&r)),
            (400, "second_model_hidden"),
            "{fields}: {}",
            r.json
        );
    }
}

/// The gateway leaves the header out when it can't read the body, so nothing
/// is known of the request's other models.
#[tokio::test]
async fn a_request_without_readable_fields_is_400() {
    let app = hook().await;
    let env = [HeaderValue::from_static("data-team")];
    let model = [HeaderValue::from_static(MODEL)];
    let key = [HeaderValue::from_str(&bearer(&app.token)).unwrap()];
    let good = HeaderValue::from_static(ONLY_MODEL);
    let not_base64 = HeaderValue::from_static("{}");
    // base64 of `{}`, and of the fields as a list: `[["model"],null,null,null,null,[],[]]`.
    let (empty, list) = (
        HeaderValue::from_static("e30="),
        HeaderValue::from_static("W1sibW9kZWwiXSxudWxsLG51bGwsbnVsbCxudWxsLFtdLFtdXQ=="),
    );
    for fields in [
        &[][..],
        &[good.clone(), good],
        &[not_base64],
        &[empty],
        &[list],
    ] {
        let r = send_fields(&app, "POST", PATH, (&env, &model, fields), &key).await;
        assert_eq!(
            (r.status, error(&r)),
            (400, "unreadable_fields"),
            "{fields:?}: {}",
            r.json
        );
    }
    // One without all the fields: base64 of `{"keys":["model"]}`.
    let part = [HeaderValue::from_static("eyJrZXlzIjpbIm1vZGVsIl19")];
    let r = send_fields(&app, "POST", PATH, (&env, &model, &part), &key).await;
    assert_eq!((r.status, error(&r)), (400, "unreadable_fields"));
    // Access, the model itself and the API that reaches it come first.
    let r = send_fields(&app, "POST", PATH, (&env, &model, &[]), &[]).await;
    assert_eq!(r.status, 401);
    let other = [HeaderValue::from_static("ml-model")];
    let r = send_fields(&app, "POST", PATH, (&env, &other, &[]), &key).await;
    assert_eq!((r.status, error(&r)), (404, "model_not_found"));
    let claude = [HeaderValue::from_static(CLAUDE)];
    let responses = "/env/data-team/openai/v1/responses";
    let r = send_fields(&app, "POST", responses, (&env, &claude, &[]), &key).await;
    assert_eq!((r.status, error(&r)), (400, "api_not_served"));
}

#[tokio::test]
async fn responses_cannot_reach_claude_on_anthropic_or_foundry() {
    let app = hook().await;
    const RESPONSES: &str = "/env/data-team/openai/v1/responses";
    for model in [CLAUDE, FOUNDRY_CLAUDE] {
        let r = post(&app, RESPONSES, Some(model)).await;
        assert_eq!((r.status, error(&r)), (400, "api_not_served"), "{model}");
        assert_eq!(
            r.json["message"],
            format!(
                "{model} can't be reached through the Responses API; \
                 use the Anthropic Messages API or the Chat Completions API"
            )
        );
        let r = post(&app, PATH, Some(model)).await;
        assert_eq!(r.status, 200, "{model} by Chat Completions: {}", r.json);
    }
    // OpenAI's own models are.
    assert_eq!(post(&app, RESPONSES, Some(MODEL)).await.status, 200);
}

#[tokio::test]
async fn the_gemini_api_reaches_only_gemini_models() {
    let app = hook().await;
    let gemini =
        |model: &str| format!("/env/data-team/gemini/v1beta/models/{model}:generateContent");
    let r = post(&app, &gemini(MODEL), Some(MODEL)).await;
    assert_eq!((r.status, error(&r)), (400, "api_not_served"));
    assert_eq!(
        r.json["message"],
        "gpt-5 can't be reached through the Gemini API; use the Anthropic Messages API, \
         the Chat Completions API or the Responses API"
    );
    let r = post(&app, &gemini(CLAUDE), Some(CLAUDE)).await;
    assert_eq!(
        (r.status, &r.json["message"]),
        (
            400,
            &Value::from(
                "claude-sonnet-4-5 can't be reached through the Gemini API; \
                 use the Anthropic Messages API or the Chat Completions API"
            )
        )
    );
    let r = post(&app, &gemini(GEMINI), Some(GEMINI)).await;
    assert_eq!(r.status, 200, "{}", r.json);
}

#[tokio::test]
async fn a_path_that_is_no_model_endpoint_is_refused() {
    let app = hook().await;
    let key = [HeaderValue::from_str(&bearer(&app.token)).unwrap()];
    for (method, path) in [
        ("POST", "/env/data-team/openai/v1/models"),
        ("GET", "/env/data-team/openai/v1/models"),
        ("POST", "/env/data-team/openai/v1/files"),
        ("POST", "/env/data-team/openai/v1/chat/completions/x"),
        ("POST", "/env/data-team/anthropic/v1/messages/batches"),
        (
            "POST",
            "/env/data-team/gemini/v1beta/models/gemini-2.5-pro:embedContent",
        ),
        ("POST", "/env/data-team/openai/v1/chat%2Fcompletions"),
        ("POST", "/env/data-team"),
        // A model endpoint, but not by POST.
        ("GET", PATH),
        ("PUT", "/env/data-team/anthropic/v1/messages"),
        ("DELETE", PATH),
    ] {
        let r = call_with(&app, method, path, &key).await;
        assert_eq!(
            (r.status, error(&r)),
            (404, "not_found"),
            "{method} {path}: {}",
            r.json
        );
        assert_eq!(r.json["message"], "not a model endpoint");
    }
    // Without a credential, the caller learns nothing of the path.
    let r = call_with(&app, "GET", "/env/data-team/openai/v1/models", &[]).await;
    assert_eq!(r.status, 401);
}

#[tokio::test]
async fn the_model_check_comes_after_access() {
    let app = hook().await;
    let unlisted = "ml-model";
    // No credential, or a key for ml-team on data-team's route.
    let r = call_model(&app, "POST", PATH, Some(unlisted), &[]).await;
    assert_eq!(r.status, 401);
    let other = [HeaderValue::from_str(&bearer(&app.other_env_token)).unwrap()];
    for path in [PATH, "/env/data-team/openai/v1/models"] {
        let r = call_model(&app, "POST", path, Some(unlisted), &other).await;
        assert_eq!(
            (r.status, reason(&r)),
            (403, "wrong_environment"),
            "{path}: {}",
            r.json
        );
    }
    // A session without access to data-team.
    let carol = person(&app.store, "carol@example.com", &["ops"]).await;
    let (token, _) = session(&app, carol).await;
    let session = [HeaderValue::from_str(&bearer(&token)).unwrap()];
    let r = call_model(&app, "POST", PATH, Some(unlisted), &session).await;
    assert_eq!((r.status, reason(&r)), (403, "no_access"), "{}", r.json);
}

#[tokio::test]
async fn a_used_up_budget_still_refuses_a_listed_model() {
    let app = hook().await;
    let data = EnvName::parse("data-team").unwrap();
    budget(&app.store, "team", BudgetScope::Environment(data), "0").await;
    let r = post(&app, PATH, Some(MODEL)).await;
    assert_eq!((r.status, &r.json["budget"]), (402, &Value::from("team")));
    // The model is checked first.
    let r = post(&app, PATH, Some("ml-model")).await;
    assert_eq!((r.status, error(&r)), (404, "model_not_found"));
    let r = post(&app, "/env/data-team/openai/v1/responses", Some(CLAUDE)).await;
    assert_eq!((r.status, error(&r)), (400, "api_not_served"));
}

#[tokio::test]
async fn a_resource_token_on_a_model_route_is_401_invalid_token() {
    let app = hook().await;
    let (cli, _) = session(&app, app.alice).await;
    let aud = format!("{ISSUER}/env/data-team/mcp");
    let token = sekisho_testkit::people::rebound(&app.store, &app.secret_box, &cli, &aud).await;
    let r = call(&app, PATH, Some(&bearer(&token))).await;
    assert_eq!((r.status, reason(&r)), (401, "invalid_token"));
}

const MCP: &str = "/env/data-team/mcp";

/// A remote server at `https://mcp.example.com/<name>`.
fn remote(name: &str, sign_in: SignIn, personal_header: bool) -> FoundEntry {
    remote_with(name, sign_in, personal_header, ServerInstructions::Drop)
}

fn remote_with(
    name: &str,
    sign_in: SignIn,
    personal_header: bool,
    instructions: ServerInstructions,
) -> FoundEntry {
    let config = personal_header
        .then(|| ConfigField {
            key: "X-Api-Key".into(),
            name: "key".into(),
            description: String::new(),
            required: true,
            sensitive: true,
            value: None,
            target: ConfigTarget::Header,
            prefix: None,
        })
        .into_iter()
        .collect();
    FoundEntry::from_checked(CheckedEntry {
        kind: EntryKind::McpServer,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::McpServer(McpServerSpec {
            description: String::new(),
            runtime: McpRuntime::Remote {
                url: format!("https://mcp.example.com/{name}"),
            },
            config,
            tool_preview: Vec::new(),
            unsupported_tools: Vec::new(),
            static_oauth: false,
            oauth_scopes: None,
            sign_in,
            instructions,
        }),
        files: Vec::new(),
    })
}

/// Gives data-team these servers, from the catalog `tools`.
async fn with_servers(app: &Hook, entries: Vec<FoundEntry>) {
    let store: &Store = &app.store;
    let admin = person(store, "admin@example.com", &["eng"]).await;
    let source = SourceName::parse("tools").unwrap();
    let names: Vec<String> = entries.iter().map(|e| e.name.as_str().to_owned()).collect();
    store
        .add_source(
            &app.secret_box,
            NewSource {
                name: source.clone(),
                kind: SourceKind::Catalog,
                url: SourceUrl::parse("https://git.example.com/tools.git", false).unwrap(),
                git_ref: None,
                folder: Folder::default(),
                username: None,
                token: None,
                allow_private_network: false,
            },
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let now = OffsetDateTime::now_utc();
    let report = store
        .record_sync(
            &app.secret_box,
            &source,
            SyncRecord {
                settings_at: None,
                commit: Some("c1".into()),
                started_at: now,
                finished_at: now,
                outcome: SyncOutcome::Ok(SyncFound {
                    entries,
                    refused: Vec::new(),
                    warnings: Vec::new(),
                    vmcps: Vec::new(),
                    environments: Value::Null,
                }),
            },
            now + time::Duration::HOUR,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert!(report.refused.is_empty(), "{:?}", report.refused);
    store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into()],
                models: [MODEL, CLAUDE, GEMINI, FOUNDRY_CLAUDE]
                    .iter()
                    .map(|m| ModelName::parse(m).unwrap())
                    .collect(),
                mcp_servers: names
                    .iter()
                    .map(|name| McpServerUse {
                        server: EntryRef::parse(&format!("{name}@tools")).unwrap(),
                        tools: None,
                        scopes: None,
                    })
                    .collect(),
                ..EnvironmentSpec::new(EnvName::parse("data-team").unwrap())
            },
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
}

/// The person's connection key for the server `target` of data-team.
async fn connection_key(app: &Hook, user: Uuid, target: &str) -> ConnectionKey {
    let id = app
        .store
        .get_environment(&EnvName::parse("data-team").unwrap())
        .await
        .unwrap()
        .id;
    let s = app
        .store
        .env_servers(&[id])
        .await
        .unwrap()
        .remove(&id)
        .unwrap()
        .unwrap()
        .into_iter()
        .find(|s| s.target == target)
        .unwrap();
    ConnectionKey {
        user,
        entry: s.entry_id,
        url: s.url,
        cap: s.cap,
    }
}

async fn connect(app: &Hook, key: &ConnectionKey) {
    app.store
        .save_connection(
            &app.secret_box,
            key,
            NewConnection {
                access: Secret::new("upstream-token"),
                refresh: None,
                expires_at: None,
                scopes: Vec::new(),
                issued_by: None,
            },
            0,
            &AuditContext::system(),
        )
        .await
        .unwrap();
}

/// A server for each way of being listed or not, and alice's connections.
async fn mcp_world(app: &Hook) {
    with_servers(
        app,
        vec![
            remote("open", SignIn::None, false),
            remote("notes", SignIn::Oauth, false),
            remote("keyed", SignIn::Auto, true),
            remote("mail", SignIn::Oauth, false),
            remote("dead", SignIn::Oauth, false),
            remote("recapped", SignIn::Oauth, false),
            remote("moved", SignIn::Oauth, false),
            remote("mystery", SignIn::Auto, false),
            remote("quar", SignIn::None, false),
        ],
    )
    .await;
    for name in ["notes", "keyed", "mystery"] {
        connect(app, &connection_key(app, app.alice, name).await).await;
    }
    let dead = connection_key(app, app.alice, "dead").await;
    connect(app, &dead).await;
    let lock = app.store.lock_connection(&dead).await.unwrap().unwrap();
    lock.needs_sign_in(None).await.unwrap();
    let mut recapped = connection_key(app, app.alice, "recapped").await;
    recapped.cap = effective_cap(Some(&["read".to_owned()]), None);
    connect(app, &recapped).await;
    let mut moved = connection_key(app, app.alice, "moved").await;
    moved.url = "https://mcp.example.com/before".into();
    connect(app, &moved).await;
    let admin = person(&app.store, "admin@example.com", &["eng"]).await;
    let quar = EntryKey {
        source: SourceName::parse("tools").unwrap(),
        kind: EntryKind::McpServer,
        name: EntryName::parse("quar").unwrap(),
    };
    app.store
        .quarantine(
            &quar,
            "reported",
            admin,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
}

/// A token of an MCP client's session, for one environment's endpoint.
async fn mcp_token(app: &Hook, env: &str) -> (String, Uuid) {
    let (token, session) = self::session(app, app.alice).await;
    let aud = format!("{ISSUER}/env/{env}/mcp");
    let token = sekisho_testkit::people::rebound(&app.store, &app.secret_box, &token, &aud).await;
    (token, session)
}

/// Calls the hook for an MCP route as agentgateway does, with `extra`
/// headers. In process: some machines' web shields mangle loopback replies
/// on MCP paths.
async fn mcp(
    app: &Hook,
    method: &str,
    path: &str,
    authorization: Option<&str>,
    extra: &[(&str, &str)],
) -> Reply {
    let mut request = axum::http::Request::builder().method(method).uri(path);
    if let Some(value) = authorization {
        request = request.header(AUTHORIZATION.as_str(), value);
    }
    for (name, value) in extra {
        request = request.header(*name, *value);
    }
    let resp = app
        .routes
        .clone()
        .oneshot(request.body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let body = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    let text = String::from_utf8(body.to_vec()).unwrap();
    Reply {
        status,
        json: serde_json::from_str(&text).unwrap_or(Value::Null),
        text,
        headers,
    }
}

fn header<'a>(reply: &'a Reply, name: &str) -> &'a str {
    reply
        .headers
        .get(name)
        .unwrap_or_else(|| panic!("no {name}: {} {}", reply.status, reply.text))
        .to_str()
        .unwrap()
}

#[tokio::test]
async fn an_mcp_401_is_the_same_whether_or_not_the_environment_exists() {
    let app = hook().await;
    let session = session_token_at(&app.store, &app.secret_box, ISSUER, app.alice, *NOW)
        .await
        .0;
    for authorization in [
        None,
        Some("Basic eDp5"),
        Some("Bearer nonsense"),
        Some(&bearer(&session)),
    ] {
        let known = mcp(&app, "POST", MCP, authorization, &[]).await;
        let unknown = mcp(&app, "POST", "/env/no-such/mcp", authorization, &[]).await;
        assert_eq!(
            (known.status, unknown.status),
            (401, 401),
            "{authorization:?}"
        );
        assert_eq!(known.text, unknown.text);
        let sent = authorization.is_some_and(|a| a.starts_with("Bearer "));
        for (reply, env) in [(&known, "data-team"), (&unknown, "no-such")] {
            let mut want = format!(
                "Bearer resource_metadata=\"{ISSUER}/.well-known/oauth-protected-resource/env/{env}/mcp\""
            );
            if sent {
                want.push_str(", error=\"invalid_token\"");
            }
            assert_eq!(header(reply, "www-authenticate"), want);
        }
    }
    // The model routes' 401 is as it was.
    let r = call(&app, PATH, None).await;
    assert_eq!(r.status, 401);
    assert!(r.headers.get("www-authenticate").is_none());
}

#[tokio::test]
async fn an_mcp_route_takes_its_own_tokens_and_keys_only() {
    let app = hook().await;
    let (token, _) = mcp_token(&app, "data-team").await;
    let ok = mcp(&app, "POST", MCP, Some(&bearer(&token)), &[]).await;
    assert_eq!(ok.status, 200, "{}", ok.text);
    let other = mcp(&app, "POST", "/env/ml-team/mcp", Some(&bearer(&token)), &[]).await;
    assert_eq!(other.status, 401);
    let cli = session_token_at(&app.store, &app.secret_box, ISSUER, app.alice, *NOW)
        .await
        .0;
    for path in [MCP, "/env/ml-team/mcp"] {
        let r = mcp(&app, "POST", path, Some(&bearer(&cli)), &[]).await;
        assert_eq!(r.status, 401, "{path}");
    }
    // A model route refuses the MCP token.
    assert_eq!(call(&app, PATH, Some(&bearer(&token))).await.status, 401);
    let key = bearer(&app.token);
    assert_eq!(mcp(&app, "POST", MCP, Some(&key), &[]).await.status, 200);
    let r = mcp(&app, "POST", "/env/ml-team/mcp", Some(&key), &[]).await;
    assert_eq!(
        (r.status, &r.json["reason"]),
        (403, &Value::from("wrong_environment"))
    );
    for method in ["GET", "DELETE"] {
        assert_eq!(
            mcp(&app, method, MCP, Some(&key), &[]).await.status,
            200,
            "{method}"
        );
    }
    for method in ["PUT", "PATCH", "OPTIONS"] {
        let r = mcp(&app, method, MCP, Some(&key), &[]).await;
        assert_eq!(
            (r.status, &r.json["error"]),
            (404, &Value::from("not_found")),
            "{method}"
        );
        assert_eq!(
            mcp(&app, method, MCP, None, &[]).await.status,
            401,
            "{method}"
        );
    }
    // A2A routes come later.
    for path in [
        "/env/data-team/a2a/triage",
        "/env/data-team/a2a/triage/.well-known/agent-card.json",
    ] {
        assert_eq!(
            mcp(&app, "POST", path, Some(&key), &[]).await.status,
            404,
            "{path}"
        );
    }
}

#[tokio::test]
async fn x_sekisho_mcp_lists_the_servers_the_caller_can_use_now() {
    let app = hook_without_refresh().await;
    // No servers at all: the header is there, and empty.
    let r = mcp(&app, "POST", MCP, Some(&bearer(&app.token)), &[]).await;
    assert_eq!((r.status, header(&r, "x-sekisho-mcp")), (200, ""));
    mcp_world(&app).await;
    app.cache.reload(&app.store).await.unwrap();
    let (session, _) = mcp_token(&app, "data-team").await;
    let r = mcp(&app, "POST", MCP, Some(&bearer(&session)), &[]).await;
    assert_eq!(header(&r, "x-sekisho-mcp"), "keyed,notes,open");
    // A key without personal connections gets only what needs no sign-in.
    let r = mcp(&app, "POST", MCP, Some(&bearer(&app.token)), &[]).await;
    assert_eq!(header(&r, "x-sekisho-mcp"), "open");
    let (_, personal) = app
        .store
        .create_key_with(
            &EnvName::parse("data-team").unwrap(),
            app.alice,
            "agent",
            in_a_month(),
            true,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    app.cache.reload(&app.store).await.unwrap();
    let r = mcp(&app, "POST", MCP, Some(&bearer(&personal)), &[]).await;
    assert_eq!(header(&r, "x-sekisho-mcp"), "keyed,notes,open");
}

#[tokio::test]
async fn an_allowed_mcp_request_names_the_caller_for_the_gateway() {
    let app = hook().await;
    let forged = [
        ("x-sekisho-env", "ml-team"),
        ("x-sekisho-person", "someone"),
        ("x-sekisho-key", "forged"),
        ("x-sekisho-mcp", "everything"),
        ("x-sekisho-subject", "forged"),
    ];
    let key = SubjectKey::new([7; 32]);
    let env = EnvName::parse("data-team").unwrap();

    let (token, session) = mcp_token(&app, "data-team").await;
    let r = mcp(&app, "POST", MCP, Some(&bearer(&token)), &forged).await;
    assert_eq!(header(&r, "x-sekisho-env"), "data-team");
    assert_eq!(header(&r, "x-sekisho-person"), app.alice.to_string());
    assert_eq!(header(&r, "x-sekisho-key"), "none");
    assert_eq!(header(&r, "x-sekisho-mcp"), "");
    assert_eq!(
        subject_token::verify(&key, header(&r, "x-sekisho-subject"), *NOW),
        Some(Subject {
            user: app.alice,
            credential: SubjectCredential::Session(session),
            env: env.clone(),
        })
    );

    let r = mcp(&app, "POST", MCP, Some(&bearer(&app.token)), &forged).await;
    assert_eq!(header(&r, "x-sekisho-key"), app.key.as_str());
    assert_eq!(
        subject_token::verify(&key, header(&r, "x-sekisho-subject"), *NOW),
        Some(Subject {
            user: app.alice,
            credential: SubjectCredential::Key {
                id: app.key.clone(),
                personal_connections: false,
            },
            env,
        })
    );
}

#[tokio::test]
async fn a_foreign_origin_is_refused_before_anything_else() {
    let app = hook().await;
    let key = bearer(&app.token);
    for authorization in [None, Some(key.as_str())] {
        let ok = if authorization.is_some() { 200 } else { 401 };
        let r = mcp(&app, "POST", MCP, authorization, &[("origin", ISSUER)]).await;
        assert_eq!(r.status, ok);
        for bad in [
            &[("origin", "https://evil.example.com")][..],
            &[("origin", "https://sekisho.test:8443")],
            &[("origin", "http://sekisho.test")],
            &[("origin", "https://sekisho.test/")],
            &[("origin", "null")],
            &[("origin", ISSUER), ("origin", ISSUER)],
        ] {
            let known = mcp(&app, "POST", MCP, authorization, bad).await;
            let unknown = mcp(&app, "POST", "/env/no-such/mcp", authorization, bad).await;
            assert_eq!(
                (known.status, &known.json["reason"]),
                (403, &Value::from("bad_origin")),
                "{bad:?}"
            );
            assert_eq!(known.text, unknown.text);
        }
    }
    // Model routes don't look at it.
    let r = mcp(
        &app,
        "POST",
        PATH,
        Some(&key),
        &[
            ("origin", "https://evil.example.com"),
            ("x-sekisho-env", "data-team"),
            ("x-sekisho-model", MODEL),
            (FIELDS_HEADER, ONLY_MODEL),
        ],
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text);
}

#[tokio::test]
async fn a_used_up_budget_does_not_refuse_an_mcp_call() {
    let app = hook().await;
    let env = EnvName::parse("data-team").unwrap();
    budget(&app.store, "team", BudgetScope::Environment(env), "0").await;
    let key = bearer(&app.token);
    assert_eq!(call(&app, PATH, Some(&key)).await.status, 402);
    assert_eq!(mcp(&app, "POST", MCP, Some(&key), &[]).await.status, 200);
}

#[tokio::test]
async fn the_cache_picks_up_connections_and_quarantines() {
    let app = hook().await;
    with_servers(
        &app,
        vec![
            remote("open", SignIn::None, false),
            remote("notes", SignIn::Oauth, false),
        ],
    )
    .await;
    let (token, _) = mcp_token(&app, "data-team").await;
    let token = bearer(&token);
    let listed = async |want: &str| {
        let start = Instant::now();
        loop {
            let r = mcp(&app, "POST", MCP, Some(&token), &[]).await;
            let got = header(&r, "x-sekisho-mcp").to_owned();
            if got == want {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{got:?}, not {want:?}"
            );
            sleep(Duration::from_millis(20)).await;
        }
    };
    listed("open").await;
    let notes = connection_key(&app, app.alice, "notes").await;
    connect(&app, &notes).await;
    listed("notes,open").await;
    let id = app.store.connections(app.alice).await.unwrap()[0].id;
    app.store
        .disconnect(&app.secret_box, app.alice, id, &AuditContext::system())
        .await
        .unwrap();
    listed("open").await;
    let admin = person(&app.store, "admin@example.com", &["eng"]).await;
    let open = EntryKey {
        source: SourceName::parse("tools").unwrap(),
        kind: EntryKind::McpServer,
        name: EntryName::parse("open").unwrap(),
    };
    app.store
        .quarantine(
            &open,
            "reported",
            admin,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    listed("").await;
}

// -------------------------------------------------------- kept instructions

/// An `initialize` request, or another method, as the body of a POST.
fn rpc_body(method: &str) -> String {
    serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": {} }).to_string()
}

async fn mcp_post(app: &Hook, token: &str, body: &str) -> Reply {
    let request = axum::http::Request::builder()
        .method("POST")
        .uri(MCP)
        .header(AUTHORIZATION.as_str(), bearer(token))
        .body(axum::body::Body::from(body.to_owned()))
        .unwrap();
    let resp = app.routes.clone().oneshot(request).await.unwrap();
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    Reply {
        status,
        json: serde_json::from_str(&text).unwrap_or(Value::Null),
        text,
        headers,
    }
}

/// The text of `x-sekisho-instructions`, if the reply has the header.
fn instructions_of(reply: &Reply) -> Option<String> {
    use base64::Engine as _;
    let value = reply.headers.get("x-sekisho-instructions")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value.to_str().unwrap())
        .expect("the header is base64");
    Some(String::from_utf8(bytes).unwrap())
}

fn keeping(name: &str, sign_in: SignIn) -> FoundEntry {
    remote_with(name, sign_in, false, ServerInstructions::Keep)
}

async fn entry_of(app: &Hook, target: &str) -> (Uuid, String) {
    let key = connection_key(app, app.alice, target).await;
    (key.entry, key.url)
}

#[tokio::test]
async fn kept_instructions_come_with_initialize_and_discover_only() {
    let app = hook_without_refresh().await;
    with_servers(
        &app,
        vec![
            keeping("docs", SignIn::None),
            keeping("notes", SignIn::Oauth),
            remote("plain", SignIn::None, false),
        ],
    )
    .await;
    connect(&app, &connection_key(&app, app.alice, "notes").await).await;
    let now = OffsetDateTime::now_utc();
    for (target, text) in [
        ("docs", "Search the docs first."),
        ("notes", "Notes are private."),
        ("plain", "This server's text is dropped."),
    ] {
        let (entry, url) = entry_of(&app, target).await;
        let user = (target == "notes").then_some(app.alice);
        app.store
            .save_instructions(user, entry, &url, text, now)
            .await
            .unwrap();
    }
    app.cache.reload(&app.store).await.unwrap();
    let (session, _) = mcp_token(&app, "data-team").await;

    for method in ["initialize", "server/discover"] {
        let r = mcp_post(&app, &session, &rpc_body(method)).await;
        assert_eq!(r.status, 200, "{method}");
        assert_eq!(
            instructions_of(&r).as_deref(),
            Some("[docs]\nSearch the docs first.\n\n[notes]\nNotes are private."),
            "{method}: the dropped server's text never comes"
        );
    }
    for method in [
        "tools/list",
        "tools/call",
        "notifications/initialized",
        "ping",
    ] {
        let r = mcp_post(&app, &session, &rpc_body(method)).await;
        assert_eq!(r.status, 200, "{method}");
        assert_eq!(instructions_of(&r), None, "{method}");
    }
    // Not a POST with a JSON body, or not JSON-RPC at all.
    for body in ["", "not json", "{\"method\": 7}", "[]"] {
        let r = mcp_post(&app, &session, body).await;
        assert_eq!(r.status, 200);
        assert_eq!(instructions_of(&r), None, "{body}");
    }
    let r = mcp(&app, "GET", MCP, Some(&bearer(&session)), &[]).await;
    assert_eq!(instructions_of(&r), None);
}

#[tokio::test]
async fn another_persons_instructions_and_unlisted_servers_are_never_used() {
    let app = hook_without_refresh().await;
    with_servers(
        &app,
        vec![
            keeping("notes", SignIn::Oauth),
            keeping("open", SignIn::None),
        ],
    )
    .await;
    connect(&app, &connection_key(&app, app.alice, "notes").await).await;
    let bob = person(&app.store, "bob@example.com", &["eng"]).await;
    let now = OffsetDateTime::now_utc();
    let (notes, notes_url) = entry_of(&app, "notes").await;
    let (open, open_url) = entry_of(&app, "open").await;
    // Bob's text for a server alice is connected to, and text at another URL.
    app.store
        .save_instructions(Some(bob), notes, &notes_url, "Bob's notes.", now)
        .await
        .unwrap();
    app.store
        .save_instructions(
            Some(app.alice),
            open,
            "https://mcp.example.com/old",
            "Old.",
            now,
        )
        .await
        .unwrap();
    app.cache.reload(&app.store).await.unwrap();
    let (session, _) = mcp_token(&app, "data-team").await;
    let r = mcp_post(&app, &session, &rpc_body("initialize")).await;
    assert_eq!(instructions_of(&r), None);
    app.store
        .save_instructions(None, open, &open_url, "Shared.", now)
        .await
        .unwrap();
    let r = mcp_post(&app, &session, &rpc_body("initialize")).await;
    assert_eq!(instructions_of(&r).as_deref(), Some("[open]\nShared."));
}

#[tokio::test]
async fn a_key_without_personal_connections_gets_only_what_needs_no_sign_in() {
    let app = hook_without_refresh().await;
    with_servers(
        &app,
        vec![
            keeping("notes", SignIn::Oauth),
            keeping("open", SignIn::None),
        ],
    )
    .await;
    connect(&app, &connection_key(&app, app.alice, "notes").await).await;
    let now = OffsetDateTime::now_utc();
    let (notes, notes_url) = entry_of(&app, "notes").await;
    let (open, open_url) = entry_of(&app, "open").await;
    app.store
        .save_instructions(Some(app.alice), notes, &notes_url, "Notes.", now)
        .await
        .unwrap();
    app.store
        .save_instructions(None, open, &open_url, "Open.", now)
        .await
        .unwrap();
    app.cache.reload(&app.store).await.unwrap();
    let r = mcp_post(&app, &app.token, &rpc_body("initialize")).await;
    assert_eq!(instructions_of(&r).as_deref(), Some("[open]\nOpen."));
}

#[tokio::test]
async fn a_request_body_cut_short_is_not_an_initialize() {
    let app = hook_without_refresh().await;
    with_servers(&app, vec![keeping("open", SignIn::None)]).await;
    let (open, url) = entry_of(&app, "open").await;
    app.store
        .save_instructions(None, open, &url, "Open.", OffsetDateTime::now_utc())
        .await
        .unwrap();
    app.cache.reload(&app.store).await.unwrap();
    let (session, _) = mcp_token(&app, "data-team").await;
    let whole = rpc_body("initialize");
    let r = mcp_post(&app, &session, &whole[..whole.len() - 10]).await;
    assert_eq!(r.status, 200);
    assert_eq!(instructions_of(&r), None);
}

/// Risk 11: a signed-in person who may not use an environment is told the
/// same of one that exists and one that doesn't, on every kind of route, so
/// that the answer tells nobody which environments exist.
#[tokio::test]
async fn a_session_is_told_the_same_of_an_environment_that_does_not_exist() {
    let app = hook().await;
    let carol = person(&app.store, "carol@example.com", &["ops"]).await;
    let (token, _) = session(&app, carol).await;
    let authorization = bearer(&token);

    // A model route: the gateway names the environment in a header.
    let ask = |env: &'static str| {
        let (app, authorization) = (&app, &authorization);
        async move {
            call_route(
                app,
                "POST",
                PATH,
                &[HeaderValue::from_static(env)],
                &[HeaderValue::from_str(authorization).unwrap()],
            )
            .await
        }
    };
    let (known, ghost) = (ask("data-team").await, ask("ghost-team").await);
    assert_eq!(
        (known.status, reason(&known)),
        (403, "no_access"),
        "{}",
        known.text
    );
    assert_eq!(
        (ghost.status, reason(&ghost)),
        (403, "no_access"),
        "{}",
        ghost.text
    );
    assert_eq!(known.text, ghost.text, "a model route");

    // An agent's route and its card.
    for (known, ghost) in [
        ("/env/data-team/a2a/triage", "/env/ghost-team/a2a/triage"),
        (
            "/env/data-team/a2a/triage/.well-known/agent-card.json",
            "/env/ghost-team/a2a/triage/.well-known/agent-card.json",
        ),
    ] {
        let a = mcp(&app, "POST", known, Some(&authorization), &[]).await;
        let b = mcp(&app, "POST", ghost, Some(&authorization), &[]).await;
        assert_eq!(
            (a.status, reason(&a)),
            (403, "no_access"),
            "{known}: {}",
            a.text
        );
        assert_eq!(
            (b.status, reason(&b)),
            (403, "no_access"),
            "{ghost}: {}",
            b.text
        );
        assert_eq!(a.text, b.text, "{known}");
    }

    // An MCP endpoint, with a token made for it.
    let mut answers = Vec::new();
    for env in ["data-team", "ghost-team"] {
        let aud = format!("{ISSUER}/env/{env}/mcp");
        let bound =
            sekisho_testkit::people::rebound(&app.store, &app.secret_box, &token, &aud).await;
        answers.push(
            mcp(
                &app,
                "POST",
                &format!("/env/{env}/mcp"),
                Some(&bearer(&bound)),
                &[],
            )
            .await,
        );
    }
    for r in &answers {
        assert_eq!((r.status, reason(r)), (403, "no_access"), "{}", r.text);
    }
    assert_eq!(answers[0].text, answers[1].text, "an MCP endpoint");
}

// The verified-token cache (plan 5b, D343): a token whose signature was
// checked is not checked again, ES384 costing about a millisecond a check.
// Everything about the session and the person stays live on every request.

#[tokio::test]
async fn a_verified_token_is_not_verified_twice() {
    let app = hook_without_refresh().await;
    let (token, _) = session(&app, app.alice).await;
    let before = app.cache.token_verifications();
    for _ in 0..3 {
        assert_eq!(call(&app, PATH, Some(&bearer(&token))).await.status, 200);
    }
    assert_eq!(app.cache.token_verifications() - before, 1);
    // Another token is verified once too.
    let bob = person(&app.store, "bob@example.com", &["eng"]).await;
    let (other, _) = session(&app, bob).await;
    for _ in 0..2 {
        assert_eq!(call(&app, PATH, Some(&bearer(&other))).await.status, 200);
    }
    assert_eq!(app.cache.token_verifications() - before, 2);
    // A forged token is never remembered: it is checked every time.
    // Its last character is changed to one it isn't.
    let last = if token.ends_with('x') { 'y' } else { 'x' };
    let forged = format!("{}{last}", &token[..token.len() - 1]);
    for _ in 0..2 {
        let r = call(&app, PATH, Some(&bearer(&forged))).await;
        assert_eq!((r.status, reason(&r)), (401, "invalid_token"));
    }
    assert_eq!(app.cache.token_verifications() - before, 4);
}

#[tokio::test]
async fn a_cached_token_is_refused_after_its_session_ends() {
    let app = hook_without_refresh().await;
    let (token, session_id) = session(&app, app.alice).await;
    assert_eq!(call(&app, PATH, Some(&bearer(&token))).await.status, 200);
    let verified = app.cache.token_verifications();
    app.store
        .end_session(
            &session_id,
            "revoked",
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    app.cache.reload(&app.store).await.unwrap();
    let r = call(&app, PATH, Some(&bearer(&token))).await;
    assert_eq!((r.status, reason(&r)), (401, "session_ended"), "{}", r.json);
    // The refusal came from the live session check, not a new verification.
    assert_eq!(app.cache.token_verifications(), verified);

    // The same for a person who is disabled afterwards.
    let bob = person(&app.store, "bob@example.com", &["eng"]).await;
    let (token, _) = session(&app, bob).await;
    assert_eq!(call(&app, PATH, Some(&bearer(&token))).await.status, 200);
    app.store
        .set_disabled(
            &bob,
            true,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    app.cache.reload(&app.store).await.unwrap();
    let r = call(&app, PATH, Some(&bearer(&token))).await;
    assert_eq!((r.status, reason(&r)), (401, "session_ended"), "{}", r.json);
}

#[tokio::test]
async fn a_cached_token_is_dropped_when_its_key_retires() {
    let app = hook_without_refresh().await;
    let (token, _) = session(&app, app.alice).await;
    assert_eq!(call(&app, PATH, Some(&bearer(&token))).await.status, 200);
    assert_eq!(app.cache.remembered_tokens(), 1);
    // The key retired more than 65 minutes ago: no longer published.
    sqlx::query("update signing_keys set retired_at = now() - interval '70 minutes'")
        .execute(app.store.pool())
        .await
        .unwrap();
    app.cache.reload(&app.store).await.unwrap();
    assert_eq!(app.cache.remembered_tokens(), 0);
    let verified = app.cache.token_verifications();
    let r = call(&app, PATH, Some(&bearer(&token))).await;
    assert_eq!((r.status, reason(&r)), (401, "invalid_token"), "{}", r.json);
    // It was verified again, and found to be signed by an unknown key.
    assert_eq!(app.cache.token_verifications(), verified + 1);
    assert_eq!(app.cache.remembered_tokens(), 0);
}

#[tokio::test]
async fn a_cached_token_serves_only_the_audience_it_was_verified_for() {
    let app = hook_without_refresh().await;
    // A token for Sekisho, cached by a model call, is no resource token.
    let (token, _) = session(&app, app.alice).await;
    assert_eq!(call(&app, PATH, Some(&bearer(&token))).await.status, 200);
    let r = mcp(&app, "POST", MCP, Some(&bearer(&token)), &[]).await;
    assert_eq!((r.status, reason(&r)), (401, "invalid_token"), "{}", r.text);
    // And a token for an MCP endpoint, cached by it, is no Sekisho token.
    let (bound, _) = mcp_token(&app, "data-team").await;
    let first = mcp(&app, "POST", MCP, Some(&bearer(&bound)), &[]).await;
    assert_ne!(first.status, 401, "{}", first.text);
    let r = call(&app, PATH, Some(&bearer(&bound))).await;
    assert_eq!((r.status, reason(&r)), (401, "invalid_token"), "{}", r.json);
    // Nor another environment's endpoint's.
    let r = mcp(&app, "POST", "/env/ml-team/mcp", Some(&bearer(&bound)), &[]).await;
    assert_eq!((r.status, reason(&r)), (401, "invalid_token"), "{}", r.text);
}

/// D228: an allowed request's answer says which coding tool made it, for
/// the charges. The client wrote it, so it decides nothing.
#[tokio::test]
async fn an_allowed_request_names_the_coding_tool() {
    let app = hook().await;
    let key = bearer(&app.token);
    let claude = [
        ("x-sekisho-tool", "claude-code"),
        ("user-agent", "claude-cli/2.1.341 (external, cli)"),
        ("x-claude-code-session-id", "s-1"),
    ];
    let model = |extra: &[(&'static str, &'static str)]| {
        let mut all = vec![
            ("x-sekisho-env", "data-team"),
            ("x-sekisho-model", MODEL),
            (FIELDS_HEADER, ONLY_MODEL),
        ];
        all.extend_from_slice(extra);
        all
    };
    // The model and MCP routes answer alike (the A2A routes are in
    // `a2a.rs`).
    for (path, extra) in [(PATH, model(&claude)), (MCP, claude.to_vec())] {
        let r = mcp(&app, "POST", path, Some(&key), &extra).await;
        assert_eq!(r.status, 200, "{path}: {}", r.text);
        assert_eq!(header(&r, "x-sekisho-tool"), "claude-code", "{path}");
        assert_eq!(header(&r, "x-sekisho-tool-version"), "2.1.341", "{path}");
        assert_eq!(header(&r, "x-sekisho-session"), "s-1", "{path}");
    }
    // Nothing said, and a client's own copies of the answer's names say
    // nothing: `unknown`, and neither of the others.
    let forged = [
        ("x-sekisho-tool-version", "9.9"),
        ("x-sekisho-session", "forged"),
    ];
    for extra in [model(&[]), model(&forged)] {
        let r = mcp(&app, "POST", PATH, Some(&key), &extra).await;
        assert_eq!(header(&r, "x-sekisho-tool"), "unknown");
        assert!(r.headers.get("x-sekisho-tool-version").is_none());
        assert!(r.headers.get("x-sekisho-session").is_none());
    }
    // A refusal names none.
    let bad = bearer("sek_nothing_nothing");
    let r = mcp(&app, "POST", PATH, Some(&bad), &model(&claude)).await;
    assert_ne!(r.status, 200);
    assert!(r.headers.get("x-sekisho-tool").is_none());
}

/// D364: the record of a model call takes the User-Agent and the trace ID
/// from this answer, cleaned, never from the client's own headers.
#[tokio::test]
async fn an_allowed_request_gives_the_record_its_user_agent_and_trace() {
    let app = hook().await;
    let key = bearer(&app.token);
    let base = [
        ("x-sekisho-env", "data-team"),
        ("x-sekisho-model", MODEL),
        (FIELDS_HEADER, ONLY_MODEL),
    ];
    let answer = async |extra: &[(&'static str, &'static str)]| {
        let all = [&base[..], extra].concat();
        let r = mcp(&app, "POST", PATH, Some(&key), &all).await;
        assert_eq!(r.status, 200, "{}", r.text);
        let of = |name: &str| r.headers.get(name).map(|v| v.to_str().unwrap().to_owned());
        [
            of("x-sekisho-user-agent"),
            of("x-sekisho-trace"),
            of("x-sekisho-on-behalf-of"),
        ]
    };
    let trace = "0af7651916cd43dd8448eb211c80319c";
    assert_eq!(
        answer(&[
            ("user-agent", "codex_exec/0.145.0\t(x)"),
            (
                "traceparent",
                "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01"
            ),
        ])
        .await,
        [
            Some("codex_exec/0.145.0(x)".into()),
            Some(trace.into()),
            // A person's own key: they act for nobody else.
            None
        ]
    );
    let forged = [
        ("x-sekisho-user-agent", "forged"),
        ("x-sekisho-trace", "forged"),
        ("x-sekisho-on-behalf-of", "forged"),
        ("traceparent", "forged"),
    ];
    assert_eq!(answer(&forged).await, [None, None, None]);
}
