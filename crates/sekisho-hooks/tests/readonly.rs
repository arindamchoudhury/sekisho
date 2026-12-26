//! Agents start read-only (D339, D340) at the hooks: what the `extAuthz`
//! answer says an agent's key reaches on the MCP and A2A routes, and that
//! people are never affected.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex, Once};

use axum::http::{HeaderMap, Request};
use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{
    A2aAgentSpec, CheckedEntry, EntrySpec, McpRuntime, McpServerSpec, ServerInstructions, SignIn,
    ToolkitServer, ToolkitSpec,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::agents::{AgentLevel, Subject};
use sekisho_core::audit::AuditContext;
use sekisho_core::formats::ProviderKind;
use sekisho_core::key_limits::tools_header;
use sekisho_core::names::{AgentName, EnvName, GroupName, ModelName, ProviderName};
use sekisho_core::secret_box::SecretBox;
use sekisho_core::subject_token::SubjectKey;
use sekisho_hooks::a2a::CallerSigner;
use sekisho_hooks::authz::{A2aAuthz, HooksState, McpAuthz, router};
use sekisho_hooks::cache::AuthCache;
use sekisho_hooks::mcp_guard::Caller;
use sekisho_store::{
    Agent, Decided, EntryKey, EnvironmentSpec, FoundEntry, LimitsSpec, NewModel, NewProvider,
    NewSource, SyncFound, SyncOutcome, SyncRecord, ToolDef,
};
use sekisho_testkit::TestStore;
use sekisho_testkit::people::{person, rebound, session_token};
use serde_json::{Value, json};
use time::OffsetDateTime;
use tower::ServiceExt;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};
use uuid::Uuid;

const ISSUER: &str = "https://sekisho.test";
const MCP: &str = "/env/team/mcp";
const CARD: &str = "/env/team/a2a/weather/.well-known/agent-card.json";
const GPT5: &str = "gpt-5";

// ---- the log lines of the current thread that name an action ----

type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
struct Log {
    lines: Arc<Mutex<Vec<Fields>>>,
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
    static SINK: RefCell<Option<Log>> = const { RefCell::new(None) };
}

struct Router;

impl Subscriber for Router {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.fields().field("action").is_some()
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        SINK.with(|sink| {
            if let Some(log) = sink.borrow().as_ref() {
                let mut fields = Fields::new();
                event.record(&mut Collect(&mut fields));
                log.lines.lock().unwrap().push(fields);
            }
        });
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

struct Capture;

impl Drop for Capture {
    fn drop(&mut self) {
        SINK.with(|sink| *sink.borrow_mut() = None);
    }
}

impl Log {
    fn capture() -> (Self, Capture) {
        static INSTALL: Once = Once::new();
        INSTALL.call_once(|| {
            let _ = tracing::subscriber::set_global_default(Router);
        });
        let log = Self::default();
        SINK.with(|sink| *sink.borrow_mut() = Some(log.clone()));
        (log, Capture)
    }

    fn of(&self, action: &str) -> Vec<Fields> {
        self.lines
            .lock()
            .unwrap()
            .iter()
            .filter(|f| f.get("action").is_some_and(|a| a == action))
            .cloned()
            .collect()
    }
}

// ---- the world ----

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

fn mcp_entry(name: &str, sign_in: SignIn) -> FoundEntry {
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
            sign_in,
            instructions: ServerInstructions::Drop,
        }),
        files: Vec::new(),
    })
}

