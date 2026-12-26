//! Keys narrower than their environment (D337, D338): what a key may list,
//! what is refused, how `null` and an empty list differ, and what a rotation
//! keeps.

mod common;

use std::collections::HashMap;

use common::log::Log;
use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{
    A2aAgentSpec, CheckedEntry, EntrySpec, McpRuntime, McpServerSpec, ServerInstructions, SignIn,
    ToolkitServer, ToolkitSpec,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::audit::AuditContext;
use sekisho_core::formats::ProviderKind;
use sekisho_core::key_limits::MAX_TOOLS_HEADER;
use sekisho_core::names::{AgentName, EnvName, GroupName, ModelName, ProviderName};
use sekisho_core::secret_box::SecretBox;
use sekisho_store::{
    Agent, EntryKey, EnvKey, EnvironmentSpec, FieldError, FoundEntry, LimitEntry, LimitTools,
    LimitsSpec, LimitsView, NewModel, NewProvider, NewSource, StoreError, SyncFound, SyncOutcome,
    SyncRecord,
};
use sekisho_testkit::TestStore;
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

const GPT5: &str = "gpt-5";
const GPT4O: &str = "gpt-4o";

fn env() -> EnvName {
    EnvName::parse("team").unwrap()
}

fn entry(kind: EntryKind, source: &str, name: &str) -> EntryKey {
    EntryKey {
        kind,
        source: SourceName::parse(source).unwrap(),
        name: EntryName::parse(name).unwrap(),
    }
}

fn server(name: &str) -> EntryKey {
    entry(EntryKind::McpServer, "tools", name)
}

fn agent(name: &str) -> EntryKey {
    entry(EntryKind::A2aAgent, "tools", name)
}

fn models(names: &[&str]) -> Option<Vec<ModelName>> {
    Some(names.iter().map(|m| ModelName::parse(m).unwrap()).collect())
}

fn tools(entry: EntryKey, names: &[&str]) -> (EntryKey, Vec<String>) {
    (entry, names.iter().map(|n| (*n).to_owned()).collect())
}

fn mcp_entry(name: &str) -> FoundEntry {
    FoundEntry::from_checked(CheckedEntry {
        kind: EntryKind::McpServer,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::McpServer(McpServerSpec {
            description: String::new(),
            runtime: McpRuntime::Remote {
                url: format!("https://mcp.example.com/{name}"),
            },
            config: Vec::new(),
            tool_preview: Vec::new(),
            unsupported_tools: Vec::new(),
            static_oauth: false,
            oauth_scopes: None,
            sign_in: SignIn::None,
            instructions: ServerInstructions::Drop,
        }),
        files: Vec::new(),
    })
}

fn a2a_entry(name: &str) -> FoundEntry {
    let url = format!("https://{name}.example.com/a2a");
    let card = json!({
        "name": "Agent", "description": "An agent.", "version": "1.0.0",
        "supportedInterfaces": [
            {"url": url, "protocolBinding": "JSONRPC", "protocolVersion": "1.0"}
        ],
        "capabilities": {"streaming": true}, "skills": []
    });
    FoundEntry::from_checked(CheckedEntry {
        kind: EntryKind::A2aAgent,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::A2aAgent(A2aAgentSpec {
            description: String::new(),
            url: url.clone(),
            card_url: Some(format!("{url}/.well-known/agent-card.json")),
            card: Some(sekisho_catalog::card::check_card(card.to_string().as_bytes()).unwrap()),
            caller_identity: false,
        }),
        files: Vec::new(),
    })
}

/// What the `tools` source holds; `delta` too when `delta`.
fn tool_entries(delta: bool) -> Vec<FoundEntry> {
    let mut entries = vec![mcp_entry("alpha"), mcp_entry("beta"), mcp_entry("gamma")];
    if delta {
        entries.push(mcp_entry("delta"));
    }
    entries.extend([a2a_entry("weather"), a2a_entry("stray")]);
    entries
}

/// The toolkit `kit` of the source `kits`, with these servers of `tools`.
fn kit(servers: &[&str]) -> FoundEntry {
    FoundEntry::from_checked(CheckedEntry {
        kind: EntryKind::Toolkit,
        name: EntryName::parse("kit").unwrap(),
        path: "kit.yaml".into(),
        spec: EntrySpec::Toolkit(ToolkitSpec {
            description: String::new(),
            mcp_servers: servers
                .iter()
                .map(|s| ToolkitServer {
                    server: EntryRef::parse(&format!("{s}@tools")).unwrap(),
                    tools: None,
                })
                .collect(),
            a2a_agents: Vec::new(),
            skills: Vec::new(),
            plugins: Vec::new(),
            prompts: Vec::new(),
            instructions: Vec::new(),
        }),
        files: Vec::new(),
    })
}

struct World {
    store: TestStore,
    sb: SecretBox,
    ada: Uuid,
    admin: Uuid,
    /// `report-bot`, which uses `team` through the group `bots`.
    bot: Agent,
}

/// `team` lists both models, servers `alpha`, `beta` and `gamma` (which lets
/// `read` and `list` through) and the agent `weather`. The catalog has also
/// `delta` and the agent `stray`, which `team` doesn't list.
async fn world() -> World {
    let (store, sb) = common::store().await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let admin = common::admin(&store).await;
    store
        .create_provider(
            &sb,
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
    for model in [GPT5, GPT4O, "unlisted"] {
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
                    entries: tool_entries(true),
                    refused: Vec::new(),
                    warnings: Vec::new(),
                    vmcps: Vec::new(),
                    environments: Value::Null,
                }),
            },
            now + Duration::HOUR,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let bot = store
        .create_agent(
            &AgentName::parse("report-bot").unwrap(),
            "",
            ada,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let bots = GroupName::parse("bots").unwrap();
    store
        .create_group(&bots, &AuditContext::system())
        .await
        .unwrap();
    store
        .add_member(&bots, &bot.id, &AuditContext::system())
        .await
        .unwrap();
    let w = World {
        store,
        sb,
        ada,
        admin,
        bot,
    };
    w.list(&["alpha", "beta", "gamma"], &["weather"]).await;
    w
}

impl World {
    /// `team` lists these servers (gamma with its own tool list) and agents.
    async fn list(&self, servers: &[&str], agents: &[&str]) {
        self.store
            .upsert_environment(
                self.spec(servers, agents, true),
                self.admin,
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }

    /// The spec of `team`; `gamma` keeps its own tool list when
    /// `gamma_tools`.
    fn spec(&self, servers: &[&str], agents: &[&str], gamma_tools: bool) -> EnvironmentSpec {
        EnvironmentSpec {
            access_groups: vec!["github/eng".into(), "bots".into()],
            models: models(&[GPT5, GPT4O]).unwrap(),
            mcp_servers: servers
                .iter()
                .map(|name| McpServerUse {
                    server: EntryRef::parse(&format!("{name}@tools")).unwrap(),
                    tools: (*name == "gamma" && gamma_tools)
                        .then(|| vec!["read".to_owned(), "list".to_owned()]),
                    scopes: None,
                })
                .collect(),
            a2a_agents: agents
                .iter()
                .map(|a| EntryRef::parse(&format!("{a}@tools")).unwrap())
                .collect(),
            ..EnvironmentSpec::new(env())
        }
    }

    async fn make(&self, name: &str, limits: &LimitsSpec) -> Result<EnvKey, StoreError> {
        self.store
            .create_key_limited(
                &env(),
                self.ada,
                name,
                tomorrow(),
                false,
                limits,
                &AuditContext::system(),
            )
            .await
            .map(|(key, _)| key)
    }

    /// The catalog's ID for the entry.
    async fn id_of(&self, key: &EntryKey) -> Uuid {
        sqlx::query_scalar(
            "select e.id from catalog_entries e join catalog_sources s on s.id = e.source_id \
             where e.kind = $1 and s.name = $2 and e.name = $3",
        )
        .bind(key.kind.as_str())
        .bind(key.source.as_str())
        .bind(key.name.as_str())
        .fetch_one(self.store.pool())
        .await
        .unwrap()
    }

    /// Adds the source `kits`.
    async fn add_kits(&self) {
        self.store
            .add_source(
                &self.sb,
                NewSource {
                    name: SourceName::parse("kits").unwrap(),
                    kind: SourceKind::Catalog,
                    url: SourceUrl::parse("https://git.example.com/kits.git", false).unwrap(),
                    git_ref: None,
                    folder: Folder::default(),
                    username: None,
                    token: None,
                    allow_private_network: false,
                },
                self.admin,
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }

    /// Records a sync of `source`: the source's first is applied at once,
    /// any later one waits for [`World::apply`].
    async fn sync(&self, source: &str, commit: &str, entries: Vec<FoundEntry>) {
        let now = OffsetDateTime::now_utc();
        self.store
            .record_sync(
                &self.sb,
                &SourceName::parse(source).unwrap(),
                SyncRecord {
                    settings_at: None,
                    commit: Some(commit.into()),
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
                now + Duration::HOUR,
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }

    async fn apply(&self, source: &str) -> sekisho_store::Applied {
        self.store
            .apply_source(
                &SourceName::parse(source).unwrap(),
                OffsetDateTime::now_utc(),
                &AuditContext::system(),
            )
            .await
            .unwrap()
    }

    async fn view(&self, key: &EnvKey) -> LimitsView {
        self.store
            .limits_views(std::slice::from_ref(key))
            .await
            .unwrap()
            .remove(0)
    }
}

fn tomorrow() -> Option<OffsetDateTime> {
    Some(OffsetDateTime::now_utc() + Duration::days(1))
}

fn fields(err: StoreError) -> Vec<String> {
    match err {
        StoreError::Validation(f) => f
            .into_iter()
            .map(|FieldError { field, .. }| field)
            .collect(),
        other => panic!("expected Validation, got {other:?}"),
    }
}

// ---- stored and read back ----

#[tokio::test]
async fn limits_are_stored_and_read_back_by_id() {
    let w = world().await;
    let limits = LimitsSpec {
        models: models(&[GPT4O]),
        entries: Some(vec![server("alpha"), agent("weather"), server("gamma")]),
        tools: Some(vec![
            tools(server("gamma"), &["write", "read"]),
            tools(server("alpha"), &[]),
        ]),
    };
    let made = w.make("limited", &limits).await.unwrap();
    let alpha = w.id_of(&server("alpha")).await;
    let weather = w.id_of(&agent("weather")).await;
    let gamma = w.id_of(&server("gamma")).await;

    assert_eq!(made.limits.models, models(&[GPT4O]));
    assert_eq!(made.limits.entries, Some(vec![alpha, weather, gamma]));
    let want: HashMap<Uuid, Vec<String>> = [
        (gamma, vec!["read".to_owned(), "write".to_owned()]),
        (alpha, Vec::new()),
    ]
    .into_iter()
    .collect();
    assert_eq!(made.limits.tools, Some(want));

    // Every way of reading a key sees them.
    let (found, _) = w.store.find_key(&made.id).await.unwrap().unwrap();
    assert_eq!(found.limits, made.limits);
    let listed = w.store.list_keys(&env()).await.unwrap();
    assert_eq!(listed[0].limits, made.limits);
    let mine = w.store.list_user_keys(&w.ada).await.unwrap();
    assert_eq!(mine[0].limits, made.limits);
    let snapshot = w
        .store
        .auth_snapshot(OffsetDateTime::now_utc())
        .await
        .unwrap();
    assert_eq!(snapshot.keys[0].0.limits, made.limits);
}

#[tokio::test]
async fn null_and_an_empty_list_are_stored_apart() {
    let w = world().await;
    let none = w.make("none", &LimitsSpec::default()).await.unwrap();
    assert!(none.limits.is_unlimited());
    assert_eq!(none.limits.models, None);
    assert_eq!(none.limits.entries, None);
    assert_eq!(none.limits.tools, None);

    let no_models = w
        .make(
            "no-models",
            &LimitsSpec {
                models: Some(Vec::new()),
                ..LimitsSpec::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(no_models.limits.models, Some(Vec::new()));
    let no_entries = w
        .make(
            "no-entries",
            &LimitsSpec {
                entries: Some(Vec::new()),
                ..LimitsSpec::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(no_entries.limits.entries, Some(Vec::new()));
    // A listed server with no tools reaches none of them; it isn't "all".
    let no_tools = w
        .make(
            "no-tools",
            &LimitsSpec {
                tools: Some(vec![tools(server("alpha"), &[])]),
                ..LimitsSpec::default()
            },
        )
        .await
        .unwrap();
    let alpha = w.id_of(&server("alpha")).await;
    assert_eq!(
        no_tools.limits.tools,
        Some([(alpha, Vec::new())].into_iter().collect())
    );
    // And what is read back from the database is the same.
    for key in w.store.list_keys(&env()).await.unwrap() {
        let before = [&none, &no_models, &no_entries, &no_tools]
            .into_iter()
            .find(|k| k.id == key.id)
            .unwrap();
        assert_eq!(key.limits, before.limits, "{}", key.name);
    }
    // Tool limits on no server at all are no tool limits.
    let empty = w
        .make(
            "empty-tools",
            &LimitsSpec {
                tools: Some(Vec::new()),
                ..LimitsSpec::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(empty.limits.tools, None);
}

#[tokio::test]
async fn repeated_names_are_kept_once() {
    let w = world().await;
    let made = w
        .make(
            "twice",
            &LimitsSpec {
                models: models(&[GPT5, GPT5]),
                entries: Some(vec![server("beta"), server("beta")]),
                tools: Some(vec![
                    tools(server("beta"), &["a", "b", "a"]),
                    tools(server("beta"), &["c"]),
                ]),
            },
        )
        .await
        .unwrap();
    assert_eq!(made.limits.models, models(&[GPT5]));
    assert_eq!(made.limits.entries.as_ref().unwrap().len(), 1);
    let beta = w.id_of(&server("beta")).await;
    assert_eq!(
        made.limits.tools.unwrap()[&beta],
        ["a".to_owned(), "b".to_owned(), "c".to_owned()]
    );
}

// ---- refused ----

#[tokio::test]
async fn a_model_the_environment_doesnt_list_is_refused() {
    let w = world().await;
    let refused = |models: Option<Vec<ModelName>>| LimitsSpec {
        models,
        ..LimitsSpec::default()
    };
    // A model Sekisho has but `team` doesn't, one nobody has, and the second
    // of three.
    for (list, want) in [
        (models(&["unlisted"]), vec!["limits.models[0]"]),
        (models(&["nobody"]), vec!["limits.models[0]"]),
        (
            models(&[GPT5, "nobody", GPT4O, "unlisted"]),
            vec!["limits.models[1]", "limits.models[3]"],
        ),
    ] {
        let err = w.make("bad", &refused(list)).await.unwrap_err();
        assert_eq!(fields(err), want);
    }
    assert!(w.store.list_keys(&env()).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_entry_the_environment_doesnt_list_is_refused() {
    let w = world().await;
    let skill = entry(EntryKind::Skill, "tools", "alpha");
    for (entries, want) in [
        // In the catalog and not in `team`.
        (vec![server("delta")], vec!["limits.entries[0]"]),
        (vec![agent("stray")], vec!["limits.entries[0]"]),
        // Nowhere.
        (vec![server("nobody")], vec!["limits.entries[0]"]),
        // Not a kind a key can list.
        (vec![skill], vec!["limits.entries[0]"]),
        // The right name, the wrong kind.
        (
            vec![server("weather"), agent("alpha")],
            vec!["limits.entries[0]", "limits.entries[1]"],
        ),
        (
            vec![server("alpha"), server("delta")],
            vec!["limits.entries[1]"],
        ),
    ] {
        let err = w
            .make(
                "bad",
                &LimitsSpec {
                    entries: Some(entries),
                    ..LimitsSpec::default()
                },
            )
            .await
            .unwrap_err();
        assert_eq!(fields(err), want);
    }
    // A quarantined entry isn't listed either.
    w.store
        .quarantine(
            &server("beta"),
            "reported",
            w.admin,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let err = w
        .make(
            "bad",
            &LimitsSpec {
                entries: Some(vec![server("beta")]),
                ..LimitsSpec::default()
            },
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["limits.entries[0]"]);
}

#[tokio::test]
async fn tools_are_for_servers_the_key_can_reach_and_names_must_be_safe() {
    let w = world().await;
    let make = |entries: Option<Vec<EntryKey>>, tools: Vec<(EntryKey, Vec<String>)>| {
        let w = &w;
        async move {
            let limits = LimitsSpec {
                entries,
                tools: Some(tools),
                ..LimitsSpec::default()
            };
            w.make(&format!("k-{}", Uuid::new_v4().simple()), &limits)
                .await
        }
    };
    // An agent has no tools.
    let err = make(None, vec![tools(agent("weather"), &["read"])])
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["limits.tools[a2a-agents/tools/weather]"]);
    // A server the environment doesn't list.
    let err = make(None, vec![tools(server("delta"), &["read"])])
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["limits.tools[mcp-servers/tools/delta]"]);
    // A server the key's own list leaves out would never be reached.
    let err = make(
        Some(vec![server("beta")]),
        vec![tools(server("alpha"), &["read"])],
    )
    .await
    .unwrap_err();
    assert_eq!(fields(err), ["limits.tools[mcp-servers/tools/alpha]"]);
    // Names outside the safe set: a comma and a slash are what the header
    // is written with.
    let long = "n".repeat(129);
    let err = make(
        None,
        vec![tools(
            server("alpha"),
            &[
                "fine",
                "a,b",
                "x/y",
                "",
                "has space",
                "new\nline",
                &long,
                "é",
            ],
        )],
    )
    .await
    .unwrap_err();
    assert_eq!(
        fields(err),
        [
            "limits.tools[mcp-servers/tools/alpha].tools[1]",
            "limits.tools[mcp-servers/tools/alpha].tools[2]",
            "limits.tools[mcp-servers/tools/alpha].tools[3]",
            "limits.tools[mcp-servers/tools/alpha].tools[4]",
            "limits.tools[mcp-servers/tools/alpha].tools[5]",
            "limits.tools[mcp-servers/tools/alpha].tools[6]",
            "limits.tools[mcp-servers/tools/alpha].tools[7]",
        ]
    );
    // The edge of the safe set is fine.
    let longest = "n".repeat(128);
    let ok = make(
        None,
        vec![tools(server("alpha"), &[&longest, "a.b-c_D9", "9"])],
    )
    .await
    .unwrap();
    assert_eq!(ok.limits.tools.unwrap().len(), 1);
    // A tool the environment's own list leaves out is accepted: the two
    // lists intersect, and the environment's may change.
    let ok = make(None, vec![tools(server("gamma"), &["write"])])
        .await
        .unwrap();
    assert!(ok.limits.tools.is_some());
}

#[tokio::test]
async fn limits_the_environment_cannot_meet_never_make_a_key() {
    let w = world().await;
    let _ = w
        .make(
            "bad",
            &LimitsSpec {
                models: models(&["nobody"]),
                ..LimitsSpec::default()
            },
        )
        .await
        .unwrap_err();
    // Nothing was written: the key, and its tool rows, are not there.
    assert!(w.store.list_keys(&env()).await.unwrap().is_empty());
    let rows: i64 = sqlx::query_scalar("select count(*) from env_key_tools")
        .fetch_one(w.store.pool())
        .await
        .unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn the_header_a_key_could_make_is_capped_at_64_kib() {
    let w = world().await;
    let (log, _guard) = Log::capture();
    // Tokens of `alpha/` and a 120-character name and a comma: 127 bytes
    // each, and a comma at the start.
    let names = |n: usize| -> Vec<String> {
        (0..n)
            .map(|i| format!("{i:04}{}", "t".repeat(116)))
            .collect()
    };
    let limits = |n: usize| LimitsSpec {
        entries: Some(vec![server("alpha")]),
        tools: Some(vec![(server("alpha"), names(n))]),
        ..LimitsSpec::default()
    };
    assert_eq!(1 + 516 * 127, 65_533);
    const { assert!(65_533 <= MAX_TOOLS_HEADER && 1 + 517 * 127 > MAX_TOOLS_HEADER) };
    w.make("just-under", &limits(516)).await.unwrap();
    let err = w.make("just-over", &limits(517)).await.unwrap_err();
    assert!(matches!(
        &err,
        StoreError::Validation(fields) if fields[0].code == Some("key_limits")
    ));
    assert_eq!(fields(err), ["limits.tools"]);
    // Refused, never cut: no key was made, and the log says so.
    let keys = w.store.list_keys(&env()).await.unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].name, "just-under");
    let events = log.of("key_limits.refused");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["environment"], "team");
    assert_eq!(events[0]["limit"], "65536");
    // Whoever the key was for isn't told by the event what it listed.
    assert!(events[0].values().all(|v| !v.contains("0001tttt")));
}

#[tokio::test]
async fn the_cap_counts_every_server_a_key_that_lists_none_could_reach() {
    let w = world().await;
    // With no server list the key reaches every server of `team`, so the
    // other servers' `beta/*,gamma/*,` count too.
    let n = 515;
    let limits = LimitsSpec {
        tools: Some(vec![(
            server("alpha"),
            (0..n)
                .map(|i| format!("{i:04}{}", "t".repeat(116)))
                .collect(),
        )]),
        ..LimitsSpec::default()
    };
    // 1 + 515 * 127 + len("beta/*,") + len("gamma/*,") = 65,421: under.
    w.make("under", &limits).await.unwrap();
    let mut more = limits.clone();
    more.tools.as_mut().unwrap()[0]
        .1
        .extend((n..n + 2).map(|i| format!("{i:04}{}", "t".repeat(116))));
    // 1 + 517 * 127 + 15 = 65,675: over.
    let err = w.make("over", &more).await.unwrap_err();
    assert_eq!(fields(err), ["limits.tools"]);
}

// ---- an environment edit never takes a live key past the cap ----

/// A key that names tools of `alpha` and no servers: 515 names of 120
/// characters and one of 105, which make 65,533 bytes with `beta` and
/// `gamma` listed. A server more (`delta/*,`, 8 bytes) is past the cap.
fn near_the_cap() -> LimitsSpec {
    let mut names: Vec<String> = (0..515)
        .map(|i| format!("{i:04}{}", "t".repeat(116)))
        .collect();
    names.push("u".repeat(105));
    LimitsSpec {
        tools: Some(vec![(server("alpha"), names)]),
        ..LimitsSpec::default()
    }
}

/// The environment is as it was: `team` lists these servers.
async fn lists_servers(w: &World, want: &[&str]) {
    let env = w.store.get_environment(&env()).await.unwrap();
    let got: Vec<String> = env
        .spec
        .mcp_servers
        .iter()
        .map(|s| s.server.to_string())
        .collect();
    let want: Vec<String> = want.iter().map(|s| format!("{s}@tools")).collect();
    assert_eq!(got, want);
}

fn refusal_of(err: StoreError) -> FieldError {
    match err {
        StoreError::Validation(mut f) if f.len() == 1 => f.remove(0),
        other => panic!("expected one field error, got {other:?}"),
    }
}

#[tokio::test]
async fn a_save_that_adds_a_server_past_a_keys_cap_is_refused() {
    let w = world().await;
    let (log, _guard) = Log::capture();
    w.make("near", &near_the_cap()).await.unwrap();
    // A key that names one server isn't touched by `delta`.
    let narrow = LimitsSpec {
        entries: Some(vec![server("alpha")]),
        ..LimitsSpec::default()
    };
    w.make("narrow", &narrow).await.unwrap();

    let more = w.spec(&["alpha", "beta", "gamma", "delta"], &["weather"], true);
    let refused = refusal_of(
        w.store
            .upsert_environment(more.clone(), w.admin, &AuditContext::system())
            .await
            .unwrap_err(),
    );
    assert_eq!(refused.field, "mcp_servers");
    // The server records the refusal by this (D359).
    assert_eq!(refused.code, Some("key_limits"));
    assert!(
        refused.message.contains("64 KiB") && refused.message.contains("1 key of team"),
        "{}",
        refused.message
    );
    // Refused whole: the environment is as it was, and the log says so.
    lists_servers(&w, &["alpha", "beta", "gamma"]).await;
    let events = log.of("key_limits.refused");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["environment"], "team");
    assert_eq!(events[0]["keys"], "1");
    assert_eq!(events[0]["limit"], "65536");

    // The same through a check (Git mode's proposals) and Git mode's apply.
    let checked = w.store.check_environment(more.clone(), w.admin).await;
    assert!(
        matches!(checked, Err(StoreError::Validation(_))),
        "{checked:?}"
    );
    let git = w
        .store
        .apply_git_environment(more.clone(), "team.yaml", w.admin, &AuditContext::system())
        .await;
    assert!(matches!(git, Err(StoreError::Validation(_))), "{git:?}");
    lists_servers(&w, &["alpha", "beta", "gamma"]).await;

    // Once the key is revoked the edit goes through.
    let near = w
        .store
        .list_keys(&env())
        .await
        .unwrap()
        .into_iter()
        .find(|k| k.name == "near")
        .unwrap();
    w.store
        .revoke_key(&near.id, &AuditContext::system())
        .await
        .unwrap();
    w.store
        .upsert_environment(more, w.admin, &AuditContext::system())
        .await
        .unwrap();
    lists_servers(&w, &["alpha", "beta", "gamma", "delta"]).await;
}

#[tokio::test]
async fn a_save_that_drops_a_tool_list_past_a_keys_cap_is_refused() {
    let w = world().await;
    // `gamma` lets `read` and `list` through, so a key that names 520 long
    // tools of it reaches none of them but `read`: far under the cap now.
    let mut names: Vec<String> = (0..520)
        .map(|i| format!("{i:04}{}", "t".repeat(116)))
        .collect();
    names.push("read".to_owned());
    let limits = LimitsSpec {
        entries: Some(vec![server("gamma")]),
        tools: Some(vec![(server("gamma"), names)]),
        ..LimitsSpec::default()
    };
    w.make("many", &limits).await.unwrap();

    // Without the environment's list all 521 get through: past 64 KiB.
    let freed = w.spec(&["alpha", "beta", "gamma"], &["weather"], false);
    let refused = refusal_of(
        w.store
            .upsert_environment(freed.clone(), w.admin, &AuditContext::system())
            .await
            .unwrap_err(),
    );
    assert_eq!(refused.field, "mcp_servers");
    // The server records the refusal by this (D359).
    assert_eq!(refused.code, Some("key_limits"));
    assert!(
        refused.message.contains("1 key of team"),
        "{}",
        refused.message
    );
    // The list stays: `gamma` still lets through two tools.
    let env = w.store.get_environment(&env()).await.unwrap();
    let gamma = &env.spec.mcp_servers[2];
    assert_eq!(gamma.tools.as_deref().map(<[String]>::len), Some(2));
}

#[tokio::test]
async fn a_toolkit_version_that_takes_a_key_past_its_cap_keeps_the_last() {
    let w = world().await;
    let (log, _guard) = Log::capture();
    w.add_kits().await;
    w.sync("kits", "k1", vec![kit(&["alpha"])]).await;
    let mut spec = w.spec(&["alpha", "beta", "gamma"], &["weather"], true);
    spec.toolkits = vec![EntryRef::parse("kit@kits").unwrap()];
    w.store
        .upsert_environment(spec, w.admin, &AuditContext::system())
        .await
        .unwrap();
    w.make("near", &near_the_cap()).await.unwrap();

    // A version that brings `delta` would take the key past the cap.
    w.sync("kits", "k2", vec![kit(&["alpha", "delta"])]).await;
    let done = w.apply("kits").await;
    assert!(done.updated.is_empty(), "{:?}", done.updated);
    assert_eq!(done.refused.len(), 1);
    assert!(
        done.refused[0].reason.contains("64 KiB")
            && done.refused[0].reason.contains("1 key of team")
            && done.refused[0].reason.contains("last version stays"),
        "{}",
        done.refused[0].reason
    );
    let entry = w
        .store
        .get_entry(&entry(EntryKind::Toolkit, "kits", "kit"))
        .await
        .unwrap();
    assert_ne!(entry.applied.unwrap().id, entry.pending.unwrap().id);
    assert_eq!(log.of("key_limits.refused").len(), 1);
}

#[tokio::test]
async fn a_server_that_returns_past_a_keys_cap_stays_away() {
    let w = world().await;
    // `delta` is listed, then leaves the source, then the key is made.
    w.list(&["alpha", "beta", "gamma", "delta"], &["weather"])
        .await;
    w.sync("tools", "c2", tool_entries(false)).await;
    w.apply("tools").await;
    w.make("near", &near_the_cap()).await.unwrap();

    // It comes back: the apply refuses it, and it stays removed.
    w.sync("tools", "c3", tool_entries(true)).await;
    let done = w.apply("tools").await;
    assert!(done.updated.is_empty(), "{:?}", done.updated);
    assert_eq!(done.refused.len(), 1, "{:?}", done.refused);
    assert!(done.refused[0].reason.contains("1 key of team"));
    let entry = w.store.get_entry(&server("delta")).await.unwrap();
    assert!(entry.removed_at.is_some());
}

#[tokio::test]
async fn a_server_whose_quarantine_is_lifted_past_a_keys_cap_stays_quarantined() {
    let w = world().await;
    w.list(&["alpha", "beta", "gamma", "delta"], &["weather"])
        .await;
    let now = OffsetDateTime::now_utc();
    w.store
        .quarantine(
            &server("delta"),
            "looks odd",
            w.admin,
            now,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.make("near", &near_the_cap()).await.unwrap();

    let err = w
        .store
        .lift_quarantine(&server("delta"), w.admin, now, &AuditContext::system())
        .await
        .unwrap_err();
    let refused = refusal_of(err);
    assert_eq!(refused.field, "quarantine");
    assert!(refused.message.contains("1 key of team"));
    let entry = w.store.get_entry(&server("delta")).await.unwrap();
    assert!(entry.quarantine.is_some());
}

// ---- agents' keys and rotation ----

fn expires() -> OffsetDateTime {
    OffsetDateTime::now_utc() + Duration::days(30)
}

#[tokio::test]
async fn an_agents_key_takes_limits_too() {
    let w = world().await;
    let limits = LimitsSpec {
        models: models(&[GPT5]),
        entries: Some(vec![server("beta")]),
        tools: Some(vec![tools(server("beta"), &["read"])]),
    };
    let (key, _) = w
        .store
        .create_agent_key_limited(
            &w.bot.name,
            &env(),
            w.ada,
            "nightly",
            expires(),
            &limits,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let beta = w.id_of(&server("beta")).await;
    assert_eq!(key.limits.models, models(&[GPT5]));
    assert_eq!(key.limits.entries, Some(vec![beta]));
    assert_eq!(key.creator, Some(w.ada));
    // The same checks as a person's key.
    let err = w
        .store
        .create_agent_key_limited(
            &w.bot.name,
            &env(),
            w.ada,
            "bad",
            expires(),
            &LimitsSpec {
                entries: Some(vec![server("delta")]),
                ..LimitsSpec::default()
            },
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["limits.entries[0]"]);
    // The unlimited call is as it was.
    let (open, _) = w
        .store
        .create_agent_key(
            &w.bot.name,
            &env(),
            w.ada,
            "open",
            expires(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert!(open.limits.is_unlimited());
}

#[tokio::test]
async fn rotate_copies_the_limits() {
    let w = world().await;
    let limits = LimitsSpec {
        models: models(&[GPT4O]),
        entries: Some(vec![server("alpha"), agent("weather")]),
        tools: Some(vec![tools(server("alpha"), &["read", "write"])]),
    };
    let (old, _) = w
        .store
        .create_agent_key_limited(
            &w.bot.name,
            &env(),
            w.ada,
            "nightly",
            expires(),
            &limits,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (new, _) = w
        .store
        .rotate_agent_key(
            &old.id,
            w.ada,
            "nightly-2",
            expires(),
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_ne!(new.id, old.id);
    assert_eq!(new.limits, old.limits);
    // Read back, and the old key keeps its own (the overlap).
    let (found, _) = w.store.find_key(&new.id).await.unwrap().unwrap();
    assert_eq!(found.limits, old.limits);
    let (still, _) = w.store.find_key(&old.id).await.unwrap().unwrap();
    assert_eq!(still.limits, old.limits);
    // An empty list stays empty, and no limit stays none.
    let (empty, _) = w
        .store
        .create_agent_key_limited(
            &w.bot.name,
            &env(),
            w.ada,
            "empty",
            expires(),
            &LimitsSpec {
                models: Some(Vec::new()),
                entries: None,
                tools: Some(vec![tools(server("beta"), &[])]),
            },
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (rotated, _) = w
        .store
        .rotate_agent_key(
            &empty.id,
            w.ada,
            "empty-2",
            expires(),
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(rotated.limits, empty.limits);
    assert_eq!(rotated.limits.models, Some(Vec::new()));
    let (open, _) = w
        .store
        .create_agent_key(
            &w.bot.name,
            &env(),
            w.ada,
            "open",
            expires(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (open2, _) = w
        .store
        .rotate_agent_key(
            &open.id,
            w.ada,
            "open-2",
            expires(),
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert!(open2.limits.is_unlimited());
    // Revoking a key takes its tool rows only with the key, never another's.
    let rows: i64 = sqlx::query_scalar("select count(*) from env_key_tools where key_id = $1")
        .bind(new.id.as_str())
        .fetch_one(w.store.pool())
        .await
        .unwrap();
    assert_eq!(rows, 2);
}

// ---- as the API shows them ----

#[tokio::test]
async fn the_api_shows_entries_by_path_and_marks_removed_ones() {
    let w = world().await;
    let limits = LimitsSpec {
        models: models(&[GPT5]),
        entries: Some(vec![server("alpha"), server("beta"), agent("weather")]),
        tools: Some(vec![tools(server("alpha"), &["write", "read"])]),
    };
    let key = w.make("shown", &limits).await.unwrap();
    let entry = |path: &str, removed: bool| LimitEntry {
        entry: path.to_owned(),
        removed,
    };
    assert_eq!(
        w.view(&key).await,
        LimitsView {
            models: Some(vec![GPT5.to_owned()]),
            entries: Some(vec![
                entry("mcp-servers/tools/alpha", false),
                entry("mcp-servers/tools/beta", false),
                entry("a2a-agents/tools/weather", false),
            ]),
            tools: Some(vec![LimitTools {
                entry: "mcp-servers/tools/alpha".into(),
                tools: vec!["read".into(), "write".into()],
                removed: false,
            }]),
        }
    );

    // An unlimited key shows no limits, not empty ones.
    let open = w.make("open", &LimitsSpec::default()).await.unwrap();
    assert_eq!(w.view(&open).await, LimitsView::default());

    // The environment stops listing alpha and weather: they are marked, the
    // key keeps them in its list, and beta is as it was.
    w.list(&["beta", "gamma"], &[]).await;
    assert_eq!(
        w.view(&key).await,
        LimitsView {
            models: Some(vec![GPT5.to_owned()]),
            entries: Some(vec![
                entry("mcp-servers/tools/alpha", true),
                entry("mcp-servers/tools/beta", false),
                entry("a2a-agents/tools/weather", true),
            ]),
            tools: Some(vec![LimitTools {
                entry: "mcp-servers/tools/alpha".into(),
                tools: vec!["read".into(), "write".into()],
                removed: true,
            }]),
        }
    );
    // Back in the environment, the same key reaches them again.
    w.list(&["alpha", "beta", "gamma"], &["weather"]).await;
    let view = w.view(&key).await;
    assert!(view.entries.unwrap().iter().all(|e| !e.removed));

    // Views come in the keys' order, one each.
    let views = w
        .store
        .limits_views(&[open.clone(), key.clone()])
        .await
        .unwrap();
    assert_eq!(views[0], LimitsView::default());
    assert!(views[1].models.is_some());
}

#[tokio::test]
async fn an_entry_the_catalog_no_longer_has_is_shown_by_its_id() {
    let w = world().await;
    let key = w
        .make(
            "gone",
            &LimitsSpec {
                entries: Some(vec![server("beta")]),
                ..LimitsSpec::default()
            },
        )
        .await
        .unwrap();
    let ghost = Uuid::new_v4();
    sqlx::query("update env_keys set entries = entries || $2 where id = $1")
        .bind(key.id.as_str())
        .bind(vec![ghost])
        .execute(w.store.pool())
        .await
        .unwrap();
    let (key, _) = w.store.find_key(&key.id).await.unwrap().unwrap();
    let view = w.view(&key).await;
    let shown = view.entries.unwrap();
    assert_eq!(shown.len(), 2);
    assert_eq!(
        shown[1],
        LimitEntry {
            entry: ghost.to_string(),
            removed: true
        }
    );
}
