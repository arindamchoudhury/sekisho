//! A person acting as an agent (D342) at the hooks: the delegated token works
//! on the model and MCP routes as the agent does (and on no A2A route), and
//! each request asks
//! again whether the session lives, the person still holds Run and both may
//! use the environment.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex, Once};

use axum::http::{HeaderMap, Request};
use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{
    A2aAgentSpec, CheckedEntry, EntrySpec, McpRuntime, McpServerSpec, ServerInstructions, SignIn,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::agents::{AgentLevel, Subject};
use sekisho_core::audit::AuditContext;
use sekisho_core::delegated_token::{DelegatedClaims, issue};
use sekisho_core::formats::ProviderKind;
use sekisho_core::money::MicroUsd;
use sekisho_core::names::{AgentName, EnvName, GroupName, ModelName, ProviderName};
use sekisho_core::request_fields::FIELDS_HEADER;
use sekisho_core::secret_box::SecretBox;
use sekisho_core::session_token;
use sekisho_core::subject_token::SubjectKey;
use sekisho_core::window::{BudgetWindow, WindowKind};
use sekisho_hooks::a2a::CallerSigner;
use sekisho_hooks::authz::{A2aAuthz, HooksState, McpAuthz, ROUTE_MODEL_HEADER, router};
use sekisho_hooks::cache::AuthCache;
use sekisho_store::{
    Agent, BudgetScope, Decided, EntryKey, EnvironmentSpec, FoundEntry, NewBudget, NewModel,
    NewProvider, NewSource, Store, SyncFound, SyncOutcome, SyncRecord, ToolDef,
};
use sekisho_testkit::TestStore;
use sekisho_testkit::people::{person, rebound, session_token};
use sekisho_testkit::route_fields::ONLY_MODEL;
use serde_json::{Value, json};
use time::OffsetDateTime;
use tower::ServiceExt;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};
use uuid::Uuid;

const ISSUER: &str = "https://sekisho.test";
const GPT5: &str = "gpt-5";
const MODEL_PATH: &str = "/env/team/openai/v1/chat/completions";
const MCP: &str = "/env/team/mcp";
const CARD: &str = "/env/team/a2a/weather/.well-known/agent-card.json";
const NEWS: &str = "/env/team/a2a/news/.well-known/agent-card.json";

// ---- the audit events of the current thread ----

type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
struct Audit {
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

struct Capture;

impl Drop for Capture {
    fn drop(&mut self) {
        SINK.with(|sink| *sink.borrow_mut() = None);
    }
}

impl Audit {
    fn capture() -> (Self, Capture) {
        static INSTALL: Once = Once::new();
        INSTALL.call_once(|| {
            let _ = tracing::subscriber::set_global_default(Router);
        });
        let audit = Self::default();
        SINK.with(|sink| *sink.borrow_mut() = Some(audit.clone()));
        (audit, Capture)
    }

    fn of(&self, action: &str) -> Vec<Fields> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|f| f.get("action").is_some_and(|a| a == action))
            .cloned()
            .collect()
    }
}

// ---- the world ----

fn env(name: &str) -> EnvName {
    EnvName::parse(name).unwrap()
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn entry(kind: EntryKind, name: &str) -> EntryKey {
    EntryKey {
        kind,
        source: SourceName::parse("tools").unwrap(),
        name: EntryName::parse(name).unwrap(),
    }
}

fn server(name: &str) -> EntryKey {
    entry(EntryKind::McpServer, name)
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
    /// Holds Run on `report-bot` through the group `runners`.
    ada: Uuid,
    runners: GroupName,
    /// Owns the entries and the agent.
    owen: Uuid,
    bot: Agent,
    /// The agent's own key, for what the agent reaches by itself.
    bot_key: String,
}

struct Reply {
    status: u16,
    json: Value,
    text: String,
    headers: HeaderMap,
}

impl Reply {
    fn reason(&self) -> &str {
        self.json["reason"].as_str().unwrap_or_default()
    }

    fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .unwrap_or_else(|| panic!("no {name}: {} {}", self.status, self.text))
            .to_str()
            .unwrap()
    }
}