fn a2a_entry(name: &str, version: &str) -> FoundEntry {
    let url = format!("https://{name}.example.com/a2a");
    let card = json!({
        "name": "Agent", "description": "An agent.", "version": version,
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

/// A tool as a server lists it.
fn tool(name: &str, read_only: bool, version: u32) -> ToolDef {
    ToolDef::from_json(&json!({
        "name": name,
        "description": format!("{name} v{version}"),
        "inputSchema": {"type": "object"},
        "annotations": {"readOnlyHint": read_only},
    }))
    .unwrap()
}

struct World {
    store: TestStore,
    secret_box: SecretBox,
    cache: Arc<AuthCache>,
    routes: axum::Router,
    /// Where refusals are written.
    records: sekisho_store::audit::AuditWriter,
    ada: Uuid,
    admin: Uuid,
    /// Owns the entries.
    owen: Uuid,
    bot: Agent,
    /// The agent's key.
    bot_key: String,
}

struct Reply {
    status: u16,
    json: Value,
    text: String,
    headers: HeaderMap,
}

async fn add_source(w: &World, source: &str, entries: Vec<FoundEntry>) {
    let name = SourceName::parse(source).unwrap();
    w.store
        .add_source(
            &w.secret_box,
            NewSource {
                name: name.clone(),
                kind: SourceKind::Catalog,
                url: SourceUrl::parse(&format!("https://git.example.com/{source}.git"), false)
                    .unwrap(),
                git_ref: None,
                folder: Folder::default(),
                username: None,
                token: None,
                allow_private_network: false,
            },
            w.admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    sync(w, source, "c1", entries).await;
}

async fn sync(w: &World, source: &str, commit: &str, entries: Vec<FoundEntry>) {
    let now = OffsetDateTime::now_utc();
    w.store
        .record_sync(
            &w.secret_box,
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
            now + time::Duration::HOUR,
            &AuditContext::system(),
        )
        .await
        .unwrap();
}

impl World {
    /// `team` lists these servers, toolkits and agents.
    async fn list(&self, servers: &[&str], toolkits: &[&str], agents: &[&str]) {
        self.store
            .upsert_environment(
                EnvironmentSpec {
                    access_groups: vec!["github/eng".into(), "bots".into()],
                    models: vec![ModelName::parse(GPT5).unwrap()],
                    mcp_servers: servers
                        .iter()
                        .map(|name| McpServerUse {
                            server: EntryRef::parse(name).unwrap(),
                            tools: None,
                            scopes: None,
                        })
                        .collect(),
                    toolkits: toolkits
                        .iter()
                        .map(|t| EntryRef::parse(t).unwrap())
                        .collect(),
                    a2a_agents: agents.iter().map(|a| EntryRef::parse(a).unwrap()).collect(),
                    ..EnvironmentSpec::new(env())
                },
                self.admin,
                &AuditContext::system(),
            )
            .await
            .unwrap();
        self.cache.reload(&self.store).await.unwrap();
    }

    async fn reload(&self) {
        self.cache.reload(&self.store).await.unwrap();
    }

    async fn entry_id(&self, key: &EntryKey) -> Uuid {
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

    /// The server's last probe: these tools, at its URL.
    async fn probed(&self, name: &str, tools: &[ToolDef]) {
        let id = self.entry_id(&server(name)).await;
        self.store
            .record_probe(
                id,
                &format!("https://mcp.example.com/{name}"),
                tools,
                OffsetDateTime::now_utc(),
                &AuditContext::system(),
            )
            .await
            .unwrap();
        self.reload().await;
    }

    /// The owner approves a grant that the bot asked for.
    async fn grant(&self, name: &str, tool: &str) {
        let key = server(name);
        self.store
            .request_grants(
                &self.bot.name,
                &key,
                &[tool.to_owned()],
                self.ada,
                now(),
                &AuditContext::system(),
            )
            .await
            .unwrap();
        let done = self
            .store
            .approve_grant(
                &self.bot.name,
                &key,
                tool,
                self.owen,
                false,
                now(),
                &AuditContext::system(),
            )
            .await
            .unwrap();
        assert!(matches!(done, Decided::Done(_)));
        self.reload().await;
    }

    async fn request(&self, method: &str, path: &str, token: &str, body: Vec<u8>) -> Reply {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {token}"))
            .body(axum::body::Body::from(body))
            .unwrap();
        let resp = self.routes.clone().oneshot(request).await.unwrap();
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

    async fn mcp(&self, token: &str) -> Reply {
        self.request("POST", MCP, token, Vec::new()).await
    }

    /// A key of ada's, a person's, with these limits.
    async fn person_key(&self, limits: LimitsSpec) -> String {
        let (_, token) = self
            .store
            .create_key_limited(
                &env(),
                self.ada,
                &format!("k-{}", Uuid::new_v4().simple()),
                Some(OffsetDateTime::now_utc() + time::Duration::days(1)),
                false,
                &limits,
                &AuditContext::system(),
            )
            .await
            .unwrap();
        self.reload().await;
        token
    }

    /// A key of the bot's, with these limits.
    async fn bot_key_limited(&self, limits: LimitsSpec) -> String {
        let (_, token) = self
            .store
            .create_agent_key_limited(
                &self.bot.name,
                &env(),
                self.ada,
                &format!("k-{}", Uuid::new_v4().simple()),
                OffsetDateTime::now_utc() + time::Duration::days(1),
                &limits,
                &AuditContext::system(),
            )
            .await
            .unwrap();
        self.reload().await;
        token
    }

    async fn session(&self) -> String {
        let (cli, _) = session_token(&self.store, &self.secret_box, ISSUER, self.ada).await;
        rebound(
            &self.store,
            &self.secret_box,
            &cli,
            &format!("{ISSUER}/env/team/mcp"),
        )
        .await
    }
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn header<'a>(reply: &'a Reply, name: &str) -> &'a str {
    reply
        .headers
        .get(name)
        .unwrap_or_else(|| panic!("no {name}: {} {}", reply.status, reply.text))
        .to_str()
        .unwrap()
}

/// The servers and the tools the answer names.
fn answer(reply: &Reply) -> (&str, &str) {
    assert_eq!(reply.status, 200, "{}", reply.text);
    (
        header(reply, "x-sekisho-mcp"),
        header(reply, "x-sekisho-mcp-tools"),
    )
}

/// `team` lists servers `alpha`, `beta` and `gamma`, and `signin`, which
/// needs a sign-in, and agents `weather` and `news`. Nothing was probed.
async fn world() -> World {
    let (store, secret_box) = sekisho_testkit::store().await;
    let ada = person(&store, "ada@example.com", &["eng"]).await;
    let admin = person(&store, "admin@example.com", &["eng"]).await;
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
    store
        .create_model(
            NewModel {
                name: ModelName::parse(GPT5).unwrap(),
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
    let name = AgentName::parse("report-bot").unwrap();
    let bot = store
        .create_agent(&name, "", admin, &AuditContext::system())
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
    store
        .grant_access(
            &name,
            AgentLevel::Run,
            &Subject::User(ada),
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let cache = AuthCache::load(&store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    let records = sekisho_store::audit::AuditWriter::start(store.clone(), 1_000).0;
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
        audit: records.clone(),
        trusted_proxies: Vec::new().into(),
    });
    let mut w = World {
        store,
        secret_box,
        cache,
        routes,
        records,
        ada,
        admin,
        owen,
        bot,
        bot_key: String::new(),
    };
    add_source(
        &w,
        "tools",
        vec![
            mcp_entry("alpha", SignIn::None),
            mcp_entry("beta", SignIn::None),
            mcp_entry("gamma", SignIn::None),
            mcp_entry("signin", SignIn::Oauth),
            a2a_entry("weather", "1.0.0"),
            a2a_entry("news", "1.0.0"),
        ],
    )
    .await;
    for key in [
        server("alpha"),
        server("beta"),
        server("gamma"),
        server("signin"),
        entry(EntryKind::A2aAgent, "tools", "weather"),
        entry(EntryKind::A2aAgent, "tools", "news"),
    ] {
        w.store
            .set_entry_owner(&key, owen, &AuditContext::system())
            .await
            .unwrap();
    }
    w.list(
        &["alpha@tools", "beta@tools", "gamma@tools", "signin@tools"],
        &[],
        &["weather@tools", "news@tools"],
    )
    .await;
    let (_, token) = w
        .store
        .create_agent_key(
            &w.bot.name,
            &env(),
            ada,
            "nightly",
            now() + time::Duration::days(30),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.bot_key = token;
    w.reload().await;
    w
}

#[tokio::test]
async fn an_agent_key_reaches_only_read_only_tools_and_fresh_grants() {
    let w = world().await;
    w.probed(
        "alpha",
        &[
            tool("read", true, 1),
            tool("write", false, 1),
            tool("drop", false, 1),
        ],
    )
    .await;
    let reply = w.mcp(&w.bot_key).await;
    assert_eq!(answer(&reply), ("alpha", ",alpha/read,"));

    // Asking changes nothing; the owner's approval does, for that tool.
    w.store
        .request_grants(
            &w.bot.name,
            &server("alpha"),
            &["write".to_owned()],
            w.ada,
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(answer(&w.mcp(&w.bot_key).await).1, ",alpha/read,");
    w.grant("alpha", "write").await;
    assert_eq!(
        answer(&w.mcp(&w.bot_key).await),
        ("alpha", ",alpha/read,alpha/write,")
    );
    // The definition changes: the grant is stale and the tool leaves the
    // header, until the owner approves it again.
    w.probed(
        "alpha",
        &[
            tool("read", true, 1),
            tool("write", false, 2),
            tool("drop", false, 1),
        ],
    )
    .await;
    assert_eq!(answer(&w.mcp(&w.bot_key).await).1, ",alpha/read,");
    w.grant("alpha", "write").await;
    assert_eq!(
        answer(&w.mcp(&w.bot_key).await).1,
        ",alpha/read,alpha/write,"
    );
    // A tool that is gone leaves it too.
    w.probed("alpha", &[tool("read", true, 1)]).await;
    assert_eq!(answer(&w.mcp(&w.bot_key).await).1, ",alpha/read,");
}

#[tokio::test]
async fn a_server_never_probed_or_needing_a_sign_in_reaches_nothing_for_an_agent_and_all_for_a_person()
 {
    let w = world().await;
    let person_key = w.person_key(LimitsSpec::default()).await;
    let session = w.session().await;
    // Nothing probed: an agent reaches no server and no tool.
    let reply = w.mcp(&w.bot_key).await;
    assert_eq!(answer(&reply), ("", ",,"));
    // A probe of one server gives it its read-only tools, and no more.
    w.probed("alpha", &[tool("read", true, 1)]).await;
    assert_eq!(answer(&w.mcp(&w.bot_key).await), ("alpha", ",alpha/read,"));
    // A server that needs a sign-in has none, whatever was stored for it.
    let signin = w.entry_id(&server("signin")).await;
    w.store
        .record_probe(
            signin,
            "https://mcp.example.com/signin",
            &[tool("peek", true, 1)],
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(answer(&w.mcp(&w.bot_key).await), ("alpha", ",alpha/read,"));
    // A person's key and a session are told every tool of every server they
    // can use: the default is not theirs.
    for token in [person_key, session] {
        let reply = w.mcp(&token).await;
        assert_eq!(header(&reply, "x-sekisho-mcp-tools"), ",*,");
        assert!(header(&reply, "x-sekisho-mcp").contains("alpha,beta,gamma"));
    }
}

#[tokio::test]
async fn a_probe_at_another_url_gives_an_agent_nothing() {
    let w = world().await;
    let alpha = w.entry_id(&server("alpha")).await;
    w.store
        .record_probe(
            alpha,
            "https://elsewhere.example.com/alpha",
            &[tool("read", true, 1)],
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(answer(&w.mcp(&w.bot_key).await), ("", ",,"));
}

#[tokio::test]
async fn a_toolkit_member_added_later_is_not_read_only_until_probed() {
    let w = world().await;
    add_source(&w, "kits", vec![kit(&["alpha"])]).await;
    w.list(&[], &["kit@kits"], &[]).await;
    w.probed("alpha", &[tool("read", true, 1)]).await;
    assert_eq!(answer(&w.mcp(&w.bot_key).await), ("alpha", ",alpha/read,"));
    // The toolkit gets `beta` in its next version.
    sync(&w, "kits", "c2", vec![kit(&["alpha", "beta"])]).await;
    w.store
        .apply_source(
            &SourceName::parse("kits").unwrap(),
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.reload().await;
    let person = w.person_key(LimitsSpec::default()).await;
    assert_eq!(
        answer(&w.mcp(&person).await),
        ("alpha,beta", ",*,"),
        "a person reaches it at once"
    );
    // An agent doesn't, until a probe has seen what it says of its tools.
    assert_eq!(answer(&w.mcp(&w.bot_key).await), ("alpha", ",alpha/read,"));
    w.probed("beta", &[tool("peek", true, 1)]).await;
    assert_eq!(
        answer(&w.mcp(&w.bot_key).await),
        ("alpha,beta", ",alpha/read,beta/peek,")
    );
}

#[tokio::test]
async fn a_key_of_an_agent_can_only_narrow_what_the_agent_reaches() {
    let w = world().await;
    w.probed("alpha", &[tool("read", true, 1), tool("write", false, 1)])
        .await;
    w.probed("beta", &[tool("peek", true, 1)]).await;
    w.grant("alpha", "write").await;
    let alpha = server("alpha");
    // Naming `write` and `drop` gets `write` only: `drop` was never granted.
    let narrow = w
        .bot_key_limited(LimitsSpec {
            entries: Some(vec![alpha.clone()]),
            tools: Some(vec![(alpha, vec!["write".to_owned(), "drop".to_owned()])]),
            ..LimitsSpec::default()
        })
        .await;
    assert_eq!(answer(&w.mcp(&narrow).await), ("alpha", ",alpha/write,"));
    // The same key with no list is no wider than the agent.
    let servers_only = w
        .bot_key_limited(LimitsSpec {
            entries: Some(vec![server("beta")]),
            ..LimitsSpec::default()
        })
        .await;
    assert_eq!(answer(&w.mcp(&servers_only).await), ("beta", ",beta/peek,"));
}

#[tokio::test]
async fn an_agent_whose_tool_list_would_pass_64_kib_is_refused_never_cut() {
    let (log, _guard) = Log::capture();
    let w = world().await;
    let names: Vec<ToolDef> = (0..700)
        .map(|i| tool(&format!("{i:04}{}", "t".repeat(116)), true, 1))
        .collect();
    w.probed("alpha", &names).await;
    let reply = w.mcp(&w.bot_key).await;
    assert_eq!(
        (reply.status, &reply.json["reason"]),
        (403, &Value::from("agent_tools_too_many")),
        "{}",
        reply.text
    );

    // It blames the agent's tools, not limits the key does not have.
    let message = reply.json["message"].as_str().unwrap();
    assert!(
        message.contains("64 KiB")
            && message.contains("allowed tools")
            && !message.contains("key's limits make"),
        "{}",
        reply.text
    );
    let refused = log.of("key_limits.refused");
    assert_eq!(refused.len(), 1);
    assert!(
        refused[0]["message"].contains("allowed tools")
            && !refused[0]["message"].contains("key's limits make"),
        "{:?}",
        refused[0]
    );
    assert!(reply.headers.get("x-sekisho-mcp-tools").is_none());
    // A person is not affected by it.
    let person = w.person_key(LimitsSpec::default()).await;
    assert_eq!(header(&w.mcp(&person).await, "x-sekisho-mcp-tools"), ",*,");

    w.records.flush().await;
    let rows = sekisho_testkit::audit::rows_but_changes(w.store.pool()).await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    let row = &rows[0];
    assert_eq!(
        (row.event.as_str(), row.reason.as_deref()),
        ("access.refused", Some("agent_tools_too_many"))
    );
    assert_eq!(row.actor_kind, "agent");
    assert_eq!(row.actor_id, Some(w.bot.id));
    assert_eq!(row.credential_kind.as_deref(), Some("key"));
    assert_eq!(row.credential_id.as_deref(), w.bot_key.split('_').nth(1));
    assert!(!row.text.contains(w.bot_key.splitn(3, '_').nth(2).unwrap()));
}

#[tokio::test]
async fn an_agent_calls_another_agent_only_with_a_fresh_grant_and_otherwise_gets_the_answer_for_one_that_isnt_there()
 {
    let w = world().await;
    let weather = entry(EntryKind::A2aAgent, "tools", "weather");
    let nobody = w
        .request(
            "GET",
            "/env/team/a2a/nobody/.well-known/agent-card.json",
            &w.bot_key,
            Vec::new(),
        )
        .await;
    let denied = w.request("GET", CARD, &w.bot_key, Vec::new()).await;
    assert_eq!(denied.status, 404);
    assert_eq!(denied.json, nobody.json);
    // A person is not asked for a grant.
    let person = w.person_key(LimitsSpec::default()).await;
    assert_eq!(
        w.request("GET", CARD, &person, Vec::new()).await.status,
        200
    );

    w.store
        .request_grants(
            &w.bot.name,
            &weather,
            &["*".to_owned()],
            w.ada,
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(
        w.request("GET", CARD, &w.bot_key, Vec::new()).await.status,
        404
    );
    w.store
        .approve_grant(
            &w.bot.name,
            &weather,
            "*",
            w.owen,
            false,
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(
        w.request("GET", CARD, &w.bot_key, Vec::new()).await.status,
        200
    );
    // `news` was never granted.
    let news = w
        .request(
            "GET",
            "/env/team/a2a/news/.well-known/agent-card.json",
            &w.bot_key,
            Vec::new(),
        )
        .await;
    assert_eq!(news.status, 404);
    assert_eq!(news.json, nobody.json);

    // A new revision of the entry makes the approval stale.
    sync(
        &w,
        "tools",
        "c2",
        vec![
            mcp_entry("alpha", SignIn::None),
            mcp_entry("beta", SignIn::None),
            mcp_entry("gamma", SignIn::None),
            mcp_entry("signin", SignIn::Oauth),
            a2a_entry("weather", "2.0.0"),
            a2a_entry("news", "1.0.0"),
        ],
    )
    .await;
    w.store
        .apply_source(
            &SourceName::parse("tools").unwrap(),
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(
        w.request("GET", CARD, &w.bot_key, Vec::new()).await.status,
        404
    );
}

#[tokio::test]
async fn a_person_is_never_affected_by_the_default() {
    // The default is the agent principal's, not whoever made the key.
    let w = world().await;
    w.probed("alpha", &[tool("read", true, 1), tool("write", false, 1)])
        .await;
    let person = w.person_key(LimitsSpec::default()).await;
    assert_eq!(header(&w.mcp(&person).await, "x-sekisho-mcp-tools"), ",*,");
    assert_eq!(answer(&w.mcp(&w.bot_key).await).1, ",alpha/read,");
    let _ = w.admin;
}

#[tokio::test]
async fn a_user_the_cache_does_not_know_is_treated_as_an_agent_with_no_grants() {
    let w = world().await;
    w.probed("alpha", &[tool("read", true, 1)]).await;
    let stranger = Uuid::new_v4();
    // The tools: never everything (`,*,`); an unknown user is treated as an
    // agent with no grant, so it gets what such an agent gets and no more.
    let reach = w.cache.mcp_reach(None, &env(), stranger, false);
    assert!(!reach.unlimited, "{reach:?}");
    let bots = w.cache.mcp_reach(None, &env(), w.bot.id, false);
    assert_eq!(reach, bots);
    assert_eq!(tools_header(&reach), ",alpha/read,");
    // The agents: none, whatever the entry or the key.
    let weather = w.cache.a2a_agent(&env(), "weather").unwrap();
    let caller = Caller {
        user: stranger,
        key: None,
    };
    assert!(!w.cache.may_call(&caller, &weather));
    // The known bot, with no grant, may not either: the unknown caller is no
    // looser than a known agent.
    let bot = Caller {
        user: w.bot.id,
        key: None,
    };
    assert!(!w.cache.may_call(&bot, &weather));
}
