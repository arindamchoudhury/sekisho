mod common;

use std::time::Duration;

use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{CheckedEntry, EntrySpec, McpRuntime, McpServerSpec, SignIn};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};

use sekisho_core::audit::AuditContext;
use sekisho_core::formats::{AzureEndpoint, HostApi, HostApiPath, HostApis, ProviderKind};
use sekisho_core::money::MicroUsd;
use sekisho_core::names::{EnvName, ModelName, ProviderName};
use sekisho_core::pricing::{CacheDefaults, ModelPrices};
use sekisho_gateway::{
    GatewaySnapshot, HookTargets, McpRoute, ModelEntry, PricedModel, ProviderEntry, RenderOptions,
    build_snapshot, render, validate,
};
use sekisho_store::{
    CredentialKind, EnvironmentSpec, FoundEntry, NewModel, NewProvider, NewSource,
    ProviderCredential, ProviderOptions, ProviderUpdate, ServerSignIn, Store, SyncFound,
    SyncOutcome, SyncRecord,
};
use time::OffsetDateTime;
use tokio::time::Instant;

const PUBLIC_URL: &str = "http://127.0.0.1:8080";
const GATEWAY_URL: &str = "http://127.0.0.1:3000";

fn hooks() -> HookTargets {
    HookTargets {
        authz_http: "sekisho:9080".into(),
        grpc: "sekisho:9081".into(),
        services: "sekisho:9082".into(),
        charge_secret: "test-charge-secret".into(),
        exchange_secret: "test-exchange-secret".into(),
    }
}

fn model(name: &str) -> ModelName {
    ModelName::parse(name).unwrap()
}

fn provider(name: &str) -> ProviderName {
    ProviderName::parse(name).unwrap()
}

fn entry(env: &str, model_name: &str, provider_name: &str) -> ModelEntry {
    ModelEntry {
        env: EnvName::parse(env).unwrap(),
        model: model(model_name),
        provider: provider(provider_name),
    }
}

