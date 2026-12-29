//! Keys narrower than their environment (D337, D338) at the hooks: what the
//! `extAuthz` answer says a key reaches, on the model, MCP and A2A routes.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::sync::{Arc, Mutex, Once};

use axum::http::{HeaderMap, Request};
use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{
    A2aAgentSpec, CheckedEntry, EntrySpec, McpRuntime, McpServerSpec, ServerInstructions, SignIn,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::audit::AuditContext;
use sekisho_core::formats::ProviderKind;
use sekisho_core::key_limits::{MAX_TOOLS_HEADER, Reach, Reachable, Tools, reach, tools_header};
use sekisho_core::names::{EnvName, ModelName, ProviderName};
use sekisho_core::request_fields::FIELDS_HEADER;
use sekisho_core::secret_box::SecretBox;
use sekisho_core::subject_token::SubjectKey;
use sekisho_hooks::a2a::CallerSigner;
use sekisho_hooks::authz::{A2aAuthz, HooksState, McpAuthz, ROUTE_MODEL_HEADER, router};
use sekisho_hooks::cache::AuthCache;
use sekisho_store::{
    EntryKey, EnvironmentSpec, FoundEntry, LimitsSpec, NewModel, NewProvider, NewSource, SyncFound,
    SyncOutcome, SyncRecord,
};
use sekisho_testkit::TestStore;
use sekisho_testkit::people::{person, rebound, session_token};
use sekisho_testkit::route_fields::{ONLY_MODEL, encoded};
use serde_json::{Value, json};
use time::OffsetDateTime;
use tower::ServiceExt;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};
use uuid::Uuid;

const ISSUER: &str = "https://sekisho.test";
const MCP: &str = "/env/team/mcp";
const MODEL_PATH: &str = "/env/team/openai/v1/chat/completions";
const CARD: &str = "/env/team/a2a/news/.well-known/agent-card.json";
const GPT5: &str = "gpt-5";
const GPT4O: &str = "gpt-4o";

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

struct World {
    store: TestStore,
    secret_box: SecretBox,
    cache: Arc<AuthCache>,
    routes: axum::Router,
    /// Where refusals are written.
    records: sekisho_store::audit::AuditWriter,
    ada: Uuid,
    admin: Uuid,
}

struct Reply {
    status: u16,
    json: Value,
    text: String,
    headers: HeaderMap,
}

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
        "name": "Agent",
        "description": "An agent.",
        "version": "1.0.0",
        "supportedInterfaces": [
            {"url": url, "protocolBinding": "JSONRPC", "protocolVersion": "1.0"}
        ],
        "capabilities": {"streaming": true},
        "skills": []
    });
    FoundEntry::from_checked(CheckedEntry {
        kind: EntryKind::A2aAgent,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::A2aAgent(A2aAgentSpec {
            description: format!("The {name} agent."),
            url: url.clone(),
            card_url: Some(format!("{url}/.well-known/agent-card.json")),
            card: Some(sekisho_catalog::card::check_card(card.to_string().as_bytes()).unwrap()),
            caller_identity: false,
        }),
        files: Vec::new(),
    })
}

/// Adds a catalog source with these entries.
async fn catalog(w: &World, source: &str, entries: Vec<FoundEntry>) {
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
    let now = OffsetDateTime::now_utc();
    let report = w
        .store
        .record_sync(
            &w.secret_box,
            &name,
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
}

/// `team` lists these servers (each `name@source`, with its tool list) and
/// agents, and both models.
async fn list(w: &World, servers: &[(&str, Option<&[&str]>)], agents: &[&str]) {
    w.store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into()],
                models: vec![
                    ModelName::parse(GPT5).unwrap(),
                    ModelName::parse(GPT4O).unwrap(),
                ],
                mcp_servers: servers
                    .iter()
                    .map(|(name, tools)| McpServerUse {
                        server: EntryRef::parse(name).unwrap(),
                        tools: tools.map(|t| t.iter().map(|s| (*s).to_owned()).collect()),
                        scopes: None,
                    })
                    .collect(),
                a2a_agents: agents.iter().map(|a| EntryRef::parse(a).unwrap()).collect(),
                ..EnvironmentSpec::new(env())
            },
            w.admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.cache.reload(&w.store).await.unwrap();
}