/// A delegated token and the session it was made in.
struct Acting {
    token: String,
    session: Uuid,
    jti: String,
}

fn routes(store: &Store, secret_box: &SecretBox, cache: &Arc<AuthCache>) -> axum::Router {
    router(HooksState {
        cache: Arc::clone(cache),
        store: store.clone(),
        clock: Arc::new(OffsetDateTime::now_utc),
        mcp: McpAuthz {
            subject_key: SubjectKey::new([7; 32]),
            gateway_url: ISSUER.into(),
        },
        a2a: A2aAuthz {
            signer: CallerSigner::new(secret_box.clone()),
        },
        audit: sekisho_store::audit::AuditWriter::start(store.clone(), 1_000).0,
        trusted_proxies: Vec::new().into(),
    })
}

impl World {
    async fn reload(&self) {
        self.cache.reload(&self.store).await.unwrap();
    }

    /// `team` is open to `groups` and lists these servers and agents.
    async fn list(&self, groups: &[&str], servers: &[&str], agents: &[&str]) {
        self.store
            .upsert_environment(
                EnvironmentSpec {
                    access_groups: groups.iter().map(|g| (*g).to_owned()).collect(),
                    models: vec![ModelName::parse(GPT5).unwrap()],
                    mcp_servers: servers
                        .iter()
                        .map(|name| McpServerUse {
                            server: EntryRef::parse(name).unwrap(),
                            tools: None,
                            scopes: None,
                        })
                        .collect(),
                    a2a_agents: agents.iter().map(|a| EntryRef::parse(a).unwrap()).collect(),
                    ..EnvironmentSpec::new(env("team"))
                },
                self.owen,
                &AuditContext::system(),
            )
            .await
            .unwrap();
        self.reload().await;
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

    async fn probed(&self, name: &str, tools: &[ToolDef]) {
        let id = self.entry_id(&server(name)).await;
        self.store
            .record_probe(
                id,
                &format!("https://mcp.example.com/{name}"),
                tools,
                now(),
                &AuditContext::system(),
            )
            .await
            .unwrap();
        self.reload().await;
    }

    /// The owner approves a grant that the bot asked for.
    async fn grant(&self, key: &EntryKey, tool: &str) {
        self.store
            .request_grants(
                &self.bot.name,
                key,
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
                key,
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

    /// A session of `ada`'s, and a delegated token for it as the bot in `team`.
    async fn acting(&self) -> Acting {
        self.acting_with(self.ada, "team").await
    }

    async fn acting_with(&self, person: Uuid, environment: &str) -> Acting {
        let (_, session) = session_token(&self.store, &self.secret_box, ISSUER, person).await;
        self.reload().await;
        let at = now();
        let key = self
            .store
            .active_signing_key(&self.secret_box, at)
            .await
            .unwrap()
            .unwrap();
        let claims = DelegatedClaims::new(
            ISSUER,
            ISSUER,
            &self.bot.id.to_string(),
            &person.to_string(),
            &session.to_string(),
            environment,
            at,
            at + time::Duration::HOUR,
        );
        Acting {
            token: issue(&key, &claims),
            session,
            jti: claims.jti.clone(),
        }
    }

    async fn request(
        &self,
        method: &str,
        path: &str,
        token: &str,
        extra: &[(&str, &str)],
    ) -> Reply {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {token}"));
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        let resp = self
            .routes
            .clone()
            .oneshot(request.body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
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

    async fn model(&self, token: &str) -> Reply {
        self.model_in("team", token).await
    }

    async fn model_in(&self, environment: &str, token: &str) -> Reply {
        let path = format!("/env/{environment}/openai/v1/chat/completions");
        self.request(
            "POST",
            &path,
            token,
            &[
                ("x-sekisho-env", environment),
                (ROUTE_MODEL_HEADER, GPT5),
                (FIELDS_HEADER, ONLY_MODEL),
            ],
        )
        .await
    }

    async fn mcp(&self, token: &str) -> Reply {
        self.request("POST", MCP, token, &[]).await
    }

    async fn card(&self, token: &str, path: &str) -> Reply {
        self.request("GET", path, token, &[]).await
    }

    /// The status on the model and MCP routes: the two that take a delegated
    /// token (D342).
    async fn statuses(&self, token: &str) -> [u16; 2] {
        [self.model(token).await.status, self.mcp(token).await.status]
    }
}

const WORKING: [u16; 2] = [200, 200];
const REFUSED: [u16; 2] = [403, 403];
const ENDED: [u16; 2] = [401, 401];

/// `team` is open to `github/eng` and `bots`; the bot, in `bots`, is run by
/// the members of `runners`, of whom ada is one. It lists servers `alpha` and
/// `beta` and agents `weather` and `news`. Nothing was probed.
async fn world_with(admin_groups: &[&str]) -> World {
    let (store, secret_box) = sekisho_testkit::store().await;
    let ada = person(&store, "ada@example.com", &["eng"]).await;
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
        .create_agent(&name, "", owen, &AuditContext::system())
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
    let runners = GroupName::parse("runners").unwrap();
    store
        .create_group(&runners, &AuditContext::system())
        .await
        .unwrap();
    store
        .add_member(&runners, &ada, &AuditContext::system())
        .await
        .unwrap();
    store
        .grant_access(
            &name,
            AgentLevel::Run,
            &Subject::Group(runners.as_str().to_owned()),
            owen,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let cache = AuthCache::load_with_admin_groups(
        &store,
        ISSUER.into(),
        ISSUER.into(),
        admin_groups.iter().map(|g| (*g).to_owned()).collect(),
    )
    .await
    .unwrap();
    let routes = routes(&store, &secret_box, &cache);
    let mut w = World {
        store,
        secret_box,
        cache,
        routes,
        ada,
        runners,
        owen,
        bot,
        bot_key: String::new(),
    };
    w.store
        .add_source(
            &w.secret_box,
            NewSource {
                name: SourceName::parse("tools").unwrap(),
                kind: SourceKind::Catalog,
                url: SourceUrl::parse("https://git.example.com/tools.git", false).unwrap(),
                git_ref: None,
                folder: Folder::default(),
                username: None,
                token: None,
                allow_private_network: false,
            },
            owen,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let at = now();
    w.store
        .record_sync(
            &w.secret_box,
            &SourceName::parse("tools").unwrap(),
            SyncRecord {
                settings_at: None,
                commit: Some("c1".into()),
                started_at: at,
                finished_at: at,
                outcome: SyncOutcome::Ok(SyncFound {
                    entries: vec![
                        mcp_entry("alpha"),
                        mcp_entry("beta"),
                        a2a_entry("weather"),
                        a2a_entry("news"),
                    ],
                    refused: Vec::new(),
                    warnings: Vec::new(),
                    vmcps: Vec::new(),
                    environments: Value::Null,
                }),
            },
            at + time::Duration::HOUR,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    for key in [
        server("alpha"),
        server("beta"),
        entry(EntryKind::A2aAgent, "weather"),
        entry(EntryKind::A2aAgent, "news"),
    ] {
        w.store
            .set_entry_owner(&key, owen, &AuditContext::system())
            .await
            .unwrap();
    }
    w.list(
        &["github/eng", "bots"],
        &["alpha@tools", "beta@tools"],
        &["weather@tools", "news@tools"],
    )
    .await;
    let (_, token) = w
        .store
        .create_agent_key(
            &w.bot.name,
            &env("team"),
            ada,
            "nightly",
            at + time::Duration::days(30),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.bot_key = token;
    w.reload().await;
    w
}

async fn world() -> World {
    world_with(&[]).await
}

// ---- the tests ----

#[tokio::test]
async fn a_run_holder_works_as_the_agent_on_models_and_mcp() {
    let w = world().await;
    let a = w.acting().await;
    let model = w.model(&a.token).await;
    assert_eq!(model.status, 200, "{}", model.text);
    // Charged to the agent, with no key; the person is nowhere in the charge.
    assert_eq!(model.header("x-sekisho-person"), w.bot.id.to_string());
    assert_eq!(model.header("x-sekisho-key"), "none");
    assert_eq!(model.header("x-sekisho-env"), "team");

    let mcp = w.mcp(&a.token).await;
    assert_eq!(mcp.status, 200, "{}", mcp.text);
    assert_eq!(mcp.header("x-sekisho-person"), w.bot.id.to_string());
    assert_eq!(mcp.header("x-sekisho-key"), "none");
    assert_eq!(w.statuses(&a.token).await, WORKING);
    assert_eq!(w.statuses(&w.bot_key).await, WORKING);
}

#[tokio::test]
async fn the_person_losing_run_stops_the_next_request() {
    let w = world().await;
    let a = w.acting().await;
    assert_eq!(w.statuses(&a.token).await, WORKING);

    w.store
        .remove_member(&w.runners, &w.ada, &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    let reply = w.model(&a.token).await;
    assert_eq!(
        (reply.status, reply.reason()),
        (403, "delegation_refused"),
        "{}",
        reply.text
    );
    assert!(
        reply.json["message"].as_str().unwrap().contains("Run"),
        "{}",
        reply.text
    );
    assert_eq!(w.statuses(&a.token).await, REFUSED);

    // Back in the group, the same token works again for the rest of its hour.
    w.store
        .add_member(&w.runners, &w.ada, &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.statuses(&a.token).await, WORKING);
}

#[tokio::test]
async fn only_run_counts_not_call_or_manage() {
    let w = world().await;
    let a = w.acting().await;
    w.store
        .remove_member(&w.runners, &w.ada, &AuditContext::system())
        .await
        .unwrap();
    for level in [AgentLevel::Call, AgentLevel::Manage] {
        w.store
            .grant_access(
                &w.bot.name,
                level,
                &Subject::User(w.ada),
                w.owen,
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    w.reload().await;
    assert_eq!(w.statuses(&a.token).await, REFUSED);
}

#[tokio::test]
async fn an_admin_holds_run_through_an_admin_group_or_the_mark() {
    // `github/ops` makes admins; ops has no grant at all.
    let w = world_with(&["github/ops"]).await;
    let ops = person(&w.store, "ops@example.com", &["eng", "ops"]).await;
    let a = w.acting_with(ops, "team").await;
    assert_eq!(w.statuses(&a.token).await, WORKING);

    // Without the admin groups the same person holds nothing.
    let plain_cache = AuthCache::load(&w.store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    let mut plain = w;
    plain.routes = routes(&plain.store, &plain.secret_box, &plain_cache);
    plain.cache = plain_cache;
    assert_eq!(plain.statuses(&a.token).await, REFUSED);

    // A person marked as an admin holds Run too, until the mark goes.
    let marked = person(&plain.store, "marked@example.com", &["eng"]).await;
    plain
        .store
        .set_admin(
            &marked,
            true,
            sekisho_store::AdminVia::Api,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let b = plain.acting_with(marked, "team").await;
    assert_eq!(plain.statuses(&b.token).await, WORKING);
    plain
        .store
        .set_admin(
            &marked,
            false,
            sekisho_store::AdminVia::Api,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    plain.reload().await;
    assert_eq!(plain.statuses(&b.token).await, REFUSED);
}

#[tokio::test]
async fn the_session_ending_stops_the_next_request() {
    let w = world().await;
    let a = w.acting().await;
    assert_eq!(w.statuses(&a.token).await, WORKING);
    w.store
        .end_session(&a.session, "revoked", now(), &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    let reply = w.model(&a.token).await;
    assert_eq!(
        (reply.status, reply.reason()),
        (401, "session_ended"),
        "{}",
        reply.text
    );
    assert_eq!(w.statuses(&a.token).await, ENDED);
    // Another session of the same person is another token, and lives.
    let other = w.acting().await;
    assert_eq!(w.statuses(&other.token).await, WORKING);
    assert_eq!(w.statuses(&a.token).await, ENDED);
}

#[tokio::test]
async fn a_disabled_person_ends_it_for_good() {
    let w = world().await;
    let a = w.acting().await;
    w.store
        .set_disabled(&w.ada, true, now(), &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.statuses(&a.token).await, ENDED);
    // Enabling brings no session back.
    w.store
        .set_disabled(&w.ada, false, now(), &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.statuses(&a.token).await, ENDED);
}

#[tokio::test]
async fn a_disabled_agent_stops_it() {
    let w = world().await;
    let a = w.acting().await;
    w.store
        .set_agent_disabled(&w.bot.name, true, &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.statuses(&a.token).await, REFUSED);
    assert_eq!(w.model(&a.token).await.reason(), "delegation_refused");
    w.store
        .set_agent_disabled(&w.bot.name, false, &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.statuses(&a.token).await, WORKING);
}

#[tokio::test]
async fn both_the_person_and_the_agent_must_use_the_environment() {
    let w = world().await;
    let a = w.acting().await;
    // The agent can no longer use it; the person still can.
    w.list(&["github/eng"], &[], &["news@tools"]).await;
    assert_eq!(w.statuses(&a.token).await, REFUSED);
    // The person can't; the agent can.
    w.list(&["bots"], &[], &["news@tools"]).await;
    assert_eq!(w.statuses(&a.token).await, REFUSED);
    // Both can.
    w.list(&["github/eng", "bots"], &[], &["news@tools"]).await;
    assert_eq!(w.statuses(&a.token).await, WORKING);
    // An environment that is gone is refused as the others are.
    w.store
        .delete_environment(&env("team"), &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.statuses(&a.token).await, REFUSED);
}

#[tokio::test]
async fn the_agents_other_environments_are_refused() {
    let w = world().await;
    w.store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into(), "bots".into()],
                models: vec![ModelName::parse(GPT5).unwrap()],
                ..EnvironmentSpec::new(env("other"))
            },
            w.owen,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.reload().await;
    let a = w.acting().await;
    // Both could use `other`, but the token is for `team` alone.
    let model = w.model_in("other", &a.token).await;
    assert_eq!(
        (model.status, model.reason()),
        (403, "wrong_environment"),
        "{}",
        model.text
    );
    let mcp = w.request("POST", "/env/other/mcp", &a.token, &[]).await;
    assert_eq!(
        (mcp.status, mcp.reason()),
        (403, "wrong_environment"),
        "{}",
        mcp.text
    );
    // No route environment named at all.
    let bare = w
        .request(
            "POST",
            MODEL_PATH,
            &a.token,
            &[(ROUTE_MODEL_HEADER, GPT5), (FIELDS_HEADER, ONLY_MODEL)],
        )
        .await;
    assert_eq!((bare.status, bare.reason()), (403, "wrong_environment"));
    // And a token for `other` works there and not in `team`.
    let b = w.acting_with(w.ada, "other").await;
    assert_eq!(w.model(&b.token).await.reason(), "wrong_environment");
    assert_eq!(w.model_in("other", &b.token).await.status, 200);
}

#[tokio::test]
async fn a_linked_agent_is_refused_even_for_an_admin() {
    let w = world().await;
    w.store
        .set_admin(
            &w.ada,
            true,
            sekisho_store::AdminVia::Api,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.store
        .set_agent_link(
            &w.bot.name,
            Some(&entry(EntryKind::A2aAgent, "weather")),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.reload().await;
    let a = w.acting().await;
    // The admin herself may call it, on her own session...
    let (cli, _) = session_token(&w.store, &w.secret_box, ISSUER, w.ada).await;
    w.reload().await;
    assert_eq!(w.card(&cli, CARD).await.status, 200);
    // ...but the delegated token isn't taken on an A2A route at all (D342):
    // see `a_delegated_token_is_refused_on_a2a_routes`.
    let card = w.card(&a.token, CARD).await;
    assert_eq!((card.status, card.reason()), (401, "invalid_token"));
    // The bot's own key is still refused on the linked agent: the agent
    // holds no Call on it (D341), so it is as if it were not there.
    assert_eq!(w.card(&w.bot_key, CARD).await.status, 404);
}

#[tokio::test]
async fn a_delegated_token_is_refused_on_a2a_routes() {
    let w = world().await;
    let a = w.acting().await;
    let news = entry(EntryKind::A2aAgent, "news");
    // The agent's own key reaches an unlinked entry it holds a grant on...
    w.grant(&news, "*").await;
    assert_eq!(w.card(&w.bot_key, NEWS).await.status, 200);
    // ...the delegated token never does: not the card, not a message, not an
    // agent that isn't there, not another environment's. Every one answers as
    // a token that is not valid here, and no body tells them apart.
    let junk = w.card("eyJ.e30.e30", NEWS).await;
    assert_eq!((junk.status, junk.reason()), (401, "invalid_token"));
    let paths = [
        ("GET", NEWS),
        ("GET", CARD),
        ("GET", "/env/team/a2a/nobody/.well-known/agent-card.json"),
        ("GET", "/env/other/a2a/news/.well-known/agent-card.json"),
        ("POST", "/env/team/a2a/news"),
        ("POST", "/env/team/a2a/nobody"),
    ];
    for (method, path) in paths {
        let reply = w.request(method, path, &a.token, &[]).await;
        assert_eq!(
            (reply.status, reply.reason(), &reply.json),
            (401, "invalid_token", &junk.json),
            "{method} {path}: {}",
            reply.text
        );
    }
    // And no use was recorded.
    let (audit, _guard) = Audit::capture();
    w.request("POST", "/env/team/a2a/news", &a.token, &[]).await;
    assert!(audit.of("delegated_token.used").is_empty());
}

#[tokio::test]
async fn a_model_the_agent_cannot_use_is_refused() {
    let w = world().await;
    let a = w.acting().await;
    let reply = w
        .request(
            "POST",
            MODEL_PATH,
            &a.token,
            &[("x-sekisho-env", "team"), (ROUTE_MODEL_HEADER, "gpt-9")],
        )
        .await;
    assert_eq!(reply.status, 404, "{}", reply.text);
    assert_eq!(reply.json["error"], "model_not_found");
    // And not a model endpoint on a path that isn't one.
    let path = w
        .request(
            "GET",
            MODEL_PATH,
            &a.token,
            &[
                ("x-sekisho-env", "team"),
                (ROUTE_MODEL_HEADER, GPT5),
                (FIELDS_HEADER, ONLY_MODEL),
            ],
        )
        .await;
    assert_eq!(path.status, 404);
}

#[tokio::test]
async fn the_agents_read_only_default_and_grants_apply() {
    let w = world().await;
    w.probed("alpha", &[tool("read", true, 1), tool("write", false, 1)])
        .await;
    let a = w.acting().await;
    let tools = |r: &Reply| {
        assert_eq!(r.status, 200, "{}", r.text);
        (
            r.header("x-sekisho-mcp").to_owned(),
            r.header("x-sekisho-mcp-tools").to_owned(),
        )
    };
    // Exactly what the agent's own key reaches: its read-only tools.
    let acting = tools(&w.mcp(&a.token).await);
    assert_eq!(acting, ("alpha".to_owned(), ",alpha/read,".to_owned()));
    assert_eq!(acting, tools(&w.mcp(&w.bot_key).await));

    // A grant approved by the owner widens it, and a changed definition
    // takes it away again until it is approved again.
    w.grant(&server("alpha"), "write").await;
    assert_eq!(tools(&w.mcp(&a.token).await).1, ",alpha/read,alpha/write,");
    w.probed("alpha", &[tool("read", true, 1), tool("write", false, 2)])
        .await;
    assert_eq!(tools(&w.mcp(&a.token).await).1, ",alpha/read,");

    // The person's own session reaches everything: acting as the agent
    // narrows, never widens.
    let (cli, _) = session_token(&w.store, &w.secret_box, ISSUER, w.ada).await;
    let own = rebound(&w.store, &w.secret_box, &cli, &format!("{ISSUER}{MCP}")).await;
    w.reload().await;
    assert_eq!(tools(&w.mcp(&own).await).1, ",*,");
}

#[tokio::test]
async fn spend_is_charged_to_the_agent_and_a_person_budget_on_the_agent_counts_it() {
    let w = world().await;
    let a = w.acting().await;
    let model = w.model(&a.token).await;
    assert_eq!(model.status, 200);
    assert_eq!(model.header("x-sekisho-person"), w.bot.id.to_string());
    // Whom it acts for, for the record of the call (D364).
    assert_eq!(model.header("x-sekisho-on-behalf-of"), w.ada.to_string());
    assert_ne!(model.header("x-sekisho-person"), w.ada.to_string());
    assert_eq!(model.header("x-sekisho-key"), "none");

    let budget = |name: &str, person: Uuid| NewBudget {
        name: name.into(),
        scope: BudgetScope::Person {
            person,
            environment: None,
        },
        limit: MicroUsd::from_usd_str("0").unwrap(),
        window: BudgetWindow {
            kind: WindowKind::Month,
            calendar: true,
        },
    };
    // The person's own used-up budget doesn't touch the agent's work...
    w.store
        .create_budget(budget("ada-month", w.ada), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(w.model(&a.token).await.status, 200);
    // ...a person budget on the agent does.
    w.store
        .create_budget(budget("agent-month", w.bot.id), &AuditContext::system())
        .await
        .unwrap();
    let refused = w.model(&a.token).await;
    assert_eq!(
        (refused.status, &refused.json["budget"]),
        (402, &Value::from("agent-month")),
        "{}",
        refused.text
    );
}

#[tokio::test]
async fn each_use_names_both_the_agent_and_the_person() {
    let w = world().await;
    let a = w.acting().await;
    let (audit, _guard) = Audit::capture();
    assert_eq!(w.model(&a.token).await.status, 200);
    assert_eq!(w.mcp(&a.token).await.status, 200);
    let used = audit.of("delegated_token.used");
    assert_eq!(used.len(), 2, "{used:?}");
    for event in &used {
        assert_eq!(event["agent"], "report-bot");
        assert_eq!(event["person"], w.ada.to_string());
        assert_eq!(event["session"], a.session.to_string());
        assert_eq!(event["jti"], a.jti);
        assert_eq!(event["environment"], "team");
        // Never the token.
        assert!(!event.values().any(|v| v.contains(&a.token)), "{event:?}");
    }
    // A refused request is not a use; nor is an agent key's.
    assert_eq!(w.model(&w.bot_key).await.status, 200);
    w.store
        .remove_member(&w.runners, &w.ada, &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.model(&a.token).await.status, 403);
    assert_eq!(audit.of("delegated_token.used").len(), 2);
}

#[tokio::test]
async fn other_paths_reject_the_delegated_typ() {
    let w = world().await;
    let a = w.acting().await;
    let at = now();
    let key = |kid: &str| w.cache.public_key(kid);
    // The session-token verifiers: Sekisho's own audience, and an MCP
    // endpoint's.
    assert!(session_token::verify(&a.token, key, ISSUER, at).is_err());
    let endpoint = format!("{ISSUER}{MCP}");
    assert!(session_token::verify_for_resource(&a.token, key, ISSUER, &endpoint, at).is_err());
    // The caller-token verifier an agent runs.
    assert!(sekisho_core::caller_token::verify(&a.token, key, ISSUER, ISSUER, at).is_err());
}
