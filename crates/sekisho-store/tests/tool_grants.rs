//! Agents start read-only (D339, D340, D346): what probes record of a
//! server's tools, the ratchet, grants that the owner approves, and what is
//! fresh, stale or gone.

mod common;

use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{
    A2aAgentSpec, CheckedEntry, EntrySpec, McpRuntime, McpServerSpec, ServerInstructions, SignIn,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::audit::AuditContext;
use sekisho_core::formats::ProviderKind;
use sekisho_core::key_limits::MAX_TOOLS_HEADER;
use sekisho_core::names::{AgentName, EnvName, GroupName, ModelName, ProviderName};
use sekisho_core::secret_box::SecretBox;
use sekisho_store::{
    Agent, Decided, EntryKey, EnvironmentSpec, FieldError, FoundEntry, GrantState, NewModel,
    NewProvider, NewSource, StoreError, SyncFound, SyncOutcome, SyncRecord, ToolDef,
};
use sekisho_testkit::TestStore;
use sekisho_testkit::audit::of;
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

const URL: &str = "https://mcp.example.com/alpha";

fn env() -> EnvName {
    EnvName::parse("team").unwrap()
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

/// A tool as a server lists it: `read_only` says so in its annotations, and
/// `version` is in its description.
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
    sb: SecretBox,
    admin: Uuid,
    /// Owns every entry of `tools`.
    owen: Uuid,
    /// Asks for tools for the agent.
    ada: Uuid,
    bot: Agent,
    alpha: Uuid,
}

async fn add_source(w: &TestStore, sb: &SecretBox, name: &str, admin: Uuid) {
    w.add_source(
        sb,
        NewSource {
            name: SourceName::parse(name).unwrap(),
            kind: SourceKind::Catalog,
            url: SourceUrl::parse(&format!("https://git.example.com/{name}.git"), false).unwrap(),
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
}

async fn sync(w: &TestStore, sb: &SecretBox, source: &str, commit: &str, entries: Vec<FoundEntry>) {
    let now = OffsetDateTime::now_utc();
    w.record_sync(
        sb,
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

/// The source `tools` has `alpha` and `beta` and the agent `weather`; `team`
/// lists them. `report-bot` is in the group `bots`, which `team` admits.
async fn world() -> World {
    let (store, sb) = common::store().await;
    let admin = common::admin(&store).await;
    let owen = common::person(&store, "owen@example.com", &["eng"]).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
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
    store
        .create_model(
            NewModel {
                name: ModelName::parse("gpt-5").unwrap(),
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
    add_source(&store, &sb, "tools", admin).await;
    sync(
        &store,
        &sb,
        "tools",
        "c1",
        vec![
            mcp_entry("alpha"),
            mcp_entry("beta"),
            a2a_entry("weather", "1.0.0"),
        ],
    )
    .await;
    for name in ["alpha", "beta"] {
        store
            .set_entry_owner(&server(name), owen, &AuditContext::system())
            .await
            .unwrap();
    }
    store
        .set_entry_owner(
            &entry(EntryKind::A2aAgent, "weather"),
            owen,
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
    store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into(), "bots".into()],
                models: vec![ModelName::parse("gpt-5").unwrap()],
                mcp_servers: ["alpha", "beta"]
                    .iter()
                    .map(|name| McpServerUse {
                        server: EntryRef::parse(&format!("{name}@tools")).unwrap(),
                        tools: None,
                        scopes: None,
                    })
                    .collect(),
                a2a_agents: vec![EntryRef::parse("weather@tools").unwrap()],
                ..EnvironmentSpec::new(env())
            },
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let alpha = id_of(&store, &server("alpha")).await;
    World {
        store,
        sb,
        admin,
        owen,
        ada,
        bot,
        alpha,
    }
}

async fn id_of(store: &TestStore, key: &EntryKey) -> Uuid {
    sqlx::query_scalar(
        "select e.id from catalog_entries e join catalog_sources s on s.id = e.source_id \
         where e.kind = $1 and s.name = $2 and e.name = $3",
    )
    .bind(key.kind.as_str())
    .bind(key.source.as_str())
    .bind(key.name.as_str())
    .fetch_one(store.pool())
    .await
    .unwrap()
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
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

impl World {
    async fn probe(&self, tools: &[ToolDef]) {
        self.store
            .record_probe(self.alpha, URL, tools, now(), &AuditContext::system())
            .await
            .unwrap();
    }

    async fn request(&self, tools: &[&str]) {
        let tools: Vec<String> = tools.iter().map(|t| (*t).to_owned()).collect();
        self.store
            .request_grants(
                &self.bot.name,
                &server("alpha"),
                &tools,
                self.ada,
                now(),
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }

    async fn approve(&self, tool: &str, by: Uuid, admin: bool) -> Decided {
        self.store
            .approve_grant(
                &self.bot.name,
                &server("alpha"),
                tool,
                by,
                admin,
                now(),
                &AuditContext::system(),
            )
            .await
            .unwrap()
    }

    /// What the bot reaches on alpha.
    async fn reached(&self) -> Vec<String> {
        self.store
            .tool_access()
            .await
            .unwrap()
            .tools_of(self.bot.id, self.alpha, URL)
            .into_iter()
            .collect()
    }
}

// ---- the default and the ratchet ----

#[tokio::test]
async fn a_server_never_probed_reaches_nothing() {
    let w = world().await;
    assert!(w.reached().await.is_empty());
    assert!(w.store.probed_tools(w.alpha).await.unwrap().is_empty());
}

#[tokio::test]
async fn only_read_only_tools_are_in_the_default_and_the_first_is_recorded_once() {
    let w = world().await;
    let tools = [tool("read", true, 1), tool("write", false, 1)];
    w.probe(&tools).await;
    w.probe(&tools).await;
    assert_eq!(w.reached().await, ["read"]);
    let first = of(w.store.pool(), "tool.first_seen_read_only").await;
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(first[0].detail()["tools"], json!(["read"]));
    // A probe at another URL gives nothing at this one.
    let access = w.store.tool_access().await.unwrap();
    assert!(
        access
            .tools_of(w.bot.id, w.alpha, "https://elsewhere.example.com")
            .is_empty()
    );
}

#[tokio::test]
async fn a_tool_once_not_read_only_never_rejoins_the_default() {
    let w = world().await;
    w.probe(&[tool("read", true, 1), tool("later", true, 1)])
        .await;
    assert_eq!(w.reached().await, ["later", "read"]);
    // It turns out not to be read-only.
    w.probe(&[tool("read", true, 1), tool("later", false, 1)])
        .await;
    assert_eq!(w.reached().await, ["read"]);
    // The server says read-only again: the ratchet holds.
    w.probe(&[tool("read", true, 1), tool("later", true, 1)])
        .await;
    assert_eq!(w.reached().await, ["read"]);
    let seen = w.store.probed_tools(w.alpha).await.unwrap();
    let later = seen.iter().find(|t| t.name == "later").unwrap();
    assert!(later.read_only && later.ever_not_read_only);
}

#[tokio::test]
async fn a_tool_that_vanished_is_reached_by_no_one() {
    let w = world().await;
    w.probe(&[tool("read", true, 1), tool("other", true, 1)])
        .await;
    w.probe(&[tool("read", true, 1)]).await;
    assert_eq!(w.reached().await, ["read"]);
    // It is kept, marked absent, and comes back when listed again.
    let seen = w.store.probed_tools(w.alpha).await.unwrap();
    assert!(!seen.iter().find(|t| t.name == "other").unwrap().present);
    w.probe(&[tool("read", true, 1), tool("other", true, 1)])
        .await;
    assert_eq!(w.reached().await, ["other", "read"]);
}

#[tokio::test]
async fn a_probe_that_lists_a_name_twice_stores_nothing() {
    let w = world().await;
    let err = w
        .store
        .record_probe(
            w.alpha,
            URL,
            &[tool("read", true, 1), tool("read", true, 2)],
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["tools"]);
    assert!(w.store.probed_tools(w.alpha).await.unwrap().is_empty());
    assert!(w.reached().await.is_empty());
}

// ---- grants ----

#[tokio::test]
async fn a_grant_needs_the_owners_or_an_admins_approval() {
    let w = world().await;
    w.probe(&[
        tool("read", true, 1),
        tool("write", false, 1),
        tool("drop", false, 1),
    ])
    .await;
    w.request(&["write", "drop"]).await;
    assert_eq!(of(w.store.pool(), "tool_grant.requested").await.len(), 2);
    // Asking gives nothing.
    assert_eq!(w.reached().await, ["read"]);
    let pending = w.store.pending_grants(None).await.unwrap();
    assert_eq!(pending.len(), 2);
    assert!(pending.iter().all(|g| g.state == GrantState::Requested));

    // A person who isn't the owner can't, nor can a person who asked for it.
    let eve = common::person(&w.store, "eve@example.com", &["eng"]).await;
    assert_eq!(w.approve("write", eve, false).await, Decided::NotOwner);
    assert_eq!(w.approve("write", w.ada, false).await, Decided::NotOwner);
    assert_eq!(w.reached().await, ["read"]);

    // The owner can.
    let Decided::Done(grant) = w.approve("write", w.owen, false).await else {
        panic!("the owner could not approve");
    };
    assert_eq!(grant.state, GrantState::Approved);
    assert_eq!(grant.approved_by, Some(w.owen));
    assert!(!grant.stale);
    assert_eq!(w.reached().await, ["read", "write"]);
    // An admin can, too.
    assert!(matches!(
        w.approve("drop", w.admin, true).await,
        Decided::Done(_)
    ));
    assert_eq!(w.reached().await, ["drop", "read", "write"]);
    let approved = of(w.store.pool(), "tool_grant.approved").await;
    assert_eq!(approved.len(), 2);
    assert!(approved.iter().all(|row| !row.text.contains("digest")));
}

#[tokio::test]
async fn a_requester_cannot_approve_their_own_request() {
    let w = world().await;
    w.probe(&[tool("write", false, 1)]).await;
    // The owner asks, and can't approve what they asked for.
    w.store
        .request_grants(
            &w.bot.name,
            &server("alpha"),
            &["write".to_owned()],
            w.owen,
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(w.approve("write", w.owen, false).await, Decided::OwnRequest);
    assert!(w.reached().await.is_empty());
    // Another admin can; so can an admin who asked, as they hold every level.
    assert!(matches!(
        w.approve("write", w.admin, true).await,
        Decided::Done(_)
    ));
}

#[tokio::test]
async fn approval_stores_the_definition_seen_then_and_a_change_makes_it_stale_until_approved_again()
{
    let w = world().await;
    w.probe(&[tool("write", false, 1)]).await;
    w.request(&["write"]).await;
    w.approve("write", w.owen, false).await;
    assert_eq!(w.reached().await, ["write"]);

    // The server changes the tool's description.
    w.probe(&[tool("write", false, 2)]).await;
    assert!(w.reached().await.is_empty());
    let grants = w.store.grants(&w.bot.name).await.unwrap();
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].state, GrantState::Approved);
    assert!(grants[0].stale);
    assert_eq!(of(w.store.pool(), "tool_grant.stale").await.len(), 1);
    // A later probe of the same definition doesn't say it again.
    w.probe(&[tool("write", false, 2)]).await;
    assert_eq!(of(w.store.pool(), "tool_grant.stale").await.len(), 1);

    // Asking again puts it among those waiting; approval makes it fresh for
    // the definition seen now.
    w.request(&["write"]).await;
    let pending = w.store.pending_grants(Some(w.owen)).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].description, "write v2");
    assert!(w.reached().await.is_empty());
    w.approve("write", w.owen, false).await;
    assert_eq!(w.reached().await, ["write"]);
    assert!(!w.store.grants(&w.bot.name).await.unwrap()[0].stale);
}

/// `write` v1 as its server lists it, with `title`.
fn titled(title: &str) -> ToolDef {
    ToolDef::from_json(&json!({
        "name": "write",
        "title": title,
        "description": "write v1",
        "inputSchema": {"type": "object"},
        "annotations": {"readOnlyHint": false},
    }))
    .unwrap()
}

#[tokio::test]
async fn a_grant_goes_stale_when_only_the_tools_title_changes() {
    let w = world().await;
    w.probe(&[titled("Write a file")]).await;
    w.request(&["write"]).await;
    w.approve("write", w.owen, false).await;
    assert_eq!(w.reached().await, ["write"]);
    w.probe(&[titled("Read a file")]).await;
    assert!(w.reached().await.is_empty());
    assert!(w.store.grants(&w.bot.name).await.unwrap()[0].stale);
}

/// The digest releases before issue #73 stored for [`titled`], whatever its
/// title: SHA-256 of its name, description, input schema and annotations,
/// computed outside Sekisho.
const BEFORE_73: &str = "cb18caceb5b67e7d633e120a110bd41e9877ff26d58ec9a6f3645ebc2b51458c";

impl World {
    /// Makes the tool and its approval what an earlier release left.
    async fn as_before_73(&self) {
        for sql in [
            "update mcp_tools set digest = decode($1, 'hex') where tool = 'write'",
            "update agent_tool_grants set approved_digest = decode($1, 'hex') \
             where tool = 'write'",
        ] {
            let done = sqlx::query(sql)
                .bind(BEFORE_73)
                .execute(self.store.pool())
                .await
                .unwrap();
            assert_eq!(done.rows_affected(), 1);
        }
    }
}

#[tokio::test]
async fn an_unchanged_tool_keeps_its_grant_through_the_upgrade() {
    let w = world().await;
    w.probe(&[titled("Write a file")]).await;
    w.request(&["write"]).await;
    w.approve("write", w.owen, false).await;
    w.as_before_73().await;
    // Before the first probe after the upgrade, and after it.
    assert_eq!(w.reached().await, ["write"]);
    w.probe(&[titled("Write a file")]).await;
    assert_eq!(w.reached().await, ["write"]);
    let grant = w.store.grants(&w.bot.name).await.unwrap().remove(0);
    assert!(!grant.stale);
    assert_eq!(grant.approved_by, Some(w.owen));
    assert_ne!(grant.digest, BEFORE_73);
    assert!(of(w.store.pool(), "tool_grant.stale").await.is_empty());
    // The approval now names another digest, so that is on record, once.
    w.probe(&[titled("Write a file")]).await;
    let carried = of(w.store.pool(), "tool_grant.carried_over").await;
    assert_eq!(carried.len(), 1, "{carried:?}");
    assert!(carried[0].text.contains(BEFORE_73), "{carried:?}");
    assert!(carried[0].text.contains(&grant.digest), "{carried:?}");
    // From here on, a title alone ends it.
    w.probe(&[titled("Read a file")]).await;
    assert!(w.reached().await.is_empty());
}

#[tokio::test]
async fn a_tool_that_changed_during_the_upgrade_loses_its_grant() {
    let w = world().await;
    w.probe(&[titled("Write a file")]).await;
    w.request(&["write"]).await;
    w.approve("write", w.owen, false).await;
    w.as_before_73().await;
    w.probe(&[tool("write", false, 2)]).await;
    assert!(w.reached().await.is_empty());
    // The definition that was approved comes back: what an earlier release
    // didn't look at may be another by now, so it isn't taken for the same.
    w.probe(&[titled("Write a file")]).await;
    assert!(w.reached().await.is_empty());
    assert!(
        of(w.store.pool(), "tool_grant.carried_over")
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn a_tool_missing_at_the_first_probe_after_the_upgrade_needs_a_new_approval() {
    let w = world().await;
    w.probe(&[titled("Write a file")]).await;
    w.request(&["write"]).await;
    w.approve("write", w.owen, false).await;
    w.as_before_73().await;
    w.probe(&[]).await;
    // It comes back with another title, which no release had looked at.
    w.probe(&[titled("Read a file")]).await;
    assert!(w.reached().await.is_empty());
    assert!(
        of(w.store.pool(), "tool_grant.carried_over")
            .await
            .is_empty()
    );
    assert_eq!(w.store.pending_grants(None).await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_grant_stale_before_the_upgrade_stays_stale() {
    let w = world().await;
    w.probe(&[titled("Write a file")]).await;
    w.request(&["write"]).await;
    w.approve("write", w.owen, false).await;
    w.as_before_73().await;
    sqlx::query(
        "update agent_tool_grants set approved_digest = sha256('another') where tool = 'write'",
    )
    .execute(w.store.pool())
    .await
    .unwrap();
    assert!(w.reached().await.is_empty());
    w.probe(&[titled("Write a file")]).await;
    assert!(w.reached().await.is_empty());
    assert!(
        of(w.store.pool(), "tool_grant.carried_over")
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn a_stale_grant_waits_for_the_owner_while_the_tool_is_there() {
    let w = world().await;
    w.probe(&[titled("Write a file")]).await;
    w.request(&["write"]).await;
    w.approve("write", w.owen, false).await;
    assert!(w.store.pending_grants(None).await.unwrap().is_empty());
    w.probe(&[titled("Read a file")]).await;
    let waiting = w.store.pending_grants(Some(w.owen)).await.unwrap();
    assert_eq!(waiting.len(), 1);
    assert!(waiting[0].stale);
    assert!(
        w.store
            .pending_grants(Some(w.ada))
            .await
            .unwrap()
            .is_empty()
    );
    // One the server no longer lists can't be approved, so it isn't asked.
    w.probe(&[]).await;
    assert!(w.store.pending_grants(None).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_tool_that_vanished_cannot_be_granted_and_a_grant_on_it_waits() {
    let w = world().await;
    w.probe(&[tool("write", false, 1), tool("gone", false, 1)])
        .await;
    w.request(&["write"]).await;
    w.approve("write", w.owen, false).await;
    w.probe(&[tool("gone", false, 1)]).await;
    // The approved grant reaches nothing while the tool is away.
    assert!(w.reached().await.is_empty());
    assert!(w.store.grants(&w.bot.name).await.unwrap()[0].stale);
    // Nobody can ask for a tool that isn't listed now.
    let err = w
        .store
        .request_grants(
            &w.bot.name,
            &server("alpha"),
            &["write".to_owned(), "never-seen".to_owned()],
            w.ada,
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["tools", "tools"]);
    // When it returns as it was, the approval holds again.
    w.probe(&[tool("write", false, 1), tool("gone", false, 1)])
        .await;
    assert_eq!(w.reached().await, ["write"]);
}

#[tokio::test]
async fn what_cannot_be_asked_for_is_refused() {
    let w = world().await;
    w.probe(&[tool("read", true, 1), tool("write", false, 1)])
        .await;
    let ask = |entry: EntryKey, tools: &[&str]| {
        let tools: Vec<String> = tools.iter().map(|t| (*t).to_owned()).collect();
        let store = &w.store;
        let agent = w.bot.name.clone();
        let ada = w.ada;
        async move {
            store
                .request_grants(&agent, &entry, &tools, ada, now(), &AuditContext::system())
                .await
        }
    };
    // Read-only already, the star on a server, nothing at all and a name the
    // header can't carry.
    for tools in [&["read"][..], &["*"], &[], &["a,b"], &["a/b"]] {
        let err = ask(server("alpha"), tools).await.unwrap_err();
        assert!(matches!(err, StoreError::Validation(_)), "{tools:?}");
    }
    // An A2A agent is granted whole.
    let weather = entry(EntryKind::A2aAgent, "weather");
    assert!(ask(weather.clone(), &["write"]).await.is_err());
    assert!(ask(weather.clone(), &["*"]).await.is_ok());
    // An entry that is another agent's address isn't for agents to call.
    w.store
        .set_agent_link(
            &AgentName::parse("report-bot").unwrap(),
            Some(&weather),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.store
        .revoke_grant(&w.bot.name, &weather, "*", &AuditContext::system())
        .await
        .unwrap();
    assert!(ask(weather, &["*"]).await.is_err());
    // An entry that doesn't exist.
    assert!(matches!(
        ask(server("nowhere"), &["write"]).await,
        Err(StoreError::NotFound)
    ));
}

#[tokio::test]
async fn an_a2a_grant_is_for_the_revision_approved() {
    let w = world().await;
    let weather = entry(EntryKind::A2aAgent, "weather");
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
    assert!(
        !w.store
            .tool_access()
            .await
            .unwrap()
            .may_call(w.bot.id, w.id_of_weather().await)
    );
    let done = w
        .store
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
    assert!(matches!(done, Decided::Done(_)));
    let id = w.id_of_weather().await;
    assert!(w.store.tool_access().await.unwrap().may_call(w.bot.id, id));

    // A new revision of the entry stops it until it is approved again.
    sync(
        &w.store,
        &w.sb,
        "tools",
        "c2",
        vec![
            mcp_entry("alpha"),
            mcp_entry("beta"),
            a2a_entry("weather", "2.0.0"),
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
    assert!(!w.store.tool_access().await.unwrap().may_call(w.bot.id, id));
    assert!(w.store.grants(&w.bot.name).await.unwrap()[0].stale);
    // It waits for the owner to approve the new revision.
    let waiting = w.store.pending_grants(None).await.unwrap();
    assert!(waiting.len() == 1 && waiting[0].tool == "*" && waiting[0].stale);
    // The grant going stale is one record, once (D345).
    let stale = of(w.store.pool(), "tool_grant.stale").await;
    assert_eq!(stale.len(), 1, "{stale:?}");
    let details = stale[0].detail();
    assert_eq!(details["tool"], "*");
    assert_eq!(details["entry"], "a2a-agents/tools/weather");
    assert_eq!(stale[0].target_id, Some(w.bot.id.to_string()));
    assert_eq!(stale[0].target_name, Some(w.bot.name.to_string()));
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
    assert!(w.store.tool_access().await.unwrap().may_call(w.bot.id, id));

    // A sync that changes nothing says nothing; a revision that changes a
    // fresh grant's agent is announced; one that changes a grant already
    // stale is not announced again.
    for (commit, version, stale_events) in
        [("c3", "2.0.0", 1), ("c4", "3.0.0", 2), ("c5", "4.0.0", 2)]
    {
        sync(
            &w.store,
            &w.sb,
            "tools",
            commit,
            vec![
                mcp_entry("alpha"),
                mcp_entry("beta"),
                a2a_entry("weather", version),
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
        assert_eq!(
            of(w.store.pool(), "tool_grant.stale").await.len(),
            stale_events,
            "after {commit}"
        );
    }
    assert!(!w.store.tool_access().await.unwrap().may_call(w.bot.id, id));
}

impl World {
    async fn id_of_weather(&self) -> Uuid {
        id_of(&self.store, &entry(EntryKind::A2aAgent, "weather")).await
    }
}

#[tokio::test]
async fn a_server_that_moved_asks_for_approval_again() {
    let w = world().await;
    w.probe(&[tool("read", true, 1), tool("write", false, 1)])
        .await;
    w.request(&["write"]).await;
    w.approve("write", w.owen, false).await;
    assert_eq!(w.reached().await, ["read", "write"]);
    // The same tools at another address: what the owner approved was the
    // server at the first.
    let moved = "https://mcp.example.com/elsewhere";
    w.store
        .record_probe(
            w.alpha,
            moved,
            &[tool("read", true, 1), tool("write", false, 1)],
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let access = w.store.tool_access().await.unwrap();
    assert!(access.tools_of(w.bot.id, w.alpha, URL).is_empty());
    assert_eq!(
        access
            .tools_of(w.bot.id, w.alpha, moved)
            .into_iter()
            .collect::<Vec<_>>(),
        ["read"]
    );
    let grants = w.store.grants(&w.bot.name).await.unwrap();
    assert_eq!(grants[0].state, GrantState::Requested);
    assert_eq!(of(w.store.pool(), "tool_grant.stale").await.len(), 1);
}

#[tokio::test]
async fn refusing_and_revoking_take_a_grant_away() {
    let w = world().await;
    w.probe(&[tool("write", false, 1), tool("drop", false, 1)])
        .await;
    w.request(&["write", "drop"]).await;
    w.approve("write", w.owen, false).await;
    w.approve("drop", w.owen, false).await;
    assert_eq!(w.reached().await, ["drop", "write"]);

    // The owner changes their mind about one; an admin takes the other away.
    let key = server("alpha");
    let done = w
        .store
        .refuse_grant(
            &w.bot.name,
            &key,
            "write",
            w.owen,
            false,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert!(matches!(done, Decided::Done(g) if g.state == GrantState::Refused));
    let eve = common::person(&w.store, "eve@example.com", &["eng"]).await;
    assert_eq!(
        w.store
            .refuse_grant(
                &w.bot.name,
                &key,
                "drop",
                eve,
                false,
                &AuditContext::system()
            )
            .await
            .unwrap(),
        Decided::NotOwner
    );
    w.store
        .revoke_grant(&w.bot.name, &key, "drop", &AuditContext::system())
        .await
        .unwrap();
    assert!(w.reached().await.is_empty());
    assert_eq!(of(w.store.pool(), "tool_grant.refused").await.len(), 1);
    assert_eq!(of(w.store.pool(), "tool_grant.revoked").await.len(), 1);
    assert!(matches!(
        w.store
            .revoke_grant(&w.bot.name, &key, "drop", &AuditContext::system())
            .await,
        Err(StoreError::NotFound)
    ));
    // A refused tool can be asked for again.
    w.request(&["write"]).await;
    assert_eq!(
        w.store.grants(&w.bot.name).await.unwrap()[0].state,
        GrantState::Requested
    );
}

#[tokio::test]
async fn pending_grants_are_the_owners_own_and_an_admins_all() {
    let w = world().await;
    w.probe(&[tool("write", false, 1)]).await;
    w.store
        .record_probe(
            id_of(&w.store, &server("beta")).await,
            "https://mcp.example.com/beta",
            &[tool("send", false, 1)],
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let kim = common::person(&w.store, "kim@example.com", &["eng"]).await;
    w.store
        .set_entry_owner(&server("beta"), kim, &AuditContext::system())
        .await
        .unwrap();
    w.request(&["write"]).await;
    w.store
        .request_grants(
            &w.bot.name,
            &server("beta"),
            &["send".to_owned()],
            w.ada,
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let tools = |grants: Vec<sekisho_store::Grant>| -> Vec<String> {
        grants.into_iter().map(|g| g.tool).collect()
    };
    assert_eq!(
        tools(w.store.pending_grants(Some(w.owen)).await.unwrap()),
        ["write"]
    );
    assert_eq!(
        tools(w.store.pending_grants(Some(kim)).await.unwrap()),
        ["send"]
    );
    assert!(
        w.store
            .pending_grants(Some(w.ada))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(w.store.pending_grants(None).await.unwrap().len(), 2);
}

#[tokio::test]
async fn grants_and_tools_are_removed_with_the_entry() {
    let w = world().await;
    // An entry in a source nothing lists, so it can go.
    add_source(&w.store, &w.sb, "scrap", w.admin).await;
    sync(&w.store, &w.sb, "scrap", "c1", vec![mcp_entry("junk")]).await;
    let junk = EntryKey {
        kind: EntryKind::McpServer,
        source: SourceName::parse("scrap").unwrap(),
        name: EntryName::parse("junk").unwrap(),
    };
    let id = id_of(&w.store, &junk).await;
    w.store
        .record_probe(
            id,
            "https://mcp.example.com/junk",
            &[tool("write", false, 1)],
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.store
        .request_grants(
            &w.bot.name,
            &junk,
            &["write".to_owned()],
            w.ada,
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(w.store.grants(&w.bot.name).await.unwrap().len(), 1);
    w.store
        .delete_source(
            &SourceName::parse("scrap").unwrap(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert!(w.store.grants(&w.bot.name).await.unwrap().is_empty());
    assert!(w.store.probed_tools(id).await.unwrap().is_empty());
    let left: i64 = sqlx::query_scalar("select count(*) from mcp_tool_probes where entry_id = $1")
        .bind(id)
        .fetch_one(w.store.pool())
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn an_agent_without_a_grant_gets_nothing_beyond_the_default() {
    let w = world().await;
    w.probe(&[tool("read", true, 1), tool("write", false, 1)])
        .await;
    let other = w
        .store
        .create_agent(
            &AgentName::parse("other-bot").unwrap(),
            "",
            w.ada,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.request(&["write"]).await;
    w.approve("write", w.owen, false).await;
    let access = w.store.tool_access().await.unwrap();
    assert_eq!(
        access
            .tools_of(other.id, w.alpha, URL)
            .into_iter()
            .collect::<Vec<_>>(),
        ["read"]
    );
    // Nothing at all for one that was never in it.
    assert!(
        access
            .tools_of(Uuid::new_v4(), Uuid::new_v4(), URL)
            .is_empty()
    );
}

#[tokio::test]
async fn the_snapshot_carries_the_probes_and_the_grants() {
    let w = world().await;
    w.probe(&[tool("read", true, 1), tool("write", false, 1)])
        .await;
    w.request(&["write"]).await;
    w.approve("write", w.owen, false).await;
    let snapshot = w.store.auth_snapshot(now()).await.unwrap();
    assert_eq!(
        snapshot
            .tool_access
            .tools_of(w.bot.id, w.alpha, URL)
            .into_iter()
            .collect::<Vec<_>>(),
        ["read", "write"]
    );
}

/// What a call's record names: the grant and the definition approved, and for
/// a tool in the default its definition alone (D365).
#[tokio::test]
async fn a_calls_grant_and_definition_can_be_told() {
    let w = world().await;
    let (read, write) = (tool("read", true, 1), tool("write", false, 1));
    w.probe(&[read, write]).await;
    w.request(&["write"]).await;
    let told = async |tool: &str| {
        let access = w.store.tool_access().await.unwrap();
        access.granted_by(w.bot.id, w.alpha, URL, tool)
    };
    let digest = async |tool: &str| -> [u8; 32] {
        let bytes: Vec<u8> =
            sqlx::query_scalar("select digest from mcp_tools where entry_id = $1 and tool = $2")
                .bind(w.alpha)
                .bind(tool)
                .fetch_one(w.store.pool())
                .await
                .unwrap();
        bytes.try_into().unwrap()
    };
    assert_eq!(told("write").await, (None, None), "not approved yet");
    w.approve("write", w.owen, false).await;
    assert_eq!(told("read").await, (None, Some(digest("read").await)));
    let (grant, definition) = told("write").await;
    assert!(grant.is_some());
    assert_eq!(definition, Some(digest("write").await));
    assert_eq!(told("other").await, (None, None));
    let access = w.store.tool_access().await.unwrap();
    assert_eq!(
        access.granted_by(w.bot.id, w.alpha, "https://moved.example.com", "write"),
        (None, None)
    );

    // Approved again for a new definition: the same grant, the new digest.
    w.probe(&[tool("read", true, 1), tool("write", false, 2)])
        .await;
    assert_eq!(told("write").await, (None, None), "stale");
    w.request(&["write"]).await;
    w.approve("write", w.owen, false).await;
    let (again, new) = told("write").await;
    assert_eq!(again, grant);
    assert_eq!(new, Some(digest("write").await));
    assert_ne!(new, definition);
}

// ---- who is probed ----

#[tokio::test]
async fn probes_are_claimed_once_per_interval() {
    let w = world().await;
    let t0 = now();
    let every = Duration::minutes(10);
    let due = w.store.claim_tool_probes(t0, every).await.unwrap();
    // In no particular order (they are kept by ID).
    let mut names: Vec<String> = due.iter().map(|t| t.entry.name.to_string()).collect();
    names.sort();
    assert_eq!(names, ["alpha", "beta"]);
    assert!(due.iter().any(|t| t.url == URL));
    // Not again until the interval has passed.
    assert!(
        w.store
            .claim_tool_probes(t0 + Duration::minutes(5), every)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        w.store
            .claim_tool_probes(t0 + Duration::minutes(11), every)
            .await
            .unwrap()
            .len(),
        2
    );
}

// ---- the cap ----

#[tokio::test]
async fn a_grant_that_would_make_a_key_s_tool_list_too_long_is_refused() {
    let w = world().await;
    w.store
        .create_agent_key(
            &w.bot.name,
            &env(),
            w.ada,
            "bot-key",
            now() + Duration::days(30),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    // 580 read-only tools of 100 characters are about 62 KiB of header.
    let name = |i: usize| format!("{i:0>100}");
    let mut tools: Vec<ToolDef> = (0..580).map(|i| tool(&name(i), true, 1)).collect();
    let writers: Vec<String> = (1000..1060).map(name).collect();
    tools.extend(writers.iter().map(|n| tool(n, false, 1)));
    w.probe(&tools).await;
    w.store
        .request_grants(
            &w.bot.name,
            &server("alpha"),
            &writers,
            w.ada,
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let mut approved = 0;
    let mut refused = 0;
    for writer in &writers {
        match w
            .store
            .approve_grant(
                &w.bot.name,
                &server("alpha"),
                writer,
                w.owen,
                false,
                now(),
                &AuditContext::system(),
            )
            .await
        {
            Ok(Decided::Done(_)) => approved += 1,
            Err(StoreError::Validation(f)) => {
                assert_eq!(f[0].field, "tool");
                assert_eq!(f[0].code, Some("key_limits"));
                refused += 1;
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(approved > 0 && refused > 0, "{approved} {refused}");
    // What was approved fits, and the refused ones are still waiting.
    let reached = w.reached().await;
    let size: usize = reached.iter().map(|t| "alpha/".len() + t.len() + 1).sum();
    assert!(size < MAX_TOOLS_HEADER, "{size}");
    let pending = w.store.pending_grants(None).await.unwrap();
    assert_eq!(pending.len(), refused);
}

#[tokio::test]
async fn a_moved_server_that_keeps_failing_is_asked_less_and_less_often() {
    let w = world().await;
    let t0 = now();
    let every = Duration::minutes(10);
    // Claim the first round, then probe `alpha` at another address than the
    // catalog says: it moved, so it is asked again after a minute, not ten.
    w.store.claim_tool_probes(t0, every).await.unwrap();
    w.store
        .record_probe(
            w.alpha,
            "https://mcp.example.com/elsewhere",
            &[tool("read", true, 1)],
            t0,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let alpha_due = async |at: OffsetDateTime| {
        w.store
            .claim_tool_probes(at, every)
            .await
            .unwrap()
            .iter()
            .any(|t| t.entry_id == w.alpha)
    };
    assert!(!alpha_due(t0 + Duration::seconds(30)).await);
    let mut at = t0 + Duration::seconds(61);
    assert!(alpha_due(at).await);
    // Each failure doubles the wait, up to the usual interval.
    for wait in [120, 240, 480, 600, 600] {
        w.store.probe_failed(w.alpha, at).await.unwrap();
        assert!(
            !alpha_due(at + Duration::seconds(wait - 1)).await,
            "{wait} s"
        );
        at += Duration::seconds(wait);
        assert!(alpha_due(at).await, "{wait} s");
    }
}

#[tokio::test]
async fn only_servers_an_environment_uses_are_probed() {
    let w = world().await;
    sync(
        &w.store,
        &w.sb,
        "tools",
        "c2",
        vec![
            mcp_entry("alpha"),
            mcp_entry("beta"),
            mcp_entry("gamma"),
            a2a_entry("weather", "1.0.0"),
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
    let due = w
        .store
        .claim_tool_probes(now(), Duration::minutes(10))
        .await
        .unwrap();
    let mut names: Vec<String> = due.iter().map(|t| t.entry.name.to_string()).collect();
    names.sort();
    // `gamma` is in the catalog and in no environment.
    assert_eq!(names, ["alpha", "beta"]);
}

#[tokio::test]
async fn an_approval_can_name_the_definition_the_owner_read() {
    let w = world().await;
    w.probe(&[tool("write", false, 1)]).await;
    w.request(&["write"]).await;
    let pending = w.store.pending_grants(Some(w.owen)).await.unwrap();
    let seen = pending[0].digest.clone();
    assert_eq!(seen.len(), 64, "{seen}");
    // The server changes the tool between the listing and the approval.
    w.probe(&[tool("write", false, 2)]).await;
    let now_digest = w.store.grants(&w.bot.name).await.unwrap()[0].digest.clone();
    assert_ne!(seen, now_digest);
    let done = w
        .store
        .approve_grant_seen(
            &w.bot.name,
            &server("alpha"),
            "write",
            w.owen,
            false,
            Some(&seen),
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(done, Decided::Changed);
    assert!(w.reached().await.is_empty());
    assert_eq!(
        w.store.grants(&w.bot.name).await.unwrap()[0].state,
        GrantState::Requested
    );
    // Named right, it is approved; the digest is case-blind.
    let done = w
        .store
        .approve_grant_seen(
            &w.bot.name,
            &server("alpha"),
            "write",
            w.owen,
            false,
            Some(&now_digest.to_uppercase()),
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert!(matches!(done, Decided::Done(_)));
    assert_eq!(w.reached().await, ["write"]);
    // A name that is not a digest is no digest.
    let err = w
        .store
        .approve_grant_seen(
            &w.bot.name,
            &server("alpha"),
            "write",
            w.owen,
            false,
            Some("not-a-digest"),
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["digest"]);
}

#[tokio::test]
async fn approving_what_is_approved_and_fresh_changes_and_says_nothing() {
    let w = world().await;
    w.probe(&[tool("write", false, 1)]).await;
    w.request(&["write"]).await;
    let first = w.approve("write", w.owen, false).await;
    let Decided::Done(first) = first else {
        panic!("{first:?}")
    };
    // Again, by an admin: nothing is re-stamped and nothing is said.
    let again = w.approve("write", w.admin, true).await;
    let Decided::Done(again) = again else {
        panic!("{again:?}")
    };
    assert_eq!(again.approved_by, Some(w.owen));
    assert_eq!(again.approved_at, first.approved_at);
    assert_eq!(of(w.store.pool(), "tool_grant.approved").await.len(), 1);
    // Revoking what is gone is not found, and says nothing more.
    w.store
        .revoke_grant(
            &w.bot.name,
            &server("alpha"),
            "write",
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let err = w
        .store
        .revoke_grant(
            &w.bot.name,
            &server("alpha"),
            "write",
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::NotFound), "{err:?}");
    assert_eq!(of(w.store.pool(), "tool_grant.revoked").await.len(), 1);
}