async fn put_env(store: &Store, name: &str, models: &[&str]) {
    store
        .upsert_environment(
            EnvironmentSpec {
                description: String::new(),
                notice: String::new(),
                access_groups: Vec::new(),
                models: models.iter().map(|m| model(m)).collect(),
                owner: None,
                ..EnvironmentSpec::new(EnvName::parse(name).unwrap())
            },
            sekisho_testkit::people::person(store, "admin@example.com", &[]).await,
            &AuditContext::system(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn snapshot_reflects_the_store() {
    let (store, sb) = common::store().await;
    for (name, kind, base_url, key) in [
        ("anthropic", ProviderKind::Anthropic, None, "sk-ant-secret"),
        (
            "mock",
            ProviderKind::OpenAiCompatible,
            Some("http://mock:8000/v1"),
            "mock-secret",
        ),
        // No environment uses it, so the gateway never gets its key.
        (
            "unused",
            ProviderKind::OpenAiCompatible,
            Some("http://unused:8000/v1"),
            "unused-secret",
        ),
    ] {
        store
            .create_provider(
                &sb,
                NewProvider {
                    // `mock` and `unused` don't resolve.
                    allow_private_network: base_url.is_some(),
                    ..NewProvider::keyed(provider(name), kind, base_url.map(String::from), key)
                },
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    for (name, provider_name, prices) in [
        (
            "claude-sonnet-5-5",
            "anthropic",
            Some((3_000_000, 15_000_000)),
        ),
        ("claude-haiku-5-5", "anthropic", None),
        ("mock-model", "mock", Some((3_000_000, 15_000_000))),
        ("unused-model", "mock", Some((1, 2))),
    ] {
        store
            .create_model(
                NewModel {
                    name: model(name),
                    provider: provider(provider_name),
                    input_price: prices.map(|p| MicroUsd(p.0)),
                    output_price: prices.map(|p| MicroUsd(p.1)),
                    cache_read_price: None,
                    cache_write_price: None,
                },
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    put_env(&store, "ml-team", &["claude-sonnet-5-5", "mock-model"]).await;
    put_env(
        &store,
        "data-team",
        &["mock-model", "claude-sonnet-5-5", "claude-haiku-5-5"],
    )
    .await;
    put_env(&store, "empty", &[]).await;

    let snapshot = build_snapshot(&store, &sb, &hooks(), PUBLIC_URL, GATEWAY_URL)
        .await
        .unwrap();
    let want = GatewaySnapshot {
        // Each provider an environment uses, once, sorted by name.
        providers: vec![
            ProviderEntry {
                name: provider("anthropic"),
                kind: ProviderKind::Anthropic,
                base_url: None,
                options: ProviderOptions::None,
                credential: ProviderCredential::Key("sk-ant-secret".into()),
                apis: HostApis::chat_only(),
                catalog_key: None,
            },
            ProviderEntry {
                name: provider("mock"),
                kind: ProviderKind::OpenAiCompatible,
                base_url: Some("http://mock:8000/v1".into()),
                options: ProviderOptions::None,
                credential: ProviderCredential::Key("mock-secret".into()),
                apis: HostApis::chat_only(),
                catalog_key: None,
            },
        ],
        // By environment name, then the environment's own order.
        models: vec![
            entry("data-team", "mock-model", "mock"),
            entry("data-team", "claude-sonnet-5-5", "anthropic"),
            entry("data-team", "claude-haiku-5-5", "anthropic"),
            entry("ml-team", "claude-sonnet-5-5", "anthropic"),
            entry("ml-team", "mock-model", "mock"),
        ],
        // Every priced model, sorted by provider then model; unpriced ones use agentgateway's catalog.
        priced_models: vec![
            PricedModel {
                provider: provider("anthropic"),
                kind: ProviderKind::Anthropic,
                catalog_key: "anthropic".into(),
                cache: CacheDefaults::Anthropic,
                model: model("claude-sonnet-5-5"),
                prices: ModelPrices {
                    input: MicroUsd(3_000_000),
                    output: MicroUsd(15_000_000),
                    cache_read: None,
                    cache_write: None,
                },
            },
            PricedModel {
                provider: provider("mock"),
                kind: ProviderKind::OpenAiCompatible,
                catalog_key: "mock".into(),
                cache: CacheDefaults::InputPrice,
                model: model("mock-model"),
                prices: ModelPrices {
                    input: MicroUsd(3_000_000),
                    output: MicroUsd(15_000_000),
                    cache_read: None,
                    cache_write: None,
                },
            },
            PricedModel {
                provider: provider("mock"),
                kind: ProviderKind::OpenAiCompatible,
                catalog_key: "mock".into(),
                cache: CacheDefaults::InputPrice,
                model: model("unused-model"),
                prices: ModelPrices {
                    input: MicroUsd(1),
                    output: MicroUsd(2),
                    cache_read: None,
                    cache_write: None,
                },
            },
        ],
        mcp: ["data-team", "empty", "ml-team"]
            .map(|env| McpRoute {
                env: EnvName::parse(env).unwrap(),
                servers: Vec::new(),
            })
            .into(),
        a2a: Vec::new(),
        public_url: "http://127.0.0.1:8080".into(),
        gateway_url: "http://127.0.0.1:3000".into(),
        hooks: hooks(),
    };
    assert_eq!(snapshot, want);
    let yaml = render(&snapshot, &RenderOptions::default());
    assert_eq!(validate(&yaml), Ok(()));
    assert!(!yaml.contains("unused-secret"));
}

/// A Bedrock provider carries the stored credential and region, and serves
/// its models beside another provider's in one environment.
#[tokio::test]
async fn a_bedrock_provider_carries_its_credential_and_region() {
    let (store, sb) = common::store().await;
    let aws = ProviderCredential::AwsAccessKeys {
        access_key_id: "AKIAEXAMPLE0000001".into(),
        secret_access_key: "bedrock-secret".into(),
        session_token: Some("bedrock-session".into()),
    };
    store
        .create_provider(
            &sb,
            NewProvider {
                name: provider("bedrock"),
                kind: ProviderKind::Bedrock,
                base_url: None,
                options: ProviderOptions::Bedrock {
                    region: "us-east-1".into(),
                },
                credential: aws.clone(),
                allow_private_network: false,
                apis: None,
                catalog_key: None,
            },
            &AuditContext::system(),
        )
        .await
        .unwrap();
    store
        .create_provider(
            &sb,
            NewProvider::keyed(
                provider("anthropic"),
                ProviderKind::Anthropic,
                None,
                "sk-ant",
            ),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    for (name, provider_name) in [
        ("openai.gpt-oss-120b-1:0", "bedrock"),
        ("openai.gpt-oss-20b-1:0", "bedrock"),
        ("claude-sonnet-5-5", "anthropic"),
    ] {
        store
            .create_model(
                NewModel {
                    name: model(name),
                    provider: provider(provider_name),
                    input_price: Some(MicroUsd(3_000_000)),
                    output_price: Some(MicroUsd(15_000_000)),
                    cache_read_price: None,
                    cache_write_price: None,
                },
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    put_env(
        &store,
        "cloud",
        &[
            "openai.gpt-oss-120b-1:0",
            "claude-sonnet-5-5",
            "openai.gpt-oss-20b-1:0",
        ],
    )
    .await;

    let snapshot = build_snapshot(&store, &sb, &hooks(), PUBLIC_URL, GATEWAY_URL)
        .await
        .unwrap();
    assert_eq!(
        snapshot.providers,
        [
            ProviderEntry {
                name: provider("anthropic"),
                kind: ProviderKind::Anthropic,
                base_url: None,
                options: ProviderOptions::None,
                credential: ProviderCredential::Key("sk-ant".into()),
                apis: HostApis::chat_only(),
                catalog_key: None,
            },
            ProviderEntry {
                name: provider("bedrock"),
                kind: ProviderKind::Bedrock,
                base_url: None,
                options: ProviderOptions::Bedrock {
                    region: "us-east-1".into()
                },
                credential: aws,
                apis: HostApis::chat_only(),
                catalog_key: None,
            },
        ]
    );
    assert_eq!(
        snapshot.models,
        [
            entry("cloud", "openai.gpt-oss-120b-1:0", "bedrock"),
            entry("cloud", "claude-sonnet-5-5", "anthropic"),
            entry("cloud", "openai.gpt-oss-20b-1:0", "bedrock"),
        ]
    );
    let yaml = render(&snapshot, &RenderOptions::default());
    assert_eq!(validate(&yaml), Ok(()));
    assert_eq!(yaml.matches("bedrock-secret").count(), 1, "{yaml}");
    assert!(yaml.contains("bedrock-session"));
}

/// A host's APIs and catalog key reach its provider entry, and the inline
/// catalog files its priced models under that key; a host without one keeps
/// its name.
#[tokio::test]
async fn host_apis_and_catalog_keys_reach_the_snapshot() {
    let (store, sb) = common::store().await;
    let apis = HostApis::new(vec![
        HostApiPath {
            api: HostApi::ChatCompletions,
            path: None,
        },
        HostApiPath {
            api: HostApi::Messages,
            path: Some("/anthropic/v1/messages".into()),
        },
        HostApiPath {
            api: HostApi::Responses,
            path: None,
        },
    ])
    .unwrap();
    for (name, catalog_key, apis) in [
        ("deepseek-host", Some("deepseek"), apis.clone()),
        ("scaleway", None, HostApis::chat_only()),
    ] {
        store
            .create_provider(
                &sb,
                NewProvider {
                    allow_private_network: true,
                    apis: Some(apis),
                    catalog_key: catalog_key.map(Into::into),
                    ..NewProvider::keyed(
                        provider(name),
                        ProviderKind::OpenAiCompatible,
                        Some("http://mock:8000/v1".into()),
                        "k",
                    )
                },
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    for (name, provider_name, prices) in [
        ("deepseek-v4-pro", "deepseek-host", None),
        ("deepseek-priced", "deepseek-host", Some(1)),
        ("qwen3-235b", "scaleway", Some(2)),
    ] {
        store
            .create_model(
                NewModel {
                    name: model(name),
                    provider: provider(provider_name),
                    input_price: prices.map(MicroUsd),
                    output_price: prices.map(MicroUsd),
                    cache_read_price: None,
                    cache_write_price: None,
                },
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    put_env(
        &store,
        "team",
        &["deepseek-v4-pro", "deepseek-priced", "qwen3-235b"],
    )
    .await;

    let snapshot = build_snapshot(&store, &sb, &hooks(), PUBLIC_URL, GATEWAY_URL)
        .await
        .unwrap();
    let hosts: Vec<_> = snapshot
        .providers
        .iter()
        .map(|p| (p.name.as_str(), p.apis.clone(), p.catalog_key.as_deref()))
        .collect();
    assert_eq!(
        hosts,
        [
            ("deepseek-host", apis, Some("deepseek")),
            ("scaleway", HostApis::chat_only(), None),
        ]
    );
    let keys: Vec<(&str, &str)> = snapshot
        .priced_models
        .iter()
        .map(|m| (m.model.as_str(), m.catalog_key.as_str()))
        .collect();
    assert_eq!(
        keys,
        [("deepseek-priced", "deepseek"), ("qwen3-235b", "scaleway")]
    );
    let yaml = render(&snapshot, &RenderOptions::default());
    assert_eq!(validate(&yaml), Ok(()));
    assert!(yaml.contains("providerOverride: deepseek\n"), "{yaml}");
    assert!(yaml.contains("path: /anthropic/v1/messages\n"), "{yaml}");
}

/// A credential is rendered with the base URL and settings it was saved
/// with. Here an update lands while `build_snapshot` waits between its list
/// of providers and its reads of each provider used (held by a lock on
/// `environments`, which it reads in between; not `models`, which
/// `update_provider` reads for the provider's own models): an
/// Azure provider with a key and a base URL off Azure switches to the
/// gateway's cloud identity and drops the base URL. Pairing the new identity
/// with the old URL would send the gateway's Entra token to that host.
#[tokio::test]
async fn a_credential_renders_with_the_settings_saved_with_it() {
    let (store, sb) = common::store().await;
    store
        .create_provider(
            &sb,
            NewProvider {
                base_url: Some("https://203.0.113.10".into()),
                options: ProviderOptions::Azure {
                    endpoint: AzureEndpoint::parse("https://my-resource.openai.azure.com").unwrap(),
                },
                ..NewProvider::keyed(provider("azure"), ProviderKind::Azure, None, "azure-key")
            },
            &AuditContext::system(),
        )
        .await
        .unwrap();
    store
        .create_model(
            NewModel {
                name: model("gpt-deployment"),
                provider: provider("azure"),
                input_price: Some(MicroUsd(3_000_000)),
                output_price: Some(MicroUsd(15_000_000)),
                cache_read_price: None,
                cache_write_price: None,
            },
            &AuditContext::system(),
        )
        .await
        .unwrap();
    put_env(&store, "cloud", &["gpt-deployment"]).await;

    let mut blocker = store.pool().begin().await.unwrap();
    sqlx::query("lock table environments in access exclusive mode")
        .execute(&mut *blocker)
        .await
        .unwrap();
    let build = {
        let (store, sb) = (store.clone(), sb.clone());
        tokio::spawn(
            async move { build_snapshot(&store, &sb, &hooks(), PUBLIC_URL, GATEWAY_URL).await },
        )
    };
    let started = Instant::now();
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "select count(*) from pg_stat_activity \
             where datname = current_database() \
             and wait_event_type = 'Lock' and query ilike '%from environments%'",
        )
        .fetch_one(store.pool())
        .await
        .unwrap();
        if waiting > 0 {
            break; // providers and models are listed; the environments read waits
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "build_snapshot never reached the environments"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    store
        .update_provider(
            &sb,
            &provider("azure"),
            ProviderUpdate {
                credential: Some(ProviderCredential::CloudIdentity),
                base_url: Some(None),
                ..ProviderUpdate::default()
            },
            &AuditContext::system(),
        )
        .await
        .unwrap();
    blocker.rollback().await.unwrap();

    let snapshot = build.await.unwrap().unwrap();
    let azure = &snapshot.providers[0];
    assert_eq!(
        (azure.credential.kind(), azure.base_url.as_deref()),
        (CredentialKind::CloudIdentity, None),
        "{azure:?}"
    );
}

/// Every environment has an MCP route, with or without servers, and its
/// servers as `env_servers` gives them.
#[tokio::test]
async fn every_environment_has_an_mcp_route() {
    let (store, sb) = common::store().await;
    let admin = sekisho_testkit::people::person(&store, "admin@example.com", &[]).await;
    let source = SourceName::parse("tools").unwrap();
    store
        .add_source(
            &sb,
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
    let entry = CheckedEntry {
        kind: EntryKind::McpServer,
        name: EntryName::parse("issues").unwrap(),
        path: "issues.yaml".into(),
        spec: EntrySpec::McpServer(McpServerSpec {
            description: "Issues.".into(),
            runtime: McpRuntime::Remote {
                url: "https://mcp.example.com/issues".into(),
            },
            config: Vec::new(),
            tool_preview: Vec::new(),
            unsupported_tools: Vec::new(),
            static_oauth: false,
            oauth_scopes: None,
            sign_in: SignIn::Oauth,
            instructions: Default::default(),
        }),
        files: Vec::new(),
    };
    let now = OffsetDateTime::now_utc();
    store
        .record_sync(
            &sb,
            &source,
            SyncRecord {
                settings_at: None,
                commit: Some("c1".into()),
                started_at: now,
                finished_at: now,
                outcome: SyncOutcome::Ok(SyncFound {
                    entries: vec![FoundEntry::from_checked(entry)],
                    refused: Vec::new(),
                    warnings: Vec::new(),
                    vmcps: Vec::new(),
                    environments: serde_json::Value::Null,
                }),
            },
            now + Duration::from_secs(3600),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    store
        .upsert_environment(
            EnvironmentSpec {
                mcp_servers: vec![McpServerUse {
                    server: EntryRef::parse("issues@tools").unwrap(),
                    tools: Some(vec!["list".into()]),
                    scopes: None,
                }],
                ..EnvironmentSpec::new(EnvName::parse("with").unwrap())
            },
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    put_env(&store, "without", &[]).await;

    let snapshot = build_snapshot(&store, &sb, &hooks(), PUBLIC_URL, GATEWAY_URL)
        .await
        .unwrap();
    assert_eq!(
        (snapshot.public_url.as_str(), snapshot.gateway_url.as_str()),
        (PUBLIC_URL, GATEWAY_URL)
    );
    let envs: Vec<&str> = snapshot.mcp.iter().map(|r| r.env.as_str()).collect();
    assert_eq!(envs, ["with", "without"]);
    assert_eq!(snapshot.mcp[1].servers, []);
    let [server] = snapshot.mcp[0].servers.as_slice() else {
        panic!("{:?}", snapshot.mcp[0].servers);
    };
    assert_eq!(
        (server.target.as_str(), server.url.as_str(), &server.sign_in),
        (
            "issues",
            "https://mcp.example.com/issues",
            &ServerSignIn::OAuth
        )
    );
    assert_eq!(server.tools, Some(vec!["list".to_owned()]));
}

#[tokio::test]
async fn an_agent_an_environment_lists_gets_its_routes_with_the_card_and_credential() {
    use sekisho_catalog::card::check_card;
    use sekisho_catalog::model::A2aAgentSpec;
    use sekisho_core::secret::Secret;
    use sekisho_store::EntryKey;

    let (store, sb) = common::store().await;
    let admin = sekisho_testkit::people::person(&store, "admin@example.com", &[]).await;
    let source = SourceName::parse("agents").unwrap();
    store
        .add_source(
            &sb,
            NewSource {
                name: source.clone(),
                kind: SourceKind::Catalog,
                url: SourceUrl::parse("https://git.example.com/agents.git", false).unwrap(),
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
    let agent = |name: &str, url: &str, with_card: bool| CheckedEntry {
        kind: EntryKind::A2aAgent,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::A2aAgent(A2aAgentSpec {
            description: format!("The {name} agent."),
            url: url.into(),
            card_url: None,
            card: with_card.then(|| {
                check_card(
                    serde_json::json!({
                        "name": name,
                        "description": "An agent.",
                        "version": "1.0.0",
                        "supportedInterfaces": [
                            {"url": url, "protocolBinding": "JSONRPC", "protocolVersion": "1.0"}
                        ],
                        "capabilities": {},
                        "skills": [],
                    })
                    .to_string()
                    .as_bytes(),
                )
                .unwrap()
            }),
            caller_identity: name == "weather",
        }),
        files: Vec::new(),
    };
    let now = OffsetDateTime::now_utc();
    store
        .record_sync(
            &sb,
            &source,
            SyncRecord {
                settings_at: None,
                commit: Some("c1".into()),
                started_at: now,
                finished_at: now,
                outcome: SyncOutcome::Ok(SyncFound {
                    entries: vec![
                        FoundEntry::from_checked(agent(
                            "weather",
                            "https://agent.example.com/a2a",
                            true,
                        )),
                        // Nothing to serve as a card, so no interface to give.
                        FoundEntry::from_checked(agent(
                            "nocard",
                            "https://nocard.example.com/a2a",
                            false,
                        )),
                    ],
                    refused: Vec::new(),
                    warnings: Vec::new(),
                    vmcps: Vec::new(),
                    environments: serde_json::Value::Null,
                }),
            },
            now + Duration::from_secs(3600),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let weather = EntryKey {
        kind: EntryKind::A2aAgent,
        source: source.clone(),
        name: EntryName::parse("weather").unwrap(),
    };
    store
        .set_agent_credential(
            &sb,
            &weather,
            "x-agent-key",
            &Secret::new("s3cr3t-value"),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    store
        .upsert_environment(
            EnvironmentSpec {
                a2a_agents: vec![
                    EntryRef::parse("weather@agents").unwrap(),
                    EntryRef::parse("nocard@agents").unwrap(),
                ],
                ..EnvironmentSpec::new(EnvName::parse("with").unwrap())
            },
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    put_env(&store, "without", &[]).await;

    let snapshot = build_snapshot(&store, &sb, &hooks(), PUBLIC_URL, GATEWAY_URL)
        .await
        .unwrap();
    // Only an environment with a callable agent has routes.
    let [route] = snapshot.a2a.as_slice() else {
        panic!("{:?}", snapshot.a2a);
    };
    assert_eq!(route.env.as_str(), "with");
    let [agent] = route.agents.as_slice() else {
        panic!("{:?}", route.agents);
    };
    assert_eq!(agent.target, "weather");
    assert_eq!(agent.url, "https://agent.example.com/a2a");
    let credential = agent.credential.as_ref().unwrap();
    assert_eq!(credential.header, "x-agent-key");
    assert_eq!(credential.value.expose(), "s3cr3t-value");
    // The card is the one Sekisho serves: its interface is the route.
    let card = agent.card.as_ref().unwrap().to_string();
    assert!(
        card.contains("http://127.0.0.1:3000/env/with/a2a/weather"),
        "{card}"
    );
    assert!(!card.contains("agent.example.com"), "{card}");

    let yaml = render(&snapshot, &RenderOptions::default());
    assert_eq!(validate(&yaml), Ok(()), "{yaml}");
    assert!(yaml.contains("a2a.with.weather.card"));
    assert!(!yaml.contains("a2a.with.nocard"));
}