/// `team`: servers `alpha`, `beta` and `gamma` (which lets `read` and `list`
/// through), and agents `weather` and `news`, all from the catalog `tools`.
async fn world() -> World {
    let (store, secret_box) = sekisho_testkit::store().await;
    let ada = person(&store, "ada@example.com", &["eng"]).await;
    let admin = person(&store, "admin@example.com", &["eng"]).await;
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
    for model in [GPT5, GPT4O] {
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
    let w = World {
        store,
        secret_box,
        cache,
        routes,
        records,
        ada,
        admin,
    };
    catalog(
        &w,
        "tools",
        vec![
            mcp_entry("alpha"),
            mcp_entry("beta"),
            mcp_entry("gamma"),
            a2a_entry("weather"),
            a2a_entry("news"),
        ],
    )
    .await;
    list(
        &w,
        &[
            ("alpha@tools", None),
            ("beta@tools", None),
            ("gamma@tools", Some(&["read", "list"])),
        ],
        &["weather@tools", "news@tools"],
    )
    .await;
    w
}

fn tomorrow() -> Option<OffsetDateTime> {
    Some(OffsetDateTime::now_utc() + time::Duration::days(1))
}

impl World {
    /// A key of ada's with these limits.
    async fn key(&self, limits: LimitsSpec) -> String {
        let name = format!("k-{}", Uuid::new_v4().simple());
        let (_, token) = self
            .store
            .create_key_limited(
                &env(),
                self.ada,
                &name,
                tomorrow(),
                false,
                &limits,
                &AuditContext::system(),
            )
            .await
            .unwrap();
        self.cache.reload(&self.store).await.unwrap();
        token
    }

    async fn request(
        &self,
        method: &str,
        path: &str,
        token: &str,
        extra: &[(&str, &str)],
        body: Vec<u8>,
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
            .oneshot(request.body(axum::body::Body::from(body)).unwrap())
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

    /// An MCP call, with `extra` headers a client may send.
    async fn mcp_with(&self, token: &str, extra: &[(&str, &str)]) -> Reply {
        self.request("POST", MCP, token, extra, Vec::new()).await
    }

    async fn mcp(&self, token: &str) -> Reply {
        self.mcp_with(token, &[]).await
    }

    async fn model(&self, token: &str, model: &str) -> Reply {
        self.request(
            "POST",
            MODEL_PATH,
            token,
            &[
                ("x-sekisho-env", "team"),
                (ROUTE_MODEL_HEADER, model),
                (FIELDS_HEADER, ONLY_MODEL),
            ],
            Vec::new(),
        )
        .await
    }

    /// A session token for the MCP endpoint.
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

    async fn entry_id(&self, key: &EntryKey) -> Uuid {
        let id = self.store.get_environment(&env()).await.unwrap().id;
        let all = self.store.env_servers(&[id]).await.unwrap();
        let servers = all.get(&id).unwrap().as_ref().unwrap();
        if let Some(s) = servers.iter().find(|s| s.entry == *key) {
            return s.entry_id;
        }
        let agents = self.store.env_agents(&[id], false).await.unwrap();
        agents
            .get(&id)
            .unwrap()
            .as_ref()
            .unwrap()
            .iter()
            .find(|a| a.entry == *key)
            .unwrap()
            .entry_id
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

fn servers_and_tools(reply: &Reply) -> (&str, &str) {
    assert_eq!(reply.status, 200, "{}", reply.text);
    (
        header(reply, "x-sekisho-mcp"),
        header(reply, "x-sekisho-mcp-tools"),
    )
}

fn only(models: &[&str]) -> Option<Vec<ModelName>> {
    Some(
        models
            .iter()
            .map(|m| ModelName::parse(m).unwrap())
            .collect(),
    )
}

fn tools(entry: EntryKey, names: &[&str]) -> (EntryKey, Vec<String>) {
    (entry, names.iter().map(|n| (*n).to_owned()).collect())
}

// ---- the header ----

#[tokio::test]
async fn a_session_and_an_unlimited_key_are_told_every_tool() {
    let w = world().await;
    let session = w.session().await;
    let unlimited = w.key(LimitsSpec::default()).await;
    // A key limited only in the models it uses is no narrower on the endpoint.
    let models_only = w
        .key(LimitsSpec {
            models: only(&[GPT5]),
            ..LimitsSpec::default()
        })
        .await;
    for token in [session, unlimited, models_only] {
        let reply = w.mcp(&token).await;
        assert_eq!(servers_and_tools(&reply), ("alpha,beta,gamma", ",*,"));
    }
}

#[tokio::test]
async fn a_server_list_names_the_servers_and_leaves_the_rest_out() {
    let w = world().await;
    let key = w
        .key(LimitsSpec {
            entries: Some(vec![server("beta"), server("gamma"), agent("weather")]),
            ..LimitsSpec::default()
        })
        .await;
    let reply = w.mcp(&key).await;
    // An agent in the list is no server; `gamma` has the environment's own
    // allow-list, which the gateway applies itself.
    assert_eq!(
        servers_and_tools(&reply),
        ("beta,gamma", ",beta/*,gamma/*,")
    );
}

#[tokio::test]
async fn a_tool_list_names_the_tools_and_leaves_other_servers_alone() {
    let w = world().await;
    let key = w
        .key(LimitsSpec {
            tools: Some(vec![tools(server("alpha"), &["write", "read"])]),
            ..LimitsSpec::default()
        })
        .await;
    let reply = w.mcp(&key).await;
    assert_eq!(
        servers_and_tools(&reply),
        (
            "alpha,beta,gamma",
            ",alpha/read,alpha/write,beta/*,gamma/*,"
        )
    );
}

#[tokio::test]
async fn a_key_reaches_the_tools_both_it_and_the_environment_allow() {
    let w = world().await;
    // gamma lets `read` and `list` through: of the key's two, `read` is left.
    let key = w
        .key(LimitsSpec {
            entries: Some(vec![server("gamma")]),
            tools: Some(vec![tools(server("gamma"), &["read", "write"])]),
            ..LimitsSpec::default()
        })
        .await;
    assert_eq!(
        servers_and_tools(&w.mcp(&key).await),
        ("gamma", ",gamma/read,")
    );
}

#[tokio::test]
async fn an_empty_server_list_reaches_nothing() {
    let w = world().await;
    let key = w
        .key(LimitsSpec {
            entries: Some(Vec::new()),
            ..LimitsSpec::default()
        })
        .await;
    assert_eq!(servers_and_tools(&w.mcp(&key).await), ("", ",,"));
}

#[tokio::test]
async fn a_target_whose_tools_come_to_none_is_dropped() {
    let w = world().await;
    let none = w
        .key(LimitsSpec {
            tools: Some(vec![tools(server("alpha"), &[])]),
            ..LimitsSpec::default()
        })
        .await;
    // alpha has an empty list: it is dropped, and the rest are untouched.
    assert_eq!(
        servers_and_tools(&w.mcp(&none).await),
        ("beta,gamma", ",beta/*,gamma/*,")
    );
    // gamma's own list is `read` and `list`; the key's `write` is outside it,
    // so nothing is left of it either.
    let outside = w
        .key(LimitsSpec {
            entries: Some(vec![server("gamma"), server("alpha")]),
            tools: Some(vec![tools(server("gamma"), &["write"])]),
            ..LimitsSpec::default()
        })
        .await;
    assert_eq!(
        servers_and_tools(&w.mcp(&outside).await),
        ("alpha", ",alpha/*,")
    );
}

#[tokio::test]
async fn a_name_that_cannot_be_written_in_the_header_is_skipped() {
    let id = Uuid::new_v4();
    let reachable = |tools: Option<&'static [String]>| {
        vec![
            Reachable {
                target: "alpha",
                entry: id,
                env_tools: tools,
            },
            Reachable {
                target: "beta",
                entry: Uuid::new_v4(),
                env_tools: None,
            },
        ]
    };
    let long = "z".repeat(129);
    let limits = sekisho_core::key_limits::KeyLimits {
        tools: Some(
            [(
                id,
                [
                    "fine",
                    "a,b",
                    "x/y",
                    "",
                    "with space",
                    "new\nline",
                    long.as_str(),
                    "ok-1.2_3",
                ]
                .map(String::from)
                .to_vec(),
            )]
            .into_iter()
            .collect(),
        ),
        ..Default::default()
    };
    let result = reach(Some(&limits), &reachable(None));
    assert_eq!(tools_header(&result), ",alpha/fine,alpha/ok-1.2_3,beta/*,");

    // Only unsafe names: the server is dropped, as when none were listed.
    let limits = sekisho_core::key_limits::KeyLimits {
        tools: Some(
            [(id, vec!["a,b".to_owned(), "x/y".to_owned()])]
                .into_iter()
                .collect(),
        ),
        ..Default::default()
    };
    let result = reach(Some(&limits), &reachable(None));
    assert_eq!(result.servers.keys().collect::<Vec<_>>(), ["beta"]);
    assert_eq!(tools_header(&result), ",beta/*,");

    // Written by hand, a header never carries such a name either.
    let by_hand = Reach {
        unlimited: false,
        servers: [(
            "alpha".to_owned(),
            Tools::Only(
                ["ok", "a,b", "x/y", ""]
                    .map(String::from)
                    .into_iter()
                    .collect::<BTreeSet<_>>(),
            ),
        )]
        .into_iter()
        .collect(),
    };
    assert_eq!(tools_header(&by_hand), ",alpha/ok,");
}

#[tokio::test]
async fn header_shapes() {
    let none = Reach {
        unlimited: false,
        servers: BTreeMap::new(),
    };
    assert_eq!(tools_header(&none), ",,");
    let all = Reach {
        unlimited: true,
        servers: BTreeMap::new(),
    };
    assert_eq!(tools_header(&all), ",*,");
    let mixed = Reach {
        unlimited: false,
        servers: [
            ("b".to_owned(), Tools::All),
            (
                "a".to_owned(),
                Tools::Only(["y", "x"].map(String::from).into_iter().collect()),
            ),
        ]
        .into_iter()
        .collect(),
    };
    assert_eq!(tools_header(&mixed), ",a/x,a/y,b/*,");
}

#[tokio::test]
async fn null_and_an_empty_list_are_different_for_models_entries_and_tools() {
    let w = world().await;
    let unlimited = w.key(LimitsSpec::default()).await;
    // Models: null lets both through, an empty list neither.
    assert_eq!(w.model(&unlimited, GPT5).await.status, 200);
    let no_models = w
        .key(LimitsSpec {
            models: Some(Vec::new()),
            ..LimitsSpec::default()
        })
        .await;
    for model in [GPT5, GPT4O] {
        let reply = w.model(&no_models, model).await;
        assert_eq!(
            (reply.status, &reply.json["error"]),
            (404, &Value::from("model_not_found")),
            "{model}"
        );
    }
    // Entries: null is every server, an empty list none, on the endpoint
    // and on the agents' card.
    assert_eq!(servers_and_tools(&w.mcp(&unlimited).await).1, ",*,");
    let no_entries = w
        .key(LimitsSpec {
            entries: Some(Vec::new()),
            ..LimitsSpec::default()
        })
        .await;
    assert_eq!(servers_and_tools(&w.mcp(&no_entries).await), ("", ",,"));
    assert_eq!(
        w.request("GET", CARD, &unlimited, &[], Vec::new())
            .await
            .status,
        200
    );
    assert_eq!(
        w.request("GET", CARD, &no_entries, &[], Vec::new())
            .await
            .status,
        404
    );
    // Tools: null is every tool of the server, an empty list none of them.
    let with_tools = w
        .key(LimitsSpec {
            tools: Some(vec![tools(server("alpha"), &[])]),
            ..LimitsSpec::default()
        })
        .await;
    assert!(
        servers_and_tools(&w.mcp(&unlimited).await)
            .0
            .contains("alpha")
    );
    assert!(
        !servers_and_tools(&w.mcp(&with_tools).await)
            .0
            .contains("alpha")
    );
}

#[tokio::test]
async fn a_header_the_client_sends_changes_nothing() {
    let w = world().await;
    let key = w
        .key(LimitsSpec {
            entries: Some(vec![server("beta")]),
            ..LimitsSpec::default()
        })
        .await;
    let reply = w
        .mcp_with(
            &key,
            &[
                ("x-sekisho-mcp-tools", ",*,"),
                ("x-sekisho-mcp", "alpha,beta,gamma"),
            ],
        )
        .await;
    assert_eq!(servers_and_tools(&reply), ("beta", ",beta/*,"));
    // And a refused key gets no header, whatever it sends.
    let (revoked, token) = w
        .store
        .create_key_limited(
            &env(),
            w.ada,
            "gone",
            tomorrow(),
            false,
            &LimitsSpec::default(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.store
        .revoke_key(&revoked.id, &AuditContext::system())
        .await
        .unwrap();
    w.cache.reload(&w.store).await.unwrap();
    let refused = w.mcp_with(&token, &[("x-sekisho-mcp-tools", ",*,")]).await;
    assert_eq!(refused.status, 403);
    assert!(refused.headers.get("x-sekisho-mcp-tools").is_none());
}

#[tokio::test]
async fn an_answer_past_64_kib_is_refused_never_cut() {
    let w = world().await;
    let (log, _guard) = Log::capture();
    let token = {
        let (key, token) = w
            .store
            .create_key_limited(
                &env(),
                w.ada,
                "wide",
                tomorrow(),
                false,
                &LimitsSpec::default(),
                &AuditContext::system(),
            )
            .await
            .unwrap();
        let alpha = w.entry_id(&server("alpha")).await;
        // The store refuses such a list; a row written some other way must not
        // be passed on.
        sqlx::query("update env_keys set tools_limited = $2 where id = $1")
            .bind(key.id.as_str())
            .bind(vec![alpha])
            .execute(w.store.pool())
            .await
            .unwrap();
        let names: Vec<String> = (0..700)
            .map(|i| format!("{i:04}{}", "t".repeat(116)))
            .collect();
        sqlx::query(
            "insert into env_key_tools (key_id, entry_id, tool) \
             select $1, $2, unnest($3::text[])",
        )
        .bind(key.id.as_str())
        .bind(alpha)
        .bind(&names)
        .execute(w.store.pool())
        .await
        .unwrap();
        w.cache.reload(&w.store).await.unwrap();
        token
    };
    let reply = w.mcp(&token).await;
    assert_eq!(
        (reply.status, &reply.json["reason"]),
        (403, &Value::from("limits_too_large")),
        "{}",
        reply.text
    );
    assert!(
        reply.json["message"].as_str().unwrap().contains("64 KiB"),
        "{}",
        reply.text
    );
    assert!(reply.headers.get("x-sekisho-mcp-tools").is_none());
    assert_eq!(log.of("key_limits.refused").len(), 1);
    w.records.flush().await;
    let rows = sekisho_testkit::audit::rows_but_changes(w.store.pool()).await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    let row = &rows[0];
    assert_eq!(
        (row.event.as_str(), row.reason.as_deref()),
        ("access.refused", Some("limits_too_large"))
    );
    assert_eq!(row.actor_id, Some(w.ada));
    assert_eq!(row.credential_kind.as_deref(), Some("key"));
    assert_eq!(row.credential_id.as_deref(), token.split('_').nth(1));
    assert!(!row.text.contains(token.splitn(3, '_').nth(2).unwrap()));
    const { assert!(700 * (6 + 120) > MAX_TOOLS_HEADER) };
}

// ---- models ----

/// D393: a second model the request names is held to the key's list too.
#[tokio::test]
async fn a_second_model_outside_the_keys_list_is_400() {
    let w = world().await;
    let call = async |token: &str, model: &str, second: &str| {
        let fields = encoded(json!({ "models": [second] }));
        w.request(
            "POST",
            MODEL_PATH,
            token,
            &[
                ("x-sekisho-env", "team"),
                (ROUTE_MODEL_HEADER, model),
                (FIELDS_HEADER, &fields),
            ],
            Vec::new(),
        )
        .await
    };
    let unlimited = w.key(LimitsSpec::default()).await;
    assert_eq!(call(&unlimited, GPT5, GPT4O).await.status, 200);
    let narrow = w
        .key(LimitsSpec {
            models: only(&[GPT5]),
            ..LimitsSpec::default()
        })
        .await;
    assert_eq!(call(&narrow, GPT5, GPT5).await.status, 200);
    let reply = call(&narrow, GPT5, GPT4O).await;
    assert_eq!(
        (reply.status, &reply.json["error"]),
        (400, &Value::from("second_model_not_allowed"))
    );
}

#[tokio::test]
async fn a_model_outside_the_keys_list_is_404_model_not_found() {
    let w = world().await;
    let key = w
        .key(LimitsSpec {
            models: only(&[GPT5]),
            ..LimitsSpec::default()
        })
        .await;
    assert_eq!(w.model(&key, GPT5).await.status, 200);
    let reply = w.model(&key, GPT4O).await;
    assert_eq!(
        (reply.status, &reply.json["error"]),
        (404, &Value::from("model_not_found"))
    );
    assert!(reply.json.get("reason").is_none());
    assert_eq!(reply.json["message"], "this key may not use model gpt-4o");
    // A model the environment doesn't list is answered as before, whatever
    // the key's list holds.
    let unlisted = w.model(&key, "no-such-model").await;
    assert_eq!(
        unlisted.json["message"],
        "this environment has no model named no-such-model"
    );
    // Not before access is proved: a revoked key is told nothing of models.
    let (revoked, token) = w
        .store
        .create_key_limited(
            &env(),
            w.ada,
            "gone",
            tomorrow(),
            false,
            &LimitsSpec {
                models: only(&[GPT5]),
                ..LimitsSpec::default()
            },
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.store
        .revoke_key(&revoked.id, &AuditContext::system())
        .await
        .unwrap();
    w.cache.reload(&w.store).await.unwrap();
    let reply = w.model(&token, GPT4O).await;
    assert_eq!(
        (reply.status, &reply.json["reason"]),
        (403, &Value::from("revoked"))
    );
}

// ---- A2A agents ----

fn message() -> Vec<u8> {
    json!({
        "jsonrpc": "2.0", "id": 1, "method": "SendMessage",
        "params": {"message": {"role": "ROLE_USER", "parts": [{"text": "hello"}]}}
    })
    .to_string()
    .into_bytes()
}

#[tokio::test]
async fn an_a2a_agent_outside_the_list_is_404_no_such_agent_on_the_route_and_the_card() {
    let w = world().await;
    let key = w
        .key(LimitsSpec {
            entries: Some(vec![agent("weather"), server("alpha")]),
            ..LimitsSpec::default()
        })
        .await;
    let weather_card = "/env/team/a2a/weather/.well-known/agent-card.json";
    assert_eq!(
        w.request("GET", weather_card, &key, &[], Vec::new())
            .await
            .status,
        200
    );
    assert_eq!(
        w.request("POST", "/env/team/a2a/weather", &key, &[], message())
            .await
            .status,
        200
    );
    // `news` is in the environment, and no card or call reaches it: the same
    // answer as for an agent that isn't there.
    let nobody = w
        .request("POST", "/env/team/a2a/nobody", &key, &[], message())
        .await;
    for reply in [
        w.request("GET", CARD, &key, &[], Vec::new()).await,
        w.request("POST", "/env/team/a2a/news", &key, &[], message())
            .await,
    ] {
        assert_eq!(reply.status, 404);
        assert_eq!(reply.json["message"], "no such agent");
        assert_eq!(reply.json, nobody.json);
    }
    // The same key without a list reaches it.
    let open = w.key(LimitsSpec::default()).await;
    assert_eq!(
        w.request("POST", "/env/team/a2a/news", &open, &[], message())
            .await
            .status,
        200
    );
}

// ---- removed entries ----

#[tokio::test]
async fn a_removed_entry_matches_nothing() {
    let w = world().await;
    let key = w
        .key(LimitsSpec {
            entries: Some(vec![server("alpha"), server("beta"), agent("news")]),
            ..LimitsSpec::default()
        })
        .await;
    assert_eq!(
        servers_and_tools(&w.mcp(&key).await),
        ("alpha,beta", ",alpha/*,beta/*,")
    );
    // The environment stops listing alpha and news.
    list(
        &w,
        &[
            ("beta@tools", None),
            ("gamma@tools", Some(&["read", "list"])),
        ],
        &["weather@tools"],
    )
    .await;
    assert_eq!(servers_and_tools(&w.mcp(&key).await), ("beta", ",beta/*,"));
    assert_eq!(
        w.request("GET", CARD, &key, &[], Vec::new()).await.status,
        404
    );

    // Another entry with the same name, from another source, takes alpha's
    // place: the key's limit names the entry, not the name, so it doesn't
    // inherit it.
    catalog(&w, "other", vec![mcp_entry("alpha")]).await;
    list(
        &w,
        &[
            ("alpha@other", None),
            ("beta@tools", None),
            ("gamma@tools", Some(&["read", "list"])),
        ],
        &["weather@tools", "news@tools"],
    )
    .await;
    assert_eq!(servers_and_tools(&w.mcp(&key).await), ("beta", ",beta/*,"));
    // But a key that lists the new entry reaches it.
    let theirs = w
        .key(LimitsSpec {
            entries: Some(vec![entry(EntryKind::McpServer, "other", "alpha")]),
            ..LimitsSpec::default()
        })
        .await;
    assert_eq!(
        servers_and_tools(&w.mcp(&theirs).await),
        ("alpha", ",alpha/*,")
    );

    // The old entry back in the environment: the key reaches it again.
    list(
        &w,
        &[
            ("alpha@tools", None),
            ("beta@tools", None),
            ("gamma@tools", Some(&["read", "list"])),
        ],
        &["weather@tools", "news@tools"],
    )
    .await;
    assert_eq!(
        w.request("GET", CARD, &key, &[], Vec::new()).await.status,
        200
    );
    let reply = w.mcp(&key).await;
    assert_eq!(header(&reply, "x-sekisho-mcp-tools"), ",alpha/*,beta/*,");
}

#[test]
fn an_entry_not_listed_is_never_reached_by_a_pure_reach() {
    let a = Uuid::new_v4();
    let b = Uuid::new_v4();
    let limits = sekisho_core::key_limits::KeyLimits {
        entries: Some(vec![a, Uuid::new_v4()]),
        ..Default::default()
    };
    let result = reach(
        Some(&limits),
        &[
            Reachable {
                target: "a",
                entry: a,
                env_tools: None,
            },
            Reachable {
                target: "b",
                entry: b,
                env_tools: None,
            },
        ],
    );
    assert_eq!(tools_header(&result), ",a/*,");
    // A session is never narrowed, a key with no list of servers or tools
    // isn't either.
    let all = reach(
        None,
        &[Reachable {
            target: "a",
            entry: a,
            env_tools: None,
        }],
    );
    assert!(all.unlimited);
    assert_eq!(tools_header(&all), ",*,");
    let models_only = sekisho_core::key_limits::KeyLimits {
        models: Some(Vec::new()),
        ..Default::default()
    };
    assert!(reach(Some(&models_only), &[]).unlimited);
}

#[test]
fn creating_a_key_past_the_cap_uses_the_same_size_as_the_hook() {
    // The cap is on the header's bytes: one more byte than allowed is over.
    assert_eq!(MAX_TOOLS_HEADER, 64 * 1024);
    let big = Reach {
        unlimited: false,
        servers: [(
            "s".to_owned(),
            Tools::Only(
                (0..600)
                    .map(|i| format!("{i:04}{}", "t".repeat(120)))
                    .collect(),
            ),
        )]
        .into_iter()
        .collect(),
    };
    assert!(tools_header(&big).len() > MAX_TOOLS_HEADER);
}
