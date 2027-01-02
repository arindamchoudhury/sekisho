//! What a change to a person, a group, a key, an agent, a tool grant, a
//! budget, a signing key, a provider, a model, an environment, a catalog or a
//! setting leaves in the audit store: who did it, whom or what it is about,
//! and the state before and after, written with the change itself (D177,
//! D345, D358, D377, D378).

mod common;

use std::collections::BTreeSet;
use std::future::Future;

use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::labels::Labels;
use sekisho_catalog::model::{
    A2aAgentSpec, CheckedEntry, EntrySpec, McpRuntime, McpServerSpec, ServerInstructions, SignIn,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::pins::NpmPackage;
use sekisho_catalog::source::{Folder, GitRef, SourceUrl};
use sekisho_core::agents::{AgentLevel, Subject};
use sekisho_core::audit::{Actor, AuditContext, AuditEvent, Credential, CredentialKind, Outcome};
use sekisho_core::formats::ProviderKind;
use sekisho_core::keys::hash_secret;
use sekisho_core::money::MicroUsd;
use sekisho_core::names::{AgentName, EnvName, GroupName, ModelName, ProviderName};
use sekisho_core::secret::Secret;
use sekisho_core::secret_box::SecretBox;
use sekisho_core::window::{BudgetWindow, WindowKind};
use sekisho_store::webhooks::{Attempt, EventType, NewWebhook, WebhookFormat, WebhookPatch};
use sekisho_store::{
    AdminVia, Agent, BudgetScope, Confirmation, ConnectionKey, EntryKey, EnvironmentSpec,
    FoundEntry, GitModeSettings, IssuedBy, LimitsSpec, LogLevel, McpSettings, NewBudget,
    NewConnection, NewModel, NewProvider, NewSource, PackageRegistries, ProviderCredential,
    ProviderOptions, ProviderUpdate, Retention, SourcePatch, Store, StoreError, SyncFound,
    SyncOutcome, SyncRecord, ToolDef, UserChange,
};
use sekisho_testkit::TestStore;
use sekisho_testkit::audit::{AuditRow, of, rows, rows_but_sessions};
use sekisho_testkit::keys::in_a_month;
use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use url::Url;
use uuid::Uuid;

const URL: &str = "https://mcp.example.com/alpha";
const ISSUER: &str = "https://auth.example.com";

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

/// `who` signed in with the session `s1`, from one address and browser.
fn by(id: Uuid, email: &str) -> AuditContext {
    AuditContext {
        actor: Actor::person(id, email),
        credential: Some(Credential {
            kind: CredentialKind::Session,
            id: "s1".into(),
        }),
        client_address: Some("192.0.2.7".parse().unwrap()),
        user_agent: Some("a browser".into()),
        request_id: None,
    }
}

/// The same address and browser, with nobody known.
fn nobody() -> AuditContext {
    by(Uuid::nil(), "").acting(Actor::anonymous(), None)
}

fn system() -> AuditContext {
    AuditContext::system()
}

fn env() -> EnvName {
    EnvName::parse("team").unwrap()
}

fn bot_name() -> AgentName {
    AgentName::parse("report-bot").unwrap()
}

fn group(name: &str) -> GroupName {
    GroupName::parse(name).unwrap()
}

fn entry(kind: EntryKind, name: &str) -> EntryKey {
    EntryKey {
        kind,
        source: SourceName::parse("tools").unwrap(),
        name: EntryName::parse(name).unwrap(),
    }
}

fn alpha() -> EntryKey {
    entry(EntryKind::McpServer, "alpha")
}

fn weather() -> EntryKey {
    entry(EntryKind::A2aAgent, "weather")
}

fn mcp_entry(name: &str) -> FoundEntry {
    let url = format!("https://mcp.example.com/{name}");
    server_entry(name, McpRuntime::Remote { url }, SignIn::None)
}

/// A remote server people sign in to, so that it takes scopes.
fn signed_in_entry(name: &str) -> FoundEntry {
    let url = format!("https://mcp.example.com/{name}");
    server_entry(name, McpRuntime::Remote { url }, SignIn::Auto)
}

/// A server that runs on the developer's machine: one source has its name.
fn local_entry(name: &str) -> FoundEntry {
    let runtime = McpRuntime::Npx {
        package: NpmPackage::parse_exact("pkg@1.0.0").unwrap(),
        args: Vec::new(),
    };
    server_entry(name, runtime, SignIn::Auto)
}

fn server_entry(name: &str, runtime: McpRuntime, sign_in: SignIn) -> FoundEntry {
    FoundEntry::from_checked(CheckedEntry {
        kind: EntryKind::McpServer,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::McpServer(McpServerSpec {
            description: String::new(),
            runtime,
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

fn tool(name: &str, read_only: bool, version: u32) -> ToolDef {
    ToolDef::from_json(&json!({
        "name": name,
        "description": format!("{name} v{version}"),
        "inputSchema": {"type": "object"},
        "annotations": {"readOnlyHint": read_only},
    }))
    .unwrap()
}

/// The source `tools` has the server `alpha` and the agent `weather`, both
/// Owen's; `team` is the admin's and lists them, and admits `github/eng` and
/// the group `bots`, which `report-bot` is in. Ada made the agent.
struct World {
    store: TestStore,
    sb: SecretBox,
    admin: Uuid,
    owen: Uuid,
    ada: Uuid,
    bot: Agent,
    alpha: Uuid,
    /// The admin, signed in.
    admins: AuditContext,
    adas: AuditContext,
    /// How many rows making all this wrote.
    made: usize,
}

async fn sync(w: &TestStore, sb: &SecretBox, commit: &str, entries: Vec<FoundEntry>) {
    let now = now();
    w.record_sync(
        sb,
        &SourceName::parse("tools").unwrap(),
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
        &system(),
    )
    .await
    .unwrap();
}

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
            &system(),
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
            &system(),
        )
        .await
        .unwrap();
    store
        .add_source(
            &sb,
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
            &system(),
        )
        .await
        .unwrap();
    let found = vec![mcp_entry("alpha"), a2a_entry("weather", "1.0.0")];
    sync(&store, &sb, "c1", found).await;
    for key in [alpha(), weather()] {
        store.set_entry_owner(&key, owen, &system()).await.unwrap();
    }
    let bot = store
        .create_agent(&bot_name(), "", ada, &system())
        .await
        .unwrap();
    store.create_group(&group("bots"), &system()).await.unwrap();
    store
        .add_member(&group("bots"), &bot.id, &system())
        .await
        .unwrap();
    store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into(), "bots".into()],
                models: vec![ModelName::parse("gpt-5").unwrap()],
                mcp_servers: vec![McpServerUse {
                    server: EntryRef::parse("alpha@tools").unwrap(),
                    tools: None,
                    scopes: None,
                }],
                a2a_agents: vec![EntryRef::parse("weather@tools").unwrap()],
                ..EnvironmentSpec::new(env())
            },
            admin,
            &system(),
        )
        .await
        .unwrap();
    let id = sqlx::query_scalar("select id from catalog_entries where name = 'alpha'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    let made = rows(store.pool()).await.len();
    World {
        store,
        sb,
        admin,
        owen,
        ada,
        bot,
        alpha: id,
        admins: by(admin, "admin@example.com"),
        adas: by(ada, "ada@example.com"),
        made,
    }
}

impl World {
    /// What was recorded since the world was made, or since `after` rows.
    async fn since(&self, after: usize) -> Vec<AuditRow> {
        rows(self.store.pool()).await.split_off(after)
    }

    async fn count(&self) -> usize {
        rows(self.store.pool()).await.len()
    }

    async fn key(&self, name: &str) -> sekisho_store::EnvKey {
        self.store
            .create_key(&env(), self.ada, name, in_a_month(), &self.adas)
            .await
            .unwrap()
            .0
    }

    async fn agent_key(&self, name: &str) -> sekisho_store::EnvKey {
        let expires = now() + Duration::days(30);
        self.store
            .create_agent_key(&bot_name(), &env(), self.ada, name, expires, &self.adas)
            .await
            .unwrap()
            .0
    }

    async fn probe(&self, tools: &[ToolDef]) {
        self.store
            .record_probe(self.alpha, URL, tools, now(), &system())
            .await
            .unwrap();
    }

    async fn request(&self, tools: &[&str]) {
        let tools: Vec<String> = tools.iter().map(|t| (*t).to_owned()).collect();
        self.store
            .request_grants(&bot_name(), &alpha(), &tools, self.ada, now(), &self.adas)
            .await
            .unwrap();
    }

    async fn approve(&self, entry: &EntryKey, tool: &str) {
        self.store
            .approve_grant(
                &bot_name(),
                entry,
                tool,
                self.admin,
                true,
                now(),
                &self.admins,
            )
            .await
            .unwrap();
    }
}

async fn one(store: &Store, event: &str) -> AuditRow {
    let mut rows = of(store.pool(), event).await;
    assert_eq!(rows.len(), 1, "{event}: {rows:#?}");
    rows.remove(0)
}

/// The names of the events of `rows`, in order.
fn names(rows: &[AuditRow]) -> Vec<&str> {
    rows.iter().map(|r| r.event.as_str()).collect()
}

/// Who acted, by kind and ID, and from where.
fn acted(row: &AuditRow, kind: &str, id: Option<Uuid>) {
    assert_eq!(row.actor_kind, kind, "{row:#?}");
    assert_eq!(row.actor_id, id, "{row:#?}");
    let address = (kind != "system").then_some("192.0.2.7");
    assert_eq!(row.client_address.as_deref(), address, "{row:#?}");
    assert_eq!(row.outcome, "success");
}

/// Whom or what the row is about.
fn about(row: &AuditRow, kind: &str, id: impl ToString, name: &str) {
    assert_eq!(row.target_kind.as_deref(), Some(kind), "{row:#?}");
    assert_eq!(row.target_id, Some(id.to_string()), "{row:#?}");
    assert_eq!(row.target_name.as_deref(), Some(name), "{row:#?}");
}

/// `field` of the state before and after.
fn change(row: &AuditRow, field: &str) -> (Value, Value) {
    let of = |state: &Option<Value>| state.as_ref().map_or(Value::Null, |s| s[field].clone());
    (of(&row.before), of(&row.after))
}

// ---- people ----

#[tokio::test]
async fn an_admin_mark_is_recorded_with_how_it_came() {
    let w = world().await;
    let ways = [
        (AdminVia::Api, "api"),
        (AdminVia::Setup, "setup"),
        (AdminVia::SetupLink, "setup_link"),
    ];
    for (via, name) in ways {
        w.store
            .set_admin(&w.ada, true, via, &w.admins)
            .await
            .unwrap();
        w.store
            .set_admin(&w.ada, false, AdminVia::Api, &w.admins)
            .await
            .unwrap();
        let granted = of(w.store.pool(), "user.admin_granted").await;
        let row = granted.last().unwrap();
        acted(row, "person", Some(w.admin));
        about(row, "person", w.ada, "ada@example.com");
        assert_eq!(change(row, "admin"), (json!(false), json!(true)));
        assert_eq!(row.detail(), json!({"via": name}));
    }
    let revoked = of(w.store.pool(), "user.admin_revoked").await;
    assert_eq!(revoked.len(), 3);
    about(&revoked[0], "person", w.ada, "ada@example.com");
    assert_eq!(change(&revoked[0], "admin"), (json!(true), json!(false)));
    // The state names what it holds, and when someone was last here isn't it.
    let state = revoked[0].after.clone().unwrap();
    let fields: BTreeSet<&str> = state
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        BTreeSet::from([
            "email",
            "name",
            "local",
            "admin",
            "auditor",
            "disabled",
            "idp_groups"
        ])
    );
}

#[tokio::test]
async fn disabling_and_enabling_are_recorded_for_a_person_and_an_agent() {
    let w = world().await;
    let at = now();
    for disabled in [true, false] {
        w.store
            .set_disabled(&w.ada, disabled, at, &w.admins)
            .await
            .unwrap();
        w.store
            .set_disabled(&w.bot.id, disabled, at, &w.admins)
            .await
            .unwrap();
    }
    for (event, now) in [("user.disabled", true), ("user.enabled", false)] {
        let row = one(&w.store, event).await;
        acted(&row, "person", Some(w.admin));
        about(&row, "person", w.ada, "ada@example.com");
        assert_eq!(change(&row, "disabled"), (json!(!now), json!(now)));
    }
    for (event, now) in [("agent.disabled", true), ("agent.enabled", false)] {
        let row = one(&w.store, event).await;
        about(&row, "agent", w.bot.id, "report-bot");
        assert_eq!(change(&row, "disabled"), (json!(!now), json!(now)));
        assert_eq!(row.after.as_ref().unwrap()["name"], "report-bot");
    }
}

#[tokio::test]
async fn both_changes_of_a_person_are_one_transaction_and_two_rows() {
    let w = world().await;
    let admin_and_disabled = UserChange {
        admin: Some(true),
        disabled: Some(true),
        ..UserChange::default()
    };
    w.store
        .update_user(&w.ada, admin_and_disabled, now(), &w.admins)
        .await
        .unwrap();
    let rows = w.since(w.made).await;
    assert_eq!(names(&rows), ["user.admin_granted", "user.disabled"]);
    // Each row's states are its own change's.
    assert_eq!(change(&rows[0], "disabled"), (json!(false), json!(false)));
    assert_eq!(change(&rows[1], "admin"), (json!(true), json!(true)));

    // An agent is never an admin: the whole change is refused, the disabling
    // too, and there is nothing to record.
    let before = w.count().await;
    let refused = w
        .store
        .update_user(&w.bot.id, admin_and_disabled, now(), &w.admins)
        .await;
    assert!(matches!(refused, Err(StoreError::Validation(_))));
    assert!(w.store.user(&w.bot.id).await.unwrap().disabled_at.is_none());
    assert_eq!(w.count().await, before);
}

fn auditor(auditor: bool) -> UserChange {
    UserChange {
        auditor: Some(auditor),
        ..UserChange::default()
    }
}

#[tokio::test]
async fn the_auditor_mark_is_recorded() {
    let w = world().await;
    let (store, admins) = (&w.store, &w.admins);
    let set = async |change| {
        store
            .update_user(&w.ada, change, now(), admins)
            .await
            .unwrap();
    };
    // Twice each: the second changes nothing and records nothing.
    for mark in [true, true, false, false] {
        set(auditor(mark)).await;
        assert_eq!(store.user(&w.ada).await.unwrap().auditor, mark);
    }
    let rows = w.since(w.made).await;
    assert_eq!(
        names(&rows),
        ["user.auditor_granted", "user.auditor_revoked"]
    );
    for (row, now) in rows.iter().zip([true, false]) {
        acted(row, "person", Some(w.admin));
        about(row, "person", w.ada, "ada@example.com");
        assert_eq!(change(row, "auditor"), (json!(!now), json!(now)));
        assert_eq!(row.detail(), json!({}));
    }

    // All three marks in one call are three records, each with its own change.
    let made = w.count().await;
    set(UserChange {
        admin: Some(true),
        auditor: Some(true),
        disabled: Some(true),
    })
    .await;
    let rows = w.since(made).await;
    assert_eq!(
        names(&rows),
        [
            "user.admin_granted",
            "user.auditor_granted",
            "user.disabled"
        ]
    );
    assert_eq!(change(&rows[0], "auditor"), (json!(false), json!(false)));
    assert_eq!(change(&rows[1], "auditor"), (json!(false), json!(true)));
    assert_eq!(change(&rows[1], "admin"), (json!(true), json!(true)));
    assert_eq!(change(&rows[2], "auditor"), (json!(true), json!(true)));
}

#[tokio::test]
async fn an_agent_is_never_an_auditor() {
    let w = world().await;
    let before = w.count().await;
    let refused = w
        .store
        .update_user(&w.bot.id, auditor(true), now(), &w.admins)
        .await;
    match refused {
        Err(StoreError::Validation(fields)) => {
            assert_eq!(fields.len(), 1);
            assert_eq!(fields[0].field, "auditor");
            assert_eq!(fields[0].message, "an agent can't be an auditor");
        }
        other => panic!("expected a field error, got {other:?}"),
    }
    assert_eq!(w.count().await, before);
    // Taking away what it can't have is no error, as for the admin mark.
    w.store
        .update_user(&w.bot.id, auditor(false), now(), &w.admins)
        .await
        .unwrap();
    assert_eq!(w.count().await, before);

    // The database refuses it too.
    let error = sqlx::query("update users set auditor = true where id = $1")
        .bind(w.bot.id)
        .execute(w.store.pool())
        .await
        .expect_err("an agent");
    assert!(
        error.to_string().contains("users_agent_is_no_person"),
        "{error}"
    );
}

#[tokio::test]
async fn idp_groups_that_change_are_recorded() {
    let (store, _) = common::store().await;
    let mut who = sekisho_store::SignIn {
        subject: "test|kim".into(),
        email: "kim@example.com".into(),
        name: "kim".into(),
        groups: vec!["eng".into()],
        connector_id: "github".into(),
        connector_user_id: "kim".into(),
    };
    // A first sign-in that brings groups.
    store.sign_in(&who, now()).await.unwrap();
    let first = one(&store, "user.updated").await;
    acted(&first, "system", None);
    let kim: Uuid = first.target_id.as_deref().unwrap().parse().unwrap();
    about(&first, "person", kim, "kim@example.com");
    assert_eq!(first.before, None);
    assert_eq!(
        first.after.as_ref().unwrap()["idp_groups"],
        json!(["github/eng"])
    );

    // The same again, and another display name, are no record.
    who.name = "Kim".into();
    store.sign_in(&who, now()).await.unwrap();
    assert_eq!(
        store.confirm_identity(&kim, &who, now()).await.unwrap(),
        Confirmation::Confirmed
    );
    assert_eq!(rows(store.pool()).await.len(), 1);

    who.groups = vec!["eng".into(), "admins".into()];
    store.sign_in(&who, now()).await.unwrap();
    who.groups = vec!["admins".into()];
    store.confirm_identity(&kim, &who, now()).await.unwrap();
    who.email = "kim@example.net".into();
    store.confirm_identity(&kim, &who, now()).await.unwrap();
    who.email = "kim@example.org".into();
    store.sign_in(&who, now()).await.unwrap();
    let rows = of(store.pool(), "user.updated").await;
    assert_eq!(rows.len(), 5, "{rows:#?}");
    let all = json!(["github/admins", "github/eng"]);
    assert_eq!(
        change(&rows[1], "idp_groups"),
        (json!(["github/eng"]), all.clone())
    );
    assert_eq!(rows[1].detail()["groups_added"], json!(["github/admins"]));
    assert_eq!(
        change(&rows[2], "idp_groups"),
        (all, json!(["github/admins"]))
    );
    assert_eq!(rows[2].detail()["groups_removed"], json!(["github/eng"]));
    assert_eq!(
        change(&rows[3], "email"),
        (json!("kim@example.com"), json!("kim@example.net"))
    );
    about(&rows[3], "person", kim, "kim@example.net");
    assert_eq!(
        change(&rows[4], "email"),
        (json!("kim@example.net"), json!("kim@example.org"))
    );
    for row in &rows {
        acted(row, "system", None);
    }

    // Someone who brings no groups is no change to record.
    common::person(&store, "lee@example.com", &[]).await;
    assert_eq!(of(store.pool(), "user.updated").await.len(), 5);
}

/// The groups an identity provider sends can make someone an admin, so a
/// record has to say which: however many there are, up to what a state holds.
#[tokio::test]
async fn a_long_list_of_idp_groups_is_recorded_whole() {
    let (store, _) = common::store().await;
    let team = |i: usize| format!("engineering-platform-{i:03}");
    let mut who = sekisho_store::SignIn {
        subject: "test|kim".into(),
        email: "kim@example.com".into(),
        name: "kim".into(),
        groups: (0..199).map(team).collect(),
        connector_id: "microsoft".into(),
        connector_user_id: "kim".into(),
    };
    who.groups.push("sekisho-admins".into());
    store.sign_in(&who, now()).await.unwrap();
    let first = one(&store, "user.updated").await;
    let groups = &first.after.as_ref().unwrap()["idp_groups"];
    let groups = groups.as_array().expect("a list of groups");
    assert_eq!(groups.len(), 200);
    assert_eq!(groups[199], "microsoft/sekisho-admins");

    // Every one of them for another: `details` has room for some of both.
    who.groups = (0..100).map(team).collect();
    store.sign_in(&who, now()).await.unwrap();
    who.groups = (100..200).map(team).collect();
    store.sign_in(&who, now()).await.unwrap();
    let rows = of(store.pool(), "user.updated").await;
    assert_eq!(rows.len(), 3);
    let details = rows[2].detail();
    for (list, first) in [("groups_added", 100), ("groups_removed", 0)] {
        let some = details[list].as_array().expect(list);
        assert!(some.len() > 30, "{list}: {}", some.len());
        assert_eq!(some[0], format!("microsoft/{}", team(first)));
        let more = 100 - (some.len() - 1);
        assert_eq!(some[some.len() - 1], format!("… and {more} more"));
    }
    let (was, is) = change(&rows[2], "idp_groups");
    assert_eq!(was.as_array().map(Vec::len), Some(100));
    assert_eq!(is.as_array().map(Vec::len), Some(100));
}

/// Nothing an identity provider sends makes a record too big to keep: not
/// thousands of groups, names JSON writes twice as long, or a huge name.
#[tokio::test]
async fn no_identity_is_too_big_for_its_record() {
    let (store, _) = common::store().await;
    let groups = |from: usize| -> Vec<String> {
        (from..from + 2_000)
            .map(|i| format!("\"\\\"\\é-{i:04}"))
            .collect()
    };
    let mut who = sekisho_store::SignIn {
        subject: "test|kim".into(),
        email: format!("{}@example.com", "\u{1}".repeat(3_000)),
        name: "\u{1}".repeat(20_000),
        groups: groups(0),
        connector_id: "microsoft".into(),
        connector_user_id: "kim".into(),
    };
    store.sign_in(&who, now()).await.unwrap();
    who.groups = groups(2_000);
    store.sign_in(&who, now()).await.unwrap();
    let rows = of(store.pool(), "user.updated").await;
    assert_eq!(rows.len(), 2);
    let kept = |list: &Value| list.as_array().map_or(0, Vec::len);
    let (was, is) = change(&rows[1], "idp_groups");
    assert!(kept(&was) > 300 && kept(&is) > 300, "{was} {is}");
    let details = rows[1].detail();
    assert!(kept(&details["groups_added"]) > 30, "{details}");
    assert!(kept(&details["groups_removed"]) > 30, "{details}");
}

#[tokio::test]
async fn offboarding_records_each_key() {
    let w = world().await;
    let own = [w.key("one").await, w.key("two").await];
    let theirs = w.agent_key("deploys").await;
    let gone = w.key("three").await;
    w.store.revoke_key(&gone.id, &w.adas).await.unwrap();
    let before = w.count().await;
    let owner = Some(w.owen);
    w.store
        .offboard(&w.ada, owner, now(), &w.admins)
        .await
        .unwrap();
    let rows = w.since(before).await;

    let revoked: Vec<&AuditRow> = rows.iter().filter(|r| r.event == "key.revoked").collect();
    assert_eq!(revoked.len(), 2, "{rows:#?}");
    let ids: BTreeSet<String> = revoked
        .iter()
        .map(|r| r.detail()["key_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, own.iter().map(|k| k.id.to_string()).collect());
    for row in revoked {
        acted(row, "person", Some(w.admin));
        about(row, "person", w.ada, "ada@example.com");
        assert_eq!(row.reason.as_deref(), Some("offboarded"));
        assert_eq!(row.environment_name.as_deref(), Some("team"));
        assert_eq!(change(row, "revoked"), (json!(false), json!(true)));
    }
    let agents: Vec<&AuditRow> = rows
        .iter()
        .filter(|r| r.event == "agent_key.revoked")
        .collect();
    assert_eq!(agents.len(), 1);
    about(agents[0], "agent", w.bot.id, "report-bot");
    assert_eq!(agents[0].reason.as_deref(), Some("offboarded"));
    assert_eq!(agents[0].detail()["key_id"], theirs.id.as_str());
    assert_eq!(agents[0].detail()["creator"], "ada@example.com");

    let left: Vec<&AuditRow> = rows
        .iter()
        .filter(|r| r.event == "user.offboarded")
        .collect();
    assert_eq!(left.len(), 1);
    about(left[0], "person", w.ada, "ada@example.com");
    assert_eq!(left[0].detail()["new_owner"], w.owen.to_string());
    assert_eq!(left[0].detail()["revoked_keys"], 2);
    assert_eq!(left[0].detail()["revoked_agent_keys"], 1);
}

#[tokio::test]
async fn offboarding_lists_what_it_handed_over() {
    let w = world().await;
    w.store
        .offboard(&w.owen, Some(w.admin), now(), &w.admins)
        .await
        .unwrap();
    let row = one(&w.store, "user.offboarded").await;
    acted(&row, "person", Some(w.admin));
    about(&row, "person", w.owen, "owen@example.com");
    assert_eq!(
        row.after,
        Some(json!({
            "environments": [],
            "entries": ["a2a-agents/tools/weather", "mcp-servers/tools/alpha"],
            "sources": ["tools"],
            "git_mode": false,
        }))
    );
    let details = row.detail();
    assert_eq!(details["new_owner"], w.admin.to_string());
    assert_eq!(details["new_owner_email"], "admin@example.com");
    assert_eq!(details["entries"], 2);
    assert_eq!(details["sources"], 1);
    assert_eq!(details["environments"], 0);
}

// ---- groups ----

#[tokio::test]
async fn deleting_a_group_records_each_member() {
    let w = world().await;
    let ops = group("ops");
    w.store.create_group(&ops, &w.admins).await.unwrap();
    for user in [w.ada, w.owen, w.bot.id] {
        w.store.add_member(&ops, &user, &w.admins).await.unwrap();
    }
    w.store
        .remove_member(&ops, &w.owen, &w.admins)
        .await
        .unwrap();
    let rows = w.since(w.made).await;
    assert_eq!(
        names(&rows),
        [
            "group.created",
            "group.members_changed",
            "group.members_changed",
            "group.members_changed",
            "group.members_changed",
        ]
    );
    assert_eq!(rows[0].target_kind.as_deref(), Some("group"));
    assert_eq!(rows[0].target_name.as_deref(), Some("ops"));
    assert_eq!(rows[0].after, Some(json!({"name": "ops", "members": 0})));
    acted(&rows[1], "person", Some(w.admin));
    about(&rows[1], "person", w.ada, "ada@example.com");
    assert_eq!(
        rows[1].detail(),
        json!({"group": "ops", "change": "joined"})
    );
    about(&rows[3], "agent", w.bot.id, "report-bot");
    about(&rows[4], "person", w.owen, "owen@example.com");
    assert_eq!(rows[4].detail(), json!({"group": "ops", "change": "left"}));

    let before = w.count().await;
    w.store.delete_group(&ops, &w.admins).await.unwrap();
    let rows = w.since(before).await;
    assert_eq!(rows.len(), 3, "{rows:#?}");
    let deleted: Vec<&AuditRow> = rows.iter().filter(|r| r.event == "group.deleted").collect();
    assert_eq!(deleted.len(), 1);
    assert_eq!(
        deleted[0].before,
        Some(json!({"name": "ops", "members": 2}))
    );
    assert_eq!(deleted[0].after, None);
    let left: BTreeSet<(String, String)> = rows
        .iter()
        .filter(|r| r.event == "group.members_changed")
        .map(|r| {
            assert_eq!(r.detail(), json!({"group": "ops", "change": "left"}));
            (r.target_kind.clone().unwrap(), r.target_id.clone().unwrap())
        })
        .collect();
    assert_eq!(
        left,
        BTreeSet::from([
            ("person".to_owned(), w.ada.to_string()),
            ("agent".to_owned(), w.bot.id.to_string()),
        ])
    );
}

// ---- local accounts ----

#[tokio::test]
async fn a_local_accounts_life_is_recorded() {
    let w = world().await;
    let t = now();
    let (kim, token, _) = w
        .store
        .create_invited_account("kim@example.com", "Kim", t, &w.admins)
        .await
        .unwrap();
    let made = one(&w.store, "local_account.created").await;
    acted(&made, "person", Some(w.admin));
    about(&made, "person", kim.id, "kim@example.com");
    assert_eq!(made.before, None);
    assert_eq!(made.after.as_ref().unwrap()["local"], true);

    let claim = w.store.claim_setup_link(&token, t).await.unwrap().unwrap();
    let set = claim.password_set(Outcome::Success, t, &nobody());
    claim.use_up(Uuid::now_v7(), &set).await.unwrap();
    let set = one(&w.store, "local_account.password_set").await;
    acted(&set, "anonymous", None);
    about(&set, "person", kim.id, "kim@example.com");

    w.store
        .create_session(kim.id, "sekisho-cli", t, &nobody())
        .await
        .unwrap();
    w.store
        .reset_local_account(&kim.id, t, &w.admins)
        .await
        .unwrap();
    let reset = one(&w.store, "local_account.password_reset").await;
    acted(&reset, "person", Some(w.admin));
    about(&reset, "person", kim.id, "kim@example.com");
    let ended = one(&w.store, "session.ended").await;
    assert_eq!(ended.reason.as_deref(), Some("password_reset"));

    w.store
        .delete_local_account(&kim.id, t, &w.admins)
        .await
        .unwrap();
    let deleted = one(&w.store, "local_account.deleted").await;
    acted(&deleted, "person", Some(w.admin));
    about(&deleted, "person", kim.id, "kim@example.com");
    about(
        &one(&w.store, "user.disabled").await,
        "person",
        kim.id,
        "kim@example.com",
    );
}

#[tokio::test]
async fn an_invitation_is_whole_or_not_at_all() {
    let w = world().await;
    let t = now();
    w.store
        .create_invited_account("kim@example.com", "Kim", t, &w.admins)
        .await
        .unwrap();
    let before = w.count().await;
    let twice = w
        .store
        .create_invited_account("KIM@example.com", "Kim", t, &w.admins)
        .await;
    assert!(matches!(twice, Err(StoreError::Conflict(_))));
    assert_eq!(w.count().await, before);
    let links: i64 = sqlx::query_scalar("select count(*) from setup_links")
        .fetch_one(w.store.pool())
        .await
        .unwrap();
    assert_eq!(links, 1);
    // Only a local account has a password to reset.
    let missing = w
        .store
        .reset_local_account(&Uuid::new_v4(), t, &w.admins)
        .await;
    assert!(matches!(missing, Err(StoreError::NotFound)));
    assert_eq!(w.count().await, before);
}

// ---- keys ----

#[tokio::test]
async fn an_admin_revoking_a_persons_key_targets_the_person() {
    let w = world().await;
    let key = w.key("laptop").await;
    w.store.revoke_key(&key.id, &w.admins).await.unwrap();
    let row = one(&w.store, "key.revoked").await;
    acted(&row, "person", Some(w.admin));
    about(&row, "person", w.ada, "ada@example.com");
    assert_eq!(row.environment_name.as_deref(), Some("team"));
    assert_eq!(row.detail()["key_id"], key.id.as_str());
    assert_eq!(row.detail()["key_name"], "laptop");
    assert_eq!(change(&row, "revoked"), (json!(false), json!(true)));
    assert_eq!(row.reason.as_deref(), Some("revoked"));
}

#[tokio::test]
async fn a_persons_key_is_recorded_from_making_to_resuming() {
    let w = world().await;
    let limits = LimitsSpec {
        models: Some(vec![ModelName::parse("gpt-5").unwrap()]),
        entries: Some(vec![alpha()]),
        tools: Some(vec![(alpha(), vec!["read".into(), "list".into()])]),
    };
    let expires = now() + Duration::days(3);
    let (key, _) = w
        .store
        .create_key_limited(
            &env(),
            w.ada,
            "laptop",
            Some(expires),
            true,
            &limits,
            &w.adas,
        )
        .await
        .unwrap();
    let made = one(&w.store, "key.created").await;
    acted(&made, "person", Some(w.ada));
    about(&made, "person", w.ada, "ada@example.com");
    assert_eq!(made.environment_name.as_deref(), Some("team"));
    assert_eq!(made.before, None);
    let state = made.after.clone().unwrap();
    assert_eq!(state["name"], "laptop");
    assert_eq!(state["models"], json!(["gpt-5"]));
    assert_eq!(state["entries"], json!(["mcp-servers/tools/alpha"]));
    assert_eq!(
        state["tools"],
        json!([
            "mcp-servers/tools/alpha: list",
            "mcp-servers/tools/alpha: read"
        ])
    );
    assert_eq!(
        state["expires_at"],
        key.expires_at.unwrap().format(&Rfc3339).unwrap()
    );
    let details = made.detail();
    assert_eq!(details["key_id"], key.id.as_str());
    assert_eq!(details["key_name"], "laptop");
    assert_eq!(details["personal_connections"], true);

    w.store
        .set_suspended(&key.id, true, &w.admins)
        .await
        .unwrap();
    w.store
        .set_suspended(&key.id, false, &w.admins)
        .await
        .unwrap();
    w.store
        .set_suspended_by_owner(&key.id, true, &w.adas)
        .await
        .unwrap();
    let suspended = of(w.store.pool(), "key.suspended").await;
    assert_eq!(suspended.len(), 2);
    acted(&suspended[0], "person", Some(w.admin));
    about(&suspended[0], "person", w.ada, "ada@example.com");
    assert_eq!(suspended[0].detail()["by_admin"], true);
    assert_eq!(
        change(&suspended[0], "suspended"),
        (json!(false), json!(true))
    );
    acted(&suspended[1], "person", Some(w.ada));
    assert_eq!(suspended[1].detail()["by_admin"], false);
    let resumed = one(&w.store, "key.resumed").await;
    assert_eq!(resumed.detail()["by_admin"], true);
    assert_eq!(change(&resumed, "suspended"), (json!(true), json!(false)));

    // A key without limits says so with nulls, which an empty list isn't.
    w.key("plain").await;
    let made = of(w.store.pool(), "key.created").await;
    let state = made[1].after.clone().unwrap();
    assert_eq!(
        (&state["models"], &state["entries"], &state["tools"]),
        (&Value::Null, &Value::Null, &Value::Null)
    );
}

#[tokio::test]
async fn an_admins_suspension_over_the_owners_is_a_change() {
    let w = world().await;
    let key = w.key("laptop").await;
    let (id, admins) = (&key.id, &w.admins);
    w.store
        .set_suspended_by_owner(id, true, &w.adas)
        .await
        .unwrap();
    w.store.set_suspended(id, true, admins).await.unwrap();
    let rows = of(w.store.pool(), "key.suspended").await;
    assert_eq!(rows.len(), 2);
    assert_eq!(
        change(&rows[1], "suspended_by_admin"),
        (json!(false), json!(true))
    );
    // The owner's again changes nothing.
    w.store
        .set_suspended_by_owner(id, true, &w.adas)
        .await
        .unwrap();
    assert_eq!(of(w.store.pool(), "key.suspended").await.len(), 2);
}

// ---- agents ----

#[tokio::test]
async fn an_agents_life_is_recorded() {
    let w = world().await;
    let name = AgentName::parse("night-bot").unwrap();
    let agent = w
        .store
        .create_agent(&name, "Runs at night.", w.ada, &w.adas)
        .await
        .unwrap();
    let made = of(w.store.pool(), "agent.created").await;
    let row = made.last().unwrap();
    acted(row, "person", Some(w.ada));
    about(row, "agent", agent.id, "night-bot");
    assert_eq!(row.before, None);
    let mut state = json!({
        "name": "night-bot", "description": "Runs at night.", "entry": null,
        "disabled": false, "created_by": w.ada,
    });
    assert_eq!(row.after, Some(state.clone()));

    w.store
        .set_agent_link(&name, Some(&weather()), &w.admins)
        .await
        .unwrap();
    let row = one(&w.store, "agent.linked").await;
    acted(&row, "person", Some(w.admin));
    about(&row, "agent", agent.id, "night-bot");
    assert_eq!(row.before, Some(state.clone()));
    state["entry"] = json!("a2a-agents/tools/weather");
    assert_eq!(row.after, Some(state.clone()));

    let before = w.count().await;
    w.store
        .update_agent(&name, Some("By day."), Some(None), &w.admins)
        .await
        .unwrap();
    let rows = w.since(before).await;
    assert_eq!(names(&rows), ["agent.unlinked", "agent.updated"]);
    assert_eq!(rows[0].before, Some(state.clone()));
    state["entry"] = Value::Null;
    assert_eq!(rows[0].after, Some(state.clone()));
    assert_eq!(rows[1].before, Some(state.clone()));
    state["description"] = json!("By day.");
    assert_eq!(rows[1].after, Some(state.clone()));

    w.store
        .set_agent_disabled(&name, true, &w.admins)
        .await
        .unwrap();
    w.store
        .set_agent_disabled(&name, false, &w.admins)
        .await
        .unwrap();
    let row = one(&w.store, "agent.disabled").await;
    about(&row, "agent", agent.id, "night-bot");
    assert_eq!(change(&row, "disabled"), (json!(false), json!(true)));
    let row = one(&w.store, "agent.enabled").await;
    assert_eq!(change(&row, "disabled"), (json!(true), json!(false)));
}

#[tokio::test]
async fn an_agents_levels_name_who_got_them() {
    let w = world().await;
    let ops = Subject::Group("github/ops".into());
    for (level, subject) in [
        (AgentLevel::Run, Subject::User(w.owen)),
        (AgentLevel::Manage, ops.clone()),
    ] {
        w.store
            .grant_access(&bot_name(), level, &subject, w.ada, &w.adas)
            .await
            .unwrap();
    }
    w.store
        .revoke_access(&bot_name(), AgentLevel::Manage, &ops, &w.admins)
        .await
        .unwrap();
    let granted = of(w.store.pool(), "agent_access.granted").await;
    assert_eq!(granted.len(), 2);
    acted(&granted[0], "person", Some(w.ada));
    about(&granted[0], "agent", w.bot.id, "report-bot");
    assert_eq!(
        granted[0].detail(),
        json!({"level": "run", "person": w.owen, "email": "owen@example.com"})
    );
    assert_eq!(
        granted[1].detail(),
        json!({"level": "manage", "group": "github/ops"})
    );
    let taken = one(&w.store, "agent_access.taken").await;
    acted(&taken, "person", Some(w.admin));
    about(&taken, "agent", w.bot.id, "report-bot");
    assert_eq!(
        taken.detail(),
        json!({"level": "manage", "group": "github/ops"})
    );
}

#[tokio::test]
async fn an_agents_key_names_its_agent_and_its_maker() {
    let w = world().await;
    let key = w.agent_key("deploys").await;
    let made = one(&w.store, "agent_key.created").await;
    acted(&made, "person", Some(w.ada));
    about(&made, "agent", w.bot.id, "report-bot");
    assert_eq!(made.environment_name.as_deref(), Some("team"));
    let details = made.detail();
    assert_eq!(details["key_id"], key.id.as_str());
    assert_eq!(details["key_name"], "deploys");
    assert_eq!(details["created_by"], w.ada.to_string());
    assert_eq!(details["creator"], "ada@example.com");

    w.store
        .set_suspended(&key.id, true, &w.admins)
        .await
        .unwrap();
    w.store
        .set_suspended(&key.id, false, &w.admins)
        .await
        .unwrap();
    for event in ["agent_key.suspended", "agent_key.resumed"] {
        let row = one(&w.store, event).await;
        about(&row, "agent", w.bot.id, "report-bot");
        assert_eq!(row.detail()["by_admin"], true);
        assert_eq!(row.detail()["creator"], "ada@example.com");
    }

    // A rotation is one row, not also a creation.
    let before = w.count().await;
    let expires = now() + Duration::days(60);
    let (new, _) = w
        .store
        .rotate_agent_key(&key.id, w.admin, "deploys-2", expires, now(), &w.admins)
        .await
        .unwrap();
    let rows = w.since(before).await;
    assert_eq!(names(&rows), ["agent_key.rotated"]);
    acted(&rows[0], "person", Some(w.admin));
    about(&rows[0], "agent", w.bot.id, "report-bot");
    let old = w
        .store
        .list_keys(&env())
        .await
        .unwrap()
        .into_iter()
        .find(|k| k.id == key.id)
        .unwrap();
    let details = rows[0].detail();
    assert_eq!(details["key_id"], new.id.as_str());
    assert_eq!(details["key_name"], "deploys-2");
    assert_eq!(details["creator"], "admin@example.com");
    assert_eq!(details["replaces"], key.id.as_str());
    assert_eq!(details["replaced_name"], "deploys");
    assert_eq!(details["replaced_creator"], "ada@example.com");
    assert_eq!(
        details["replaced_ends_at"],
        old.expires_at.unwrap().format(&Rfc3339).unwrap()
    );
    assert_eq!(
        change(&rows[0], "name"),
        (json!("deploys"), json!("deploys-2"))
    );

    w.store.revoke_key(&new.id, &w.admins).await.unwrap();
    let row = one(&w.store, "agent_key.revoked").await;
    about(&row, "agent", w.bot.id, "report-bot");
    assert_eq!(row.detail()["key_id"], new.id.as_str());
    assert_eq!(change(&row, "revoked"), (json!(false), json!(true)));
}

// ---- tools for agents ----

#[tokio::test]
async fn a_grants_life_is_recorded() {
    let w = world().await;
    w.probe(&[tool("write", false, 1), tool("drop", false, 1)])
        .await;
    w.request(&["write", "drop"]).await;
    let asked = of(w.store.pool(), "tool_grant.requested").await;
    assert_eq!(asked.len(), 2, "one row for each tool");
    acted(&asked[0], "person", Some(w.ada));
    about(&asked[0], "agent", w.bot.id, "report-bot");
    let mut tools = BTreeSet::new();
    for row in &asked {
        let details = row.detail();
        tools.insert(details["tool"].as_str().unwrap().to_owned());
        assert_eq!(details["entry"], "mcp-servers/tools/alpha");
        assert_eq!(details["requested_by"], w.ada.to_string());
        assert_eq!(details["requester"], "ada@example.com");
        assert_eq!(change(row, "state"), (Value::Null, json!("requested")));
    }
    assert_eq!(tools, BTreeSet::from(["drop".to_owned(), "write".into()]));

    w.approve(&alpha(), "write").await;
    let grant: Uuid = sqlx::query_scalar("select id from agent_tool_grants where tool = 'write'")
        .fetch_one(w.store.pool())
        .await
        .unwrap();
    let row = one(&w.store, "tool_grant.approved").await;
    acted(&row, "person", Some(w.admin));
    about(&row, "agent", w.bot.id, "report-bot");
    assert_eq!(row.detail()["grant_id"], grant.to_string());
    assert_eq!(row.detail()["tool"], "write");
    assert_eq!(row.detail()["requester"], "ada@example.com");
    assert_eq!(
        change(&row, "state"),
        (json!("requested"), json!("approved"))
    );
    assert_eq!(
        change(&row, "approved_by"),
        (Value::Null, json!(w.admin.to_string()))
    );

    w.store
        .refuse_grant(&bot_name(), &alpha(), "write", w.admin, true, &w.admins)
        .await
        .unwrap();
    let row = one(&w.store, "tool_grant.refused").await;
    assert_eq!(row.detail()["grant_id"], grant.to_string());
    assert_eq!(change(&row, "state"), (json!("approved"), json!("refused")));

    w.store
        .revoke_grant(&bot_name(), &alpha(), "write", &w.admins)
        .await
        .unwrap();
    let row = one(&w.store, "tool_grant.revoked").await;
    acted(&row, "person", Some(w.admin));
    about(&row, "agent", w.bot.id, "report-bot");
    assert_eq!(row.detail()["grant_id"], grant.to_string());
    assert_eq!(row.detail()["requester"], "ada@example.com");
    assert_eq!(change(&row, "state"), (json!("refused"), Value::Null));
}

#[tokio::test]
async fn a_probe_records_each_grant_it_made_stale_once() {
    let w = world().await;
    let names = ["write", "drop", "keep", "waits"];
    let first: Vec<ToolDef> = names.iter().map(|n| tool(n, false, 1)).collect();
    w.probe(&first).await;
    w.request(&names).await;
    for name in ["write", "drop", "keep"] {
        w.approve(&alpha(), name).await;
    }
    // `write` changed, `drop` is gone, `keep` is as it was, and `waits` was
    // approved by nobody.
    let next = [
        tool("write", false, 2),
        tool("keep", false, 1),
        tool("waits", false, 2),
    ];
    w.probe(&next).await;
    let stale = of(w.store.pool(), "tool_grant.stale").await;
    let tools: BTreeSet<String> = stale
        .iter()
        .map(|r| r.detail()["tool"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(tools, BTreeSet::from(["drop".to_owned(), "write".into()]));
    for row in &stale {
        acted(row, "system", None);
        about(row, "agent", w.bot.id, "report-bot");
        assert_eq!(change(row, "stale"), (json!(false), json!(true)));
        assert_eq!(row.detail()["requester"], "ada@example.com");
    }
    // Another change of a tool whose grant is stale already says nothing new.
    let mut again = next;
    again[0] = tool("write", false, 3);
    w.probe(&again).await;
    assert_eq!(of(w.store.pool(), "tool_grant.stale").await.len(), 2);

    // A server that moved takes back every approval that is left.
    w.store
        .record_probe(
            w.alpha,
            "https://mcp.example.com/moved",
            &again,
            now(),
            &system(),
        )
        .await
        .unwrap();
    let stale = of(w.store.pool(), "tool_grant.stale").await;
    let moved: BTreeSet<String> = stale[2..]
        .iter()
        .map(|r| {
            assert_eq!(change(r, "state"), (json!("approved"), json!("requested")));
            r.detail()["tool"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(
        moved,
        BTreeSet::from(["drop".to_owned(), "keep".into(), "write".into()])
    );
}

#[tokio::test]
async fn an_applied_sync_records_the_grants_it_made_stale() {
    let w = world().await;
    w.store
        .request_grants(
            &bot_name(),
            &weather(),
            &["*".to_owned()],
            w.ada,
            now(),
            &w.adas,
        )
        .await
        .unwrap();
    w.approve(&weather(), "*").await;
    let next = vec![mcp_entry("alpha"), a2a_entry("weather", "2.0.0")];
    sync(&w.store, &w.sb, "c2", next).await;
    let source = SourceName::parse("tools").unwrap();
    w.store
        .apply_source(&source, now(), &w.admins)
        .await
        .unwrap();
    let row = one(&w.store, "tool_grant.stale").await;
    // Whoever applied the sync did it.
    acted(&row, "person", Some(w.admin));
    about(&row, "agent", w.bot.id, "report-bot");
    let details = row.detail();
    assert_eq!(details["entry"], "a2a-agents/tools/weather");
    assert_eq!(details["tool"], "*");
    assert_eq!(change(&row, "stale"), (json!(false), json!(true)));
}

#[tokio::test]
async fn one_probe_is_one_first_seen_row() {
    let w = world().await;
    w.probe(&[
        tool("read", true, 1),
        tool("list", true, 1),
        tool("write", false, 1),
    ])
    .await;
    let row = one(&w.store, "tool.first_seen_read_only").await;
    acted(&row, "system", None);
    about(&row, "mcp_server", w.alpha, "alpha");
    let details = row.detail();
    assert_eq!(details["entry"], "mcp-servers/tools/alpha");
    assert_eq!(details["tools"], json!(["list", "read"]));
    assert_eq!(details["count"], 2);

    // Thousands of new names are one row more, its list cut.
    let many: Vec<ToolDef> = (0..2000)
        .map(|n| tool(&format!("tool-{n:05}"), true, 1))
        .collect();
    w.probe(&many).await;
    let rows = of(w.store.pool(), "tool.first_seen_read_only").await;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].detail()["count"], 2000);
    assert!(rows[1].detail()["tools"].as_array().unwrap().len() < 2000);
}

// ---- budgets and signing keys ----

#[tokio::test]
async fn a_budget_is_recorded_and_an_agents_apart() {
    let w = world().await;
    let window = BudgetWindow {
        kind: WindowKind::Month,
        calendar: true,
    };
    let new = |name: &str, scope: BudgetScope| NewBudget {
        name: name.to_owned(),
        scope,
        limit: MicroUsd(5_000_000),
        window,
    };
    let team = w
        .store
        .create_budget(new("team", BudgetScope::Environment(env())), &w.admins)
        .await
        .unwrap();
    let made = one(&w.store, "budget.created").await;
    acted(&made, "person", Some(w.admin));
    about(&made, "budget", team.id, "team");
    let state = json!({
        "name": "team", "scope": "environment", "environment": "team", "key": null,
        "person": null, "limit_micro_usd": 5_000_000, "window": "month", "calendar": true,
    });
    assert_eq!(made.after, Some(state.clone()));
    let of_person = |person| BudgetScope::Person {
        person,
        environment: None,
    };
    for person in [w.ada, w.bot.id] {
        let budget = w
            .store
            .create_budget(new("theirs", of_person(person)), &w.admins)
            .await
            .unwrap();
        w.store.delete_budget(budget.id, &w.admins).await.unwrap();
    }
    w.store.delete_budget(team.id, &w.admins).await.unwrap();
    for (event, n) in [
        ("budget.created", 2),
        ("budget.deleted", 2),
        ("agent_budget.created", 1),
        ("agent_budget.deleted", 1),
    ] {
        assert_eq!(of(w.store.pool(), event).await.len(), n, "{event}");
    }
    let row = one(&w.store, "agent_budget.deleted").await;
    assert_eq!(row.target_kind.as_deref(), Some("budget"));
    assert_eq!(change(&row, "person"), (json!(w.bot.id), Value::Null));
    let row = of(w.store.pool(), "budget.deleted").await.pop().unwrap();
    assert_eq!((row.before, row.after), (Some(state), None));
}

#[tokio::test]
async fn a_rotated_signing_key_is_recorded() {
    let (store, sb) = common::store().await;
    let t = now();
    let admin = common::person(&store, "admin@example.com", &[]).await;
    assert!(
        store
            .rotate_signing_key(&sb, t, false, &system())
            .await
            .unwrap()
    );
    // Nothing made, nothing said.
    assert!(
        !store
            .rotate_signing_key(&sb, t, false, &system())
            .await
            .unwrap()
    );
    let first = one(&store, "signing_key.rotated").await;
    acted(&first, "system", None);
    assert_eq!(first.before, None);
    let admins = by(admin, "admin@example.com");
    let later = t + Duration::HOUR;
    store
        .rotate_signing_key(&sb, later, true, &admins)
        .await
        .unwrap();
    let rows = of(store.pool(), "signing_key.rotated").await;
    assert_eq!(rows.len(), 2);
    let kid = change(&rows[1], "kid");
    assert_eq!(rows[1].before, first.after);
    assert_eq!(kid.0.as_str(), first.target_id.as_deref());
    about(
        &rows[1],
        "signing_key",
        kid.1.as_str().unwrap(),
        kid.1.as_str().unwrap(),
    );
    assert_eq!(change(&rows[1], "alg"), (json!("ES384"), json!("ES384")));
    acted(&rows[1], "person", Some(admin));
}

// ---- providers and models ----

/// A task that must wait for a lock another transaction holds: starts it and
/// answers once it waits.
async fn waits<T: Send + 'static>(
    store: &Store,
    going: impl Future<Output = T> + Send + 'static,
) -> tokio::task::JoinHandle<T> {
    waiting(store, 1, going).await
}

/// [`waits`], when it is the `n`th to wait.
async fn waiting<T: Send + 'static>(
    store: &Store,
    n: i64,
    going: impl Future<Output = T> + Send + 'static,
) -> tokio::task::JoinHandle<T> {
    let task = tokio::spawn(going);
    let since = std::time::Instant::now();
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "select count(*) from pg_stat_activity \
             where datname = current_database() and wait_event_type = 'Lock'",
        )
        .fetch_one(store.pool())
        .await
        .unwrap();
        if waiting >= n {
            return task;
        }
        assert!(!task.is_finished(), "it never waited for the lock");
        assert!(since.elapsed().as_secs() < 20, "it never waited");
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
}

fn provider(name: &str) -> ProviderName {
    ProviderName::parse(name).unwrap()
}

fn model(name: &str) -> ModelName {
    ModelName::parse(name).unwrap()
}

fn key_of(provider: &str) -> Option<ProviderCredential> {
    Some(ProviderCredential::Key(provider.into()))
}

#[tokio::test]
async fn a_providers_life_is_recorded() {
    let w = world().await;
    let vllm = NewProvider {
        allow_private_network: true,
        catalog_key: Some("local".into()),
        ..NewProvider::keyed(
            provider("vllm"),
            ProviderKind::OpenAiCompatible,
            Some("http://127.0.0.1:9/v1".into()),
            "first",
        )
    };
    let made = w
        .store
        .create_provider(&w.sb, vllm, &w.admins)
        .await
        .unwrap();
    let row = w.since(w.made).await.remove(0);
    assert_eq!(row.event, "provider.created");
    acted(&row, "person", Some(w.admin));
    about(&row, "provider", made.id, "vllm");
    let state = json!({
        "kind": "openai_compatible", "base_url": "http://127.0.0.1:9/v1",
        "region": null, "endpoint": null, "credential": "key",
        "allow_private_network": true, "apis": ["chat_completions"], "catalog_key": "local",
    });
    assert_eq!((row.before, row.after), (None, Some(state.clone())));

    // A setting, then a key alone, then both at once.
    let before = w.count().await;
    let update = |update: ProviderUpdate| {
        let (store, sb, admins) = (&w.store, &w.sb, &w.admins);
        async move {
            let name = provider("vllm");
            store
                .update_provider(sb, &name, update, admins)
                .await
                .unwrap();
        }
    };
    update(ProviderUpdate {
        catalog_key: Some(None),
        ..ProviderUpdate::default()
    })
    .await;
    update(ProviderUpdate {
        credential: key_of("second"),
        ..ProviderUpdate::default()
    })
    .await;
    update(ProviderUpdate {
        credential: key_of("third"),
        base_url: Some(Some("http://127.0.0.1:10/v1".into())),
        ..ProviderUpdate::default()
    })
    .await;
    let rows = w.since(before).await;
    assert_eq!(
        names(&rows),
        [
            "provider.updated",
            "provider.key_replaced",
            "provider.updated",
            "provider.key_replaced"
        ]
    );
    about(&rows[0], "provider", made.id, "vllm");
    acted(&rows[0], "person", Some(w.admin));
    assert_eq!(rows[0].before, Some(state));
    assert_eq!(
        change(&rows[0], "catalog_key"),
        (json!("local"), json!(null))
    );
    let moved = change(&rows[2], "base_url");
    assert_eq!(
        moved,
        (
            json!("http://127.0.0.1:9/v1"),
            json!("http://127.0.0.1:10/v1")
        )
    );
    for row in [&rows[1], &rows[3]] {
        about(row, "provider", made.id, "vllm");
        let kind = json!({"credential": "key"});
        assert_eq!(
            (&row.before, &row.after),
            (&Some(kind.clone()), &Some(kind))
        );
        assert_eq!(row.detail(), json!({"secret_replaced": true}));
    }

    w.store
        .delete_provider(&provider("vllm"), &w.admins)
        .await
        .unwrap();
    let row = one(&w.store, "provider.deleted").await;
    acted(&row, "person", Some(w.admin));
    about(&row, "provider", made.id, "vllm");
    assert_eq!(row.after, None);
    assert_eq!(row.before.unwrap()["base_url"], "http://127.0.0.1:10/v1");
}

#[tokio::test]
async fn a_provider_that_takes_the_cloud_identity_says_so() {
    let w = world().await;
    let region = || ProviderOptions::Bedrock {
        region: "us-east-1".into(),
    };
    let bedrock = NewProvider {
        options: region(),
        ..NewProvider::keyed(provider("bedrock"), ProviderKind::Bedrock, None, "first")
    };
    w.store
        .create_provider(&w.sb, bedrock, &w.admins)
        .await
        .unwrap();
    let identity = || ProviderUpdate {
        credential: Some(ProviderCredential::CloudIdentity),
        ..ProviderUpdate::default()
    };
    let before = w.count().await;
    for _ in 0..2 {
        // The second time it is the same identity: nothing changes.
        w.store
            .update_provider(&w.sb, &provider("bedrock"), identity(), &w.admins)
            .await
            .unwrap();
    }
    let rows = w.since(before).await;
    assert_eq!(names(&rows), ["provider.key_replaced"]);
    assert_eq!(
        change(&rows[0], "credential"),
        (json!("key"), json!("cloud_identity"))
    );
    assert_eq!(rows[0].detail(), json!({}));
}

/// Its record is the provider as it was saved: the credential's kind too.
#[tokio::test]
async fn a_provider_moved_with_another_kind_of_credential_is_recorded_as_saved() {
    let w = world().await;
    let region = |region: &str| ProviderOptions::Bedrock {
        region: region.into(),
    };
    let bedrock = NewProvider {
        options: region("us-east-1"),
        ..NewProvider::keyed(provider("bedrock"), ProviderKind::Bedrock, None, "first")
    };
    w.store
        .create_provider(&w.sb, bedrock, &w.admins)
        .await
        .unwrap();
    let before = w.count().await;
    let both = ProviderUpdate {
        options: Some(region("eu-west-1")),
        credential: Some(ProviderCredential::CloudIdentity),
        ..ProviderUpdate::default()
    };
    w.store
        .update_provider(&w.sb, &provider("bedrock"), both, &w.admins)
        .await
        .unwrap();
    let rows = w.since(before).await;
    assert_eq!(names(&rows), ["provider.updated", "provider.key_replaced"]);
    assert_eq!(
        change(&rows[0], "region"),
        (json!("us-east-1"), json!("eu-west-1"))
    );
    for row in &rows {
        assert_eq!(
            change(row, "credential"),
            (json!("key"), json!("cloud_identity")),
            "{}",
            row.event
        );
    }
}

/// Sekisho refuses a URL that carries a password, but a row saved before it
/// did can hold one, and it is that row's `before`.
#[tokio::test]
async fn a_url_saved_with_a_password_is_recorded_without_it() {
    let w = world().await;
    let old = "https://user:hunter2@llm.example.com/v1?key=hunter2";
    for name in ["old", "odd"] {
        w.store
            .create_provider(
                &w.sb,
                NewProvider::keyed(provider(name), ProviderKind::OpenAi, None, "k"),
                &w.admins,
            )
            .await
            .unwrap();
        let url = if name == "old" { old } else { "hunter2" };
        sqlx::query("update providers set base_url = $2 where name = $1")
            .bind(name)
            .bind(url)
            .execute(w.store.pool())
            .await
            .unwrap();
        w.store
            .delete_provider(&provider(name), &w.admins)
            .await
            .unwrap();
    }
    w.store
        .set_admin_oauth_client(
            &w.sb,
            &alpha(),
            "https://user:hunter2@auth.example.com#hunter2",
            "sekisho",
            &Secret::new("s"),
            &w.admins,
        )
        .await
        .unwrap();
    let rows = of(w.store.pool(), "provider.deleted").await;
    let url = |row: &AuditRow| row.before.clone().unwrap()["base_url"].clone();
    assert_eq!(url(&rows[0]), "https://llm.example.com/v1");
    assert_eq!(url(&rows[1]), "(not a URL)");
    let row = one(&w.store, "mcp_client.set").await;
    assert_eq!(row.after.unwrap()["issuer"], "https://auth.example.com/");
    for row in rows_but_sessions(w.store.pool()).await {
        assert!(!row.text.contains("hunter2"), "{} holds it", row.event);
    }
}

#[tokio::test]
async fn a_models_life_is_recorded() {
    let w = world().await;
    let new = NewModel {
        name: model("gpt-5-mini"),
        provider: provider("openai"),
        input_price: Some(MicroUsd(250_000)),
        output_price: Some(MicroUsd(2_000_000)),
        cache_read_price: Some(MicroUsd(25_000)),
        cache_write_price: None,
    };
    let made = w.store.create_model(new, &w.admins).await.unwrap();
    w.store
        .delete_model(&model("gpt-5-mini"), &w.admins)
        .await
        .unwrap();
    let rows = w.since(w.made).await;
    assert_eq!(names(&rows), ["model.created", "model.deleted"]);
    let state = json!({
        "provider": "openai", "input_price_micro_usd": 250_000,
        "output_price_micro_usd": 2_000_000, "cache_read_price_micro_usd": 25_000,
        "cache_write_price_micro_usd": null,
    });
    for row in &rows {
        acted(row, "person", Some(w.admin));
        about(row, "model", made.id, "gpt-5-mini");
    }
    assert_eq!(
        (&rows[0].before, &rows[0].after),
        (&None, &Some(state.clone()))
    );
    assert_eq!((&rows[1].before, &rows[1].after), (&Some(state), &None));
}

// ---- environments ----

/// `team` as the world made it.
fn team() -> EnvironmentSpec {
    EnvironmentSpec {
        access_groups: vec!["github/eng".into(), "bots".into()],
        models: vec![model("gpt-5")],
        mcp_servers: vec![McpServerUse {
            server: EntryRef::parse("alpha@tools").unwrap(),
            tools: None,
            scopes: None,
        }],
        a2a_agents: vec![EntryRef::parse("weather@tools").unwrap()],
        ..EnvironmentSpec::new(env())
    }
}

fn with_tools(tools: &[&str]) -> EnvironmentSpec {
    let mut spec = team();
    let tools = tools.iter().map(|t| (*t).to_owned()).collect();
    spec.mcp_servers[0].tools = Some(tools);
    spec
}

impl World {
    async fn save(&self, spec: EnvironmentSpec) -> sekisho_store::Environment {
        self.store
            .upsert_environment(spec, self.admin, &self.admins)
            .await
            .unwrap()
    }

    /// Models on a provider of their own, which every API reaches.
    async fn gemini_models(&self, names: &[ModelName]) {
        let google = NewProvider::keyed(provider("google"), ProviderKind::Gemini, None, "k");
        self.store
            .create_provider(&self.sb, google, &self.admins)
            .await
            .unwrap();
        for name in names {
            let new = NewModel {
                name: name.clone(),
                provider: provider("google"),
                input_price: None,
                output_price: None,
                cache_read_price: None,
                cache_write_price: None,
            };
            self.store.create_model(new, &self.admins).await.unwrap();
        }
    }

    async fn env_id(&self) -> Uuid {
        self.store.get_environment(&env()).await.unwrap().id
    }
}

#[tokio::test]
async fn an_environments_life_is_recorded() {
    let w = world().await;
    let lab = EnvName::parse("lab").unwrap();
    let labels = [("cost-centre".to_owned(), "4711".to_owned())];
    let spec = EnvironmentSpec {
        name: lab.clone(),
        description: "For trying things.".into(),
        notice: "Be nice.".into(),
        labels: Labels::new(labels.into()).unwrap(),
        small_model: Some(model("gpt-5")),
        ..with_tools(&["search"])
    };
    let made = w
        .store
        .create_environment(spec.clone(), w.admin, &w.admins)
        .await
        .unwrap();
    let rows = w.since(w.made).await;
    assert_eq!(
        names(&rows),
        ["environment.created", "environment.access_changed"]
    );
    for row in &rows {
        acted(row, "person", Some(w.admin));
        about(row, "environment", made.id, "lab");
        assert_eq!(row.environment_name.as_deref(), Some("lab"));
        assert_eq!(row.before, None);
    }
    let state = json!({
        "name": "lab", "description": "For trying things.", "notice": "Be nice.",
        "access_groups": ["github/eng", "bots"], "models": ["gpt-5"],
        "default_anthropic": null, "default_openai": null, "default_gemini": null,
        "small_model": "gpt-5", "labels": ["cost-centre=4711"],
        "entries": ["mcp-servers/tools/alpha", "a2a-agents/tools/weather"],
        "tools": ["mcp-servers/tools/alpha: search"], "scopes": [],
        "owner": w.admin, "owner_email": "admin@example.com",
    });
    assert_eq!(rows[0].after, Some(state.clone()));
    let groups = json!({"access_groups": ["github/eng", "bots"]});
    assert_eq!(rows[1].after, Some(groups));
    assert_eq!(
        rows[1].detail(),
        json!({"groups_added": ["github/eng", "bots"], "groups_removed": []})
    );

    let before = w.count().await;
    let mut other = spec;
    other.notice = "Be kind.".into();
    other.mcp_servers[0].tools = None;
    other.a2a_agents = Vec::new();
    w.save(other).await;
    w.store
        .set_environment_owner(&lab, w.owen, &w.admins)
        .await
        .unwrap();
    let rows = w.since(before).await;
    assert_eq!(
        names(&rows),
        ["environment.updated", "environment.updated"],
        "{rows:#?}"
    );
    about(&rows[0], "environment", made.id, "lab");
    acted(&rows[0], "person", Some(w.admin));
    assert_eq!(rows[0].before, Some(state));
    assert_eq!(
        rows[0].detail(),
        json!({
            "changed": ["notice", "entries", "tools"],
            "models_added": [], "models_removed": [],
            "entries_added": [], "entries_removed": ["a2a-agents/tools/weather"],
            "tools_added": ["mcp-servers/tools/alpha: every tool"],
            "tools_removed": ["mcp-servers/tools/alpha: search"],
        })
    );
    assert_eq!(rows[1].detail()["changed"], json!(["owner"]));
    assert_eq!(change(&rows[1], "owner"), (json!(w.admin), json!(w.owen)));
    let emails = (json!("admin@example.com"), json!("owen@example.com"));
    assert_eq!(change(&rows[1], "owner_email"), emails);

    w.store.delete_environment(&lab, &w.admins).await.unwrap();
    let row = one(&w.store, "environment.deleted").await;
    acted(&row, "person", Some(w.admin));
    about(&row, "environment", made.id, "lab");
    assert_eq!(row.after, None);
    assert_eq!(row.before.unwrap()["owner_email"], "owen@example.com");
}

#[tokio::test]
async fn new_access_groups_have_a_row_of_their_own() {
    let w = world().await;
    let mut spec = team();
    spec.access_groups = vec!["bots".into(), "github/ops".into()];
    w.save(spec.clone()).await;
    let rows = w.since(w.made).await;
    assert_eq!(names(&rows), ["environment.access_changed"]);
    acted(&rows[0], "person", Some(w.admin));
    about(&rows[0], "environment", w.env_id().await, "team");
    let groups = change(&rows[0], "access_groups");
    assert_eq!(
        groups,
        (json!(["github/eng", "bots"]), json!(["bots", "github/ops"]))
    );
    assert_eq!(
        rows[0].detail(),
        json!({"groups_added": ["github/ops"], "groups_removed": ["github/eng"]})
    );

    // With another change, both rows.
    spec.access_groups.pop();
    spec.description = "Smaller.".into();
    w.save(spec).await;
    let rows = w.since(w.made + 1).await;
    assert_eq!(
        names(&rows),
        ["environment.updated", "environment.access_changed"]
    );
    assert_eq!(
        rows[0].detail()["changed"],
        json!(["description", "access_groups"])
    );
}

#[tokio::test]
async fn a_group_list_longer_than_the_environments_share_is_whole_there() {
    let w = world().await;
    let groups: Vec<String> = (0..250).map(|i| format!("github/{i:0>40}")).collect();
    let mut spec = team();
    spec.access_groups = groups.clone();
    spec.description = "Many.".into();
    w.save(spec.clone()).await;
    let rows = w.since(w.made).await;
    assert_eq!(
        names(&rows),
        ["environment.updated", "environment.access_changed"]
    );
    let access = rows[1].clone();
    assert_eq!(access.after.unwrap()["access_groups"], json!(groups));
    let updated = one(&w.store, "environment.updated").await;
    let cut = updated.after.unwrap()["access_groups"].clone();
    let last = cut.as_array().unwrap().last().unwrap().clone();
    assert!(last.as_str().unwrap().starts_with("… and "), "{last}");

    // Past its own room, it says so too.
    spec.access_groups = (0..600).map(|i| format!("github/{i:0>40}")).collect();
    w.save(spec).await;
    let rows = w.since(w.made + 2).await;
    assert_eq!(names(&rows), ["environment.access_changed"]);
    let after = rows[0].after.clone().unwrap();
    let last = after["access_groups"].as_array().unwrap().last().unwrap();
    assert!(last.as_str().unwrap().starts_with("… and "), "{last}");
    assert_eq!(rows[0].detail().get("dropped"), None);
}

/// Each is recorded when nothing else changed.
#[tokio::test]
async fn new_scopes_or_one_new_default_are_recorded() {
    let w = world().await;
    let found = vec![signed_in_entry("alpha"), a2a_entry("weather", "1.0.0")];
    w.found("tools", "c2", found).await;
    w.apply("tools").await;
    w.gemini_models(&[model("gemini-pro")]).await;
    let scoped = |scopes: &[&str]| {
        let mut spec = team();
        spec.models.push(model("gemini-pro"));
        let scopes = scopes.iter().map(|s| (*s).to_owned()).collect();
        spec.mcp_servers[0].scopes = Some(scopes);
        spec
    };
    w.save(scoped(&["read"])).await;

    let before = w.count().await;
    let mut spec = scoped(&["read", "write"]);
    w.save(spec.clone()).await;
    let rows = w.since(before).await;
    assert_eq!(names(&rows), ["environment.updated"]);
    assert_eq!(rows[0].detail()["changed"], json!(["scopes"]));
    let path = "mcp-servers/tools/alpha";
    assert_eq!(
        change(&rows[0], "scopes"),
        (
            json!([format!("{path}: read")]),
            json!([format!("{path}: read"), format!("{path}: write")])
        )
    );

    // Every API reaches a model of a Gemini provider.
    for field in ["default_anthropic", "default_openai", "default_gemini"] {
        let defaults = &mut spec.default_models;
        let default = match field {
            "default_anthropic" => &mut defaults.anthropic,
            "default_openai" => &mut defaults.openai,
            _ => &mut defaults.gemini,
        };
        *default = Some(model("gemini-pro"));
        let before = w.count().await;
        w.save(spec.clone()).await;
        let rows = w.since(before).await;
        assert_eq!(names(&rows), ["environment.updated"], "{field}");
        assert_eq!(rows[0].detail()["changed"], json!([field]));
        assert_eq!(change(&rows[0], field), (json!(null), json!("gemini-pro")));
    }
}

fn longest_env() -> EnvName {
    EnvName::parse(&"e".repeat(63)).unwrap()
}

/// An environment with more in each list than a record keeps, `n` telling one
/// from another: nothing in it is shared by two. An item takes 128 bytes of
/// JSON (96 a group, 64 an entry), so that each list fills the room it has.
fn huge(n: usize) -> EnvironmentSpec {
    let named = |what: &str, len: usize| -> Vec<String> {
        let pad = |i: usize| format!("{what}{n}{}{i:0>3}", "x".repeat(len - what.len() - 4));
        (0..60).map(pad).collect()
    };
    let refs = |what: &str| -> Vec<EntryRef> {
        let names = named(what, 43);
        let refs = names.iter().map(|n| format!("{n}@tools"));
        refs.map(|r| EntryRef::parse(&r).unwrap()).collect()
    };
    let label = |i: usize| (format!("k{n}{i:0>60}"), "v".repeat(62));
    let models: Vec<ModelName> = named("m", 125).iter().map(|m| model(m)).collect();
    // Six bytes to a character once escaped, or four.
    let text = if n == 1 { "\u{1}" } else { "𝕏" };
    let mut spec = EnvironmentSpec {
        description: format!("{}{n}", text.repeat(3_000)),
        notice: format!("{}{n}", text.repeat(3_000)),
        access_groups: named("github/\"\\", 91),
        small_model: Some(models[0].clone()),
        models,
        labels: Labels::new((0..32).map(label).collect()).unwrap(),
        a2a_agents: Vec::new(),
        ..EnvironmentSpec::new(longest_env())
    };
    spec.default_models.anthropic = Some(spec.models[1].clone());
    spec.default_models.openai = Some(spec.models[2].clone());
    spec.default_models.gemini = Some(spec.models[3].clone());
    spec.mcp_servers = refs("s")
        .into_iter()
        .map(|server| McpServerUse {
            server,
            tools: Some(named("t", 62)),
            scopes: Some(named("o", 62)),
        })
        .collect();
    spec
}

#[tokio::test]
async fn the_largest_environment_fits_a_record() {
    let w = world().await;
    let mut found = vec![mcp_entry("alpha"), a2a_entry("weather", "1.0.0")];
    let mut models = Vec::new();
    for n in 1..=2 {
        let spec = huge(n);
        models.extend(spec.models);
        let servers = spec.mcp_servers.iter().map(|u| u.server.name.as_str());
        found.extend(servers.map(signed_in_entry));
    }
    w.gemini_models(&models).await;
    sync(&w.store, &w.sb, "c2", found).await;
    let tools = SourceName::parse("tools").unwrap();
    w.store
        .apply_source(&tools, now(), &w.admins)
        .await
        .unwrap();
    // Whose name is the longest too.
    let long = "𝕏".repeat(254);
    let owner = common::person(&w.store, &long, &["eng"]).await;
    w.save(EnvironmentSpec::new(longest_env())).await;

    let before = w.count().await;
    for n in 1..=2 {
        let mut spec = huge(n);
        spec.owner = Some(owner);
        w.save(spec.clone()).await;
        // What was stored is what was sent: the same again changes nothing.
        let made = w.count().await;
        w.save(spec).await;
        assert_eq!(w.count().await, made);
    }
    let rows = w.since(before).await;
    let both = ["environment.updated", "environment.access_changed"];
    assert_eq!(names(&rows), [both, both].concat());
    for row in &rows {
        for state in [&row.before, &row.after] {
            let state = state.as_ref().unwrap();
            assert_eq!(state.get("dropped"), None, "{}", row.event);
            assert!(state.get("access_groups").is_some());
        }
        assert_eq!(row.detail().get("dropped"), None, "{}", row.event);
    }
    let changed = rows[2].detail()["changed"].clone();
    assert_eq!(
        changed,
        json!([
            "description",
            "notice",
            "access_groups",
            "models",
            "default_anthropic",
            "default_openai",
            "default_gemini",
            "small_model",
            "labels",
            "entries",
            "tools",
            "scopes"
        ])
    );
}

#[tokio::test]
async fn a_change_past_a_lists_cut_names_what_changed() {
    let w = world().await;
    let tools: Vec<String> = (0..90).map(|i| format!("tool_{i:0>60}")).collect();
    let mut all: Vec<&str> = tools.iter().map(String::as_str).collect();
    let mut spec = with_tools(&all);
    spec.notice = "n".repeat(300);
    w.save(spec).await;
    all.push("late");
    let mut spec = with_tools(&all);
    spec.notice = format!("{}!", "n".repeat(300));
    w.save(spec.clone()).await;
    let rows = of(w.store.pool(), "environment.updated").await;
    // The states look alike, cut where they are.
    for field in ["tools", "notice"] {
        let (was, is) = change(&rows[1], field);
        // But for how many more there were.
        let kept = |list: &Value| match list {
            Value::Array(items) => json!(items[..items.len() - 1]),
            text => text.clone(),
        };
        assert_eq!(kept(&was), kept(&is));
    }
    let detail = rows[1].detail();
    assert_eq!(detail["changed"], json!(["notice", "tools"]));
    let late = json!(["mcp-servers/tools/alpha: late"]);
    assert_eq!(detail["tools_added"], late);
    assert_eq!(detail["tools_removed"], json!([]));

    // A list dropped is every tool, not fewer.
    spec.mcp_servers[0].tools = None;
    w.save(spec).await;
    let rows = of(w.store.pool(), "environment.updated").await;
    let every = json!(["mcp-servers/tools/alpha: every tool"]);
    assert_eq!(rows[2].detail()["tools_added"], every);
    assert_eq!(rows[2].after.clone().unwrap()["tools"], every);
}

#[tokio::test]
async fn a_save_racing_a_save_records_the_right_before() {
    let w = world().await;
    let mut tx = w.store.pool().begin().await.unwrap();
    sqlx::query("update environments set description = 'Theirs.' where name = 'team'")
        .execute(&mut *tx)
        .await
        .unwrap();
    let (store, admin, admins) = (w.store.clone(), w.admin, w.admins.clone());
    let spec = EnvironmentSpec {
        description: "Mine.".into(),
        ..team()
    };
    let save = waits(&w.store, async move {
        store.upsert_environment(spec, admin, &admins).await
    })
    .await;
    tx.commit().await.unwrap();
    save.await.unwrap().unwrap();
    let row = one(&w.store, "environment.updated").await;
    let descriptions = (json!("Theirs."), json!("Mine."));
    assert_eq!(change(&row, "description"), descriptions);
}

#[tokio::test]
async fn an_environment_made_meanwhile_is_a_conflict_for_a_create_and_an_update_for_a_put() {
    for put in [false, true] {
        let w = world().await;
        let mut tx = w.store.pool().begin().await.unwrap();
        sqlx::query(
            "insert into environments (name, description, owner_id) values ('lab', 'Theirs.', $1)",
        )
        .bind(w.owen)
        .execute(&mut *tx)
        .await
        .unwrap();
        let (store, admin, admins) = (w.store.clone(), w.admin, w.admins.clone());
        let spec = EnvironmentSpec {
            name: EnvName::parse("lab").unwrap(),
            description: "Mine.".into(),
            ..team()
        };
        let save = waits(&w.store, async move {
            if put {
                store.upsert_environment(spec, admin, &admins).await
            } else {
                store.create_environment(spec, admin, &admins).await
            }
        })
        .await;
        tx.commit().await.unwrap();
        let saved = save.await.unwrap();
        let rows = w.since(w.made).await;
        if put {
            assert_eq!(saved.unwrap().owner, Some(w.owen));
            assert_eq!(
                names(&rows),
                ["environment.updated", "environment.access_changed"]
            );
            let descriptions = (json!("Theirs."), json!("Mine."));
            assert_eq!(change(&rows[0], "description"), descriptions);
        } else {
            assert!(matches!(saved, Err(StoreError::Conflict(_))), "{saved:?}");
            assert!(rows.is_empty(), "{:?}", names(&rows));
        }
    }
}

#[tokio::test]
async fn a_save_whose_owner_changed_meanwhile_keeps_the_new_owner() {
    for git in [false, true] {
        let w = world().await;
        let mut tx = w.store.pool().begin().await.unwrap();
        sqlx::query("update environments set owner_id = $1 where name = 'team'")
            .bind(w.owen)
            .execute(&mut *tx)
            .await
            .unwrap();
        let (store, admin, admins) = (w.store.clone(), w.admin, w.admins.clone());
        let spec = EnvironmentSpec {
            description: "Mine.".into(),
            ..team()
        };
        let save = waits(&w.store, async move {
            if git {
                let path = "environments/team.yaml";
                store
                    .apply_git_environment(spec, path, admin, &admins)
                    .await
            } else {
                store.upsert_environment(spec, admin, &admins).await
            }
        })
        .await;
        tx.commit().await.unwrap();
        assert_eq!(save.await.unwrap().unwrap().owner, Some(w.owen));
        let row = one(&w.store, "environment.updated").await;
        assert_eq!(change(&row, "owner"), (json!(w.owen), json!(w.owen)));
        assert_eq!(row.detail()["changed"], json!(["description"]));
    }
}

/// Holds a person's row, which a save locks when they own the environment,
/// and answers the session that holds it.
async fn holding(store: &Store, person: Uuid) -> (sqlx::Transaction<'static, sqlx::Postgres>, i32) {
    let mut tx = store.pool().begin().await.unwrap();
    let pid = sqlx::query_scalar(
        "with held as (update users set name = name where id = $1 returning id) \
         select pg_backend_pid() from held",
    )
    .bind(person)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    (tx, pid)
}

/// Each try finds that the owner it read has changed: after three, the save
/// says so instead of trying for ever.
#[tokio::test]
async fn a_save_that_keeps_losing_is_a_conflict() {
    let w = world().await;
    let mut held = Vec::new();
    for owner in [w.admin, w.owen, w.ada] {
        held.push(holding(&w.store, owner).await);
    }
    let (store, admin, admins) = (w.store.clone(), w.admin, w.admins.clone());
    let spec = EnvironmentSpec {
        description: "Mine.".into(),
        ..team()
    };
    let save = tokio::spawn(async move { store.upsert_environment(spec, admin, &admins).await });
    for ((tx, pid), next) in held.into_iter().zip([w.owen, w.ada, w.admin]) {
        // It has read the owner, and waits for their row.
        loop {
            let waits: bool = sqlx::query_scalar(
                "select exists (select 1 from pg_stat_activity \
                 where $1 = any(pg_blocking_pids(pid)))",
            )
            .bind(pid)
            .fetch_one(w.store.pool())
            .await
            .unwrap();
            if waits {
                break;
            }
            assert!(!save.is_finished());
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        sqlx::query("update environments set owner_id = $1 where name = 'team'")
            .bind(next)
            .execute(w.store.pool())
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let lost = save.await.unwrap();
    let Err(StoreError::Conflict(why)) = &lost else {
        panic!("{lost:?}");
    };
    assert!(why.contains("try again"), "{why}");
    assert_eq!(w.count().await, w.made);
}

/// Its path is Git mode's own business: kept, and not a change to record.
#[tokio::test]
async fn a_new_path_in_git_is_stored_and_not_recorded() {
    let w = world().await;
    let path = "environments/team.yaml";
    let saved = w
        .store
        .apply_git_environment(team(), path, w.admin, &w.admins)
        .await
        .unwrap();
    assert_eq!(saved.git_path.as_deref(), Some(path));
    assert_eq!(w.count().await, w.made);
}

// ---- deleting an environment ----

async fn budget(w: &World, name: &str, scope: BudgetScope) {
    let new = NewBudget {
        name: name.into(),
        scope,
        limit: MicroUsd(5_000_000),
        window: BudgetWindow {
            kind: WindowKind::Month,
            calendar: true,
        },
    };
    w.store.create_budget(new, &w.admins).await.unwrap();
}

#[tokio::test]
async fn deleting_an_environment_records_its_keys_and_budgets() {
    let w = world().await;
    let (laptop, paused, old, gone) = (
        w.key("laptop").await,
        w.key("paused").await,
        w.key("old").await,
        w.key("gone").await,
    );
    let theirs = w.agent_key("deploys").await;
    w.store
        .set_suspended(&paused.id, true, &w.admins)
        .await
        .unwrap();
    w.store.revoke_key(&gone.id, &w.admins).await.unwrap();
    sqlx::query("update env_keys set expires_at = now() - interval '1 day' where id = $1")
        .bind(old.id.as_str())
        .execute(w.store.pool())
        .await
        .unwrap();
    budget(&w, "pooled", BudgetScope::Environment(env())).await;
    budget(&w, "one key", BudgetScope::Key(laptop.id.clone())).await;
    let ada = |environment| BudgetScope::Person {
        person: w.ada,
        environment,
    };
    budget(&w, "ada here", ada(Some(env()))).await;
    budget(&w, "ada everywhere", ada(None)).await;
    let id = w.env_id().await;

    let before = w.count().await;
    w.store.delete_environment(&env(), &w.admins).await.unwrap();
    let rows = w.since(before).await;
    assert_eq!(
        names(&rows),
        [
            "environment.deleted",
            "key.revoked",
            "key.revoked",
            "key.revoked",
            "agent_key.revoked"
        ]
    );
    about(&rows[0], "environment", id, "team");
    let detail = rows[0].detail();
    assert_eq!(detail["revoked_keys"], 4);
    assert_eq!(
        detail["budgets"],
        json!([
            "ada here: person ada@example.com, 5000000 micro-USD, calendar month",
            format!(
                "one key: key {}, 5000000 micro-USD, calendar month",
                laptop.id
            ),
            "pooled: environment, 5000000 micro-USD, calendar month",
        ])
    );
    for (row, key) in rows[1..].iter().zip([&laptop, &paused, &old, &theirs]) {
        acted(row, "person", Some(w.admin));
        assert_eq!(row.reason.as_deref(), Some("no_environment"));
        assert_eq!(row.environment_name.as_deref(), Some("team"));
        assert_eq!(row.detail()["key_id"], key.id.as_str());
        assert_eq!(change(row, "revoked"), (json!(false), json!(true)));
    }
    assert_eq!(
        change(&rows[2], "suspended"),
        (json!(true), json!(true)),
        "a suspended key is recorded too"
    );
    about(&rows[1], "person", w.ada, "ada@example.com");
    about(&rows[4], "agent", w.bot.id, "report-bot");
    // The budget across environments stays.
    assert_eq!(w.store.list_budgets().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_key_or_budget_made_meanwhile_is_recorded_too() {
    for what in ["key", "budget"] {
        let w = world().await;
        let laptop = w.key("laptop").await;
        let mut tx = w.store.pool().begin().await.unwrap();
        let sql = match what {
            "key" => {
                "insert into env_keys (id, environment_id, owner_id, name, secret_sha256) \
                 select 'abcdefghijkl', environment_id, owner_id, 'meanwhile', \
                 sha256('meanwhile') from env_keys where id = $1"
            }
            _ => {
                "insert into budgets (name, scope, key_id, limit_micro_usd, window_kind, calendar) \
                 values ('meanwhile', 'key', $1, 1, 'day', false)"
            }
        };
        sqlx::query(sql)
            .bind(laptop.id.as_str())
            .execute(&mut *tx)
            .await
            .unwrap();
        let before = w.count().await;
        let (store, admins) = (w.store.clone(), w.admins.clone());
        let deletion = waits(&w.store, async move {
            store.delete_environment(&env(), &admins).await
        })
        .await;
        tx.commit().await.unwrap();
        deletion.await.unwrap().unwrap();
        let rows = w.since(before).await;
        let budgets = rows[0].detail()["budgets"].clone();
        if what == "key" {
            assert_eq!(
                names(&rows),
                ["environment.deleted", "key.revoked", "key.revoked"]
            );
            let mut keys = [&rows[1], &rows[2]].map(|r| r.detail()["key_name"].clone());
            keys.sort_by_key(ToString::to_string);
            assert_eq!(keys, [json!("laptop"), json!("meanwhile")]);
        } else {
            assert_eq!(names(&rows), ["environment.deleted", "key.revoked"]);
            let said = format!("meanwhile: key {}, 1 micro-USD, rolling day", laptop.id);
            assert_eq!(budgets, json!([said]));
        }
    }
}

/// It has a record of its own.
#[tokio::test]
async fn a_budget_deleted_meanwhile_is_not_the_environments() {
    let w = world().await;
    for name in ["kept", "deleted"] {
        budget(&w, name, BudgetScope::Environment(env())).await;
    }
    let mut tx = w.store.pool().begin().await.unwrap();
    sqlx::query("delete from budgets where name = 'deleted'")
        .execute(&mut *tx)
        .await
        .unwrap();
    let (store, admins) = (w.store.clone(), w.admins.clone());
    let deletion = waits(&w.store, async move {
        store.delete_environment(&env(), &admins).await
    })
    .await;
    tx.commit().await.unwrap();
    deletion.await.unwrap().unwrap();
    let row = one(&w.store, "environment.deleted").await;
    assert_eq!(
        row.detail()["budgets"],
        json!(["kept: environment, 5000000 micro-USD, calendar month"])
    );
}

// ---- sources, syncs and entries ----

fn source(name: &str) -> SourceName {
    SourceName::parse(name).unwrap()
}

fn new_source(name: &str, token: Option<&str>) -> NewSource {
    NewSource {
        name: source(name),
        kind: SourceKind::Catalog,
        url: SourceUrl::parse("https://git.example.com/more.git", false).unwrap(),
        git_ref: Some(GitRef::parse("main").unwrap()),
        folder: Folder::parse("catalog").unwrap(),
        username: token.map(|_| "bot".to_owned()),
        token: token.map(str::to_owned),
        allow_private_network: false,
    }
}

impl World {
    /// Records a sync of `source` that ended as `outcome`.
    async fn synced(&self, name: &SourceName, commit: &str, outcome: SyncOutcome) {
        let now = now();
        let record = SyncRecord {
            settings_at: None,
            commit: Some(commit.into()),
            started_at: now,
            finished_at: now,
            outcome,
        };
        self.store
            .record_sync(&self.sb, name, record, now + Duration::HOUR, &self.admins)
            .await
            .unwrap();
    }

    async fn found(&self, name: &str, commit: &str, entries: Vec<FoundEntry>) {
        let found = SyncFound {
            entries,
            ..SyncFound::default()
        };
        self.synced(&source(name), commit, SyncOutcome::Ok(found))
            .await;
    }

    async fn apply(&self, name: &str) {
        self.store
            .apply_source(&source(name), now(), &self.admins)
            .await
            .unwrap();
    }

    async fn source_id(&self, name: &str) -> Uuid {
        let name = if name == "environments" {
            SourceName::git_mode()
        } else {
            source(name)
        };
        self.store.get_source(&name).await.unwrap().id
    }
}

/// What the world's source has at first.
fn both() -> Vec<FoundEntry> {
    vec![mcp_entry("alpha"), a2a_entry("weather", "1.0.0")]
}

#[tokio::test]
async fn a_sources_life_is_recorded() {
    let w = world().await;
    let made = w
        .store
        .add_source(&w.sb, new_source("more", Some("t0ken")), w.owen, &w.admins)
        .await
        .unwrap();
    let rows = w.since(w.made).await;
    assert_eq!(names(&rows), ["catalog_source.created"]);
    let row = &rows[0];
    acted(row, "person", Some(w.admin));
    about(row, "catalog_source", made.id, "more");
    let state = json!({
        "kind": "catalog", "url": "https://git.example.com/more.git", "ref": "main",
        "folder": "catalog", "username": "bot", "has_token": true,
        "allow_private_network": false,
    });
    assert_eq!((&row.before, &row.after), (&None, &Some(state.clone())));
    assert_eq!(row.detail(), json!({"secret_replaced": true}));

    let patch = SourcePatch {
        git_ref: Some(None),
        username: Some(None),
        token: Some(None),
        ..SourcePatch::default()
    };
    w.store
        .update_source(&w.sb, &source("more"), patch, &w.admins)
        .await
        .unwrap();
    let row = one(&w.store, "catalog_source.updated").await;
    acted(&row, "person", Some(w.admin));
    about(&row, "catalog_source", made.id, "more");
    assert_eq!(row.before, Some(state));
    assert_eq!(change(&row, "ref"), (json!("main"), json!(null)));
    assert_eq!(change(&row, "has_token"), (json!(true), json!(false)));
    assert_eq!(row.detail(), json!({}));

    // What went with it is counted.
    let mut card = a2a_entry("bot", "1.0.0");
    card.path = "bot.yaml".into();
    w.found(
        "more",
        "m1",
        vec![mcp_entry("beta"), mcp_entry("gamma"), card],
    )
    .await;
    let key = |kind, name: &str| EntryKey {
        source: source("more"),
        ..entry(kind, name)
    };
    for client in ["one", "two"] {
        w.store
            .set_admin_oauth_client(
                &w.sb,
                &key(EntryKind::McpServer, "beta"),
                &format!("https://{client}.example.com"),
                client,
                &Secret::new("s"),
                &w.admins,
            )
            .await
            .unwrap();
    }
    w.store
        .set_agent_credential(
            &w.sb,
            &key(EntryKind::A2aAgent, "bot"),
            "x-api-key",
            &Secret::new("s"),
            &w.admins,
        )
        .await
        .unwrap();
    w.store
        .request_grants(
            &bot_name(),
            &key(EntryKind::A2aAgent, "bot"),
            &["*".into()],
            w.ada,
            now(),
            &w.adas,
        )
        .await
        .unwrap();
    w.store
        .delete_source(&source("more"), &w.admins)
        .await
        .unwrap();
    let row = one(&w.store, "catalog_source.deleted").await;
    acted(&row, "person", Some(w.admin));
    about(&row, "catalog_source", made.id, "more");
    assert_eq!(row.after, None);
    assert_eq!(row.before.clone().unwrap()["folder"], "catalog");
    assert_eq!(
        row.detail(),
        json!({"entries": 3, "mcp_clients": 1, "agent_credentials": 1, "tool_grants": 1})
    );
}

#[tokio::test]
async fn a_sources_first_token_is_kept_and_recorded() {
    let w = world().await;
    w.store
        .add_source(&w.sb, new_source("more", None), w.owen, &w.admins)
        .await
        .unwrap();
    let before = w.count().await;
    let patch = SourcePatch {
        token: Some(Some("t".into())),
        ..SourcePatch::default()
    };
    let saved = w
        .store
        .update_source(&w.sb, &source("more"), patch, &w.admins)
        .await
        .unwrap();
    assert!(saved.has_token);
    let rows = w.since(before).await;
    assert_eq!(names(&rows), ["catalog_source.updated"]);
    assert_eq!(rows[0].detail(), json!({"secret_replaced": true}));
}

#[tokio::test]
async fn two_edits_of_a_source_at_once_both_stay() {
    let w = world().await;
    let mut tx = w.store.pool().begin().await.unwrap();
    sqlx::query("update catalog_sources set folder = 'theirs' where name = 'tools'")
        .execute(&mut *tx)
        .await
        .unwrap();
    let store = w.store.clone();
    let (sb, admins) = (
        SecretBox::from_base64_key(common::TEST_ENCRYPTION_KEY).unwrap(),
        w.admins.clone(),
    );
    let patch = SourcePatch {
        git_ref: Some(Some(GitRef::parse("mine").unwrap())),
        ..SourcePatch::default()
    };
    let edit = waits(&w.store, async move {
        store
            .update_source(&sb, &source("tools"), patch, &admins)
            .await
    })
    .await;
    tx.commit().await.unwrap();
    let saved = edit.await.unwrap().unwrap();
    assert_eq!(saved.folder.as_str(), "theirs");
    assert_eq!(saved.git_ref.unwrap().as_str(), "mine");
    let row = one(&w.store, "catalog_source.updated").await;
    assert_eq!(change(&row, "folder"), (json!("theirs"), json!("theirs")));
    assert_eq!(change(&row, "ref"), (json!(null), json!("mine")));
}

#[tokio::test]
async fn a_first_sync_records_its_apply() {
    let w = world().await;
    let id = w.source_id("tools").await;
    let store = &w.store;
    let synced = one(store, "catalog_source.synced").await;
    let applied = one(store, "catalog_source.applied").await;
    for row in [&synced, &applied] {
        // The scheduler asked for it.
        acted(row, "system", None);
        about(row, "catalog_source", id, "tools");
    }
    assert_eq!(
        synced.detail(),
        json!({"commit": "c1", "new": 2, "updated": 0, "missing": 0})
    );
    let commits = (Some(json!({"commit": null})), Some(json!({"commit": "c1"})));
    assert_eq!((applied.before.clone(), applied.after.clone()), commits);
    let paths = json!(["a2a-agents/tools/weather", "mcp-servers/tools/alpha"]);
    assert_eq!(
        applied.detail(),
        json!({
            "updated": 2, "removed": 0, "refused": 0,
            "updated_entries": paths, "removed_entries": [], "refused_entries": [],
        })
    );
    // Nothing found is still a first sync, and its apply.
    store
        .add_source(&w.sb, new_source("more", None), w.owen, &w.admins)
        .await
        .unwrap();
    let before = w.count().await;
    w.found("more", "m1", Vec::new()).await;
    let rows = w.since(before).await;
    assert_eq!(
        names(&rows),
        ["catalog_source.synced", "catalog_source.applied"]
    );
    acted(&rows[0], "person", Some(w.admin));
}

#[tokio::test]
async fn a_sync_that_finds_nothing_new_is_not_recorded() {
    let w = world().await;
    w.found("tools", "c2", both()).await;
    w.synced(&source("tools"), "c2", SyncOutcome::Unchanged)
        .await;
    // Something new waits for its apply, and is found again meanwhile.
    let newer = || vec![mcp_entry("alpha"), a2a_entry("weather", "2.0.0")];
    w.found("tools", "c3", newer()).await;
    w.found("tools", "c3", newer()).await;
    let rows = w.since(w.made).await;
    assert_eq!(names(&rows), ["catalog_source.synced"]);
    assert_eq!(rows[0].detail()["commit"], "c3");
}

#[tokio::test]
async fn a_failed_sync_is_not_recorded() {
    let w = world().await;
    let failed = SyncOutcome::Failed("no such ref".into());
    w.synced(&source("tools"), "c2", failed).await;
    assert_eq!(w.count().await, w.made);
}

#[tokio::test]
async fn a_sync_is_one_record_with_counts() {
    let w = world().await;
    let found = vec![mcp_entry("beta"), a2a_entry("weather", "2.0.0")];
    w.found("tools", "c2", found).await;
    let rows = w.since(w.made).await;
    assert_eq!(names(&rows), ["catalog_source.synced"]);
    acted(&rows[0], "person", Some(w.admin));
    assert_eq!((&rows[0].before, &rows[0].after), (&None, &None));
    assert_eq!(
        rows[0].detail(),
        json!({"commit": "c2", "new": 1, "updated": 1, "missing": 1})
    );
}

#[tokio::test]
async fn an_entry_newly_missing_is_recorded_once() {
    let w = world().await;
    let left = || vec![mcp_entry("alpha")];
    w.found("tools", "c2", left()).await;
    assert_eq!(w.count().await, w.made + 1);
    // Neither an unchanged nor a failed sync in between is what it compares
    // itself with.
    w.synced(&source("tools"), "c2", SyncOutcome::Unchanged)
        .await;
    w.found("tools", "c3", left()).await;
    w.synced(&source("tools"), "c3", SyncOutcome::Failed("no".into()))
        .await;
    w.found("tools", "c3", left()).await;
    assert_eq!(w.count().await, w.made + 1);
    // It came back, and is what it was: the last sync missed it.
    w.found("tools", "c4", both()).await;
    let rows = w.since(w.made).await;
    let missing: Vec<Value> = rows.iter().map(|r| r.detail()["missing"].clone()).collect();
    assert_eq!(missing, [json!(1), json!(0)]);
}

#[tokio::test]
async fn an_apply_is_recorded() {
    let w = world().await;
    w.found(
        "tools",
        "c2",
        vec![mcp_entry("beta"), a2a_entry("weather", "2.0.0")],
    )
    .await;
    let before = w.count().await;
    w.apply("tools").await;
    let rows = w.since(before).await;
    let applied: Vec<&AuditRow> = rows
        .iter()
        .filter(|r| r.event == "catalog_source.applied")
        .collect();
    assert_eq!(applied.len(), 1);
    let row = applied[0];
    acted(row, "person", Some(w.admin));
    about(row, "catalog_source", w.source_id("tools").await, "tools");
    assert_eq!(change(row, "commit"), (json!("c1"), json!("c2")));
    assert_eq!(
        row.detail(),
        json!({
            "updated": 2, "removed": 1, "refused": 0,
            "updated_entries": ["a2a-agents/tools/weather", "mcp-servers/tools/beta"],
            "removed_entries": ["mcp-servers/tools/alpha"], "refused_entries": [],
        })
    );
    // Applied again with nothing in it, the commit still moves.
    let found = vec![mcp_entry("beta"), a2a_entry("weather", "2.0.0")];
    w.found("tools", "c3", found).await;
    w.apply("tools").await;
    let rows = of(w.store.pool(), "catalog_source.applied").await;
    assert_eq!(change(&rows[2], "commit"), (json!("c2"), json!("c3")));
    assert_eq!(rows[2].detail()["updated"], 0);
}

/// Another source took its name after the sync that found it, which reported
/// no refusal.
#[tokio::test]
async fn an_apply_names_what_it_refused() {
    let w = world().await;
    let mut found = both();
    found.push(local_entry("shared"));
    w.found("tools", "c2", found).await;
    w.store
        .add_source(&w.sb, new_source("more", None), w.owen, &w.admins)
        .await
        .unwrap();
    w.found("more", "m1", vec![local_entry("shared")]).await;
    let before = w.count().await;
    w.apply("tools").await;
    let rows = w.since(before).await;
    assert_eq!(names(&rows), ["catalog_source.applied"]);
    assert_eq!(
        rows[0].detail(),
        json!({
            "updated": 0, "removed": 0, "refused": 1,
            "updated_entries": [], "removed_entries": [],
            "refused_entries": ["mcp-servers/tools/shared"],
        })
    );
}

#[tokio::test]
async fn the_largest_apply_keeps_its_counts() {
    let w = world().await;
    let many = |what: &str| -> Vec<FoundEntry> {
        (0..120)
            .map(|i| mcp_entry(&format!("{what}{i:0>50}")))
            .collect()
    };
    w.store
        .add_source(&w.sb, new_source("more", None), w.owen, &w.admins)
        .await
        .unwrap();
    w.found("more", "m1", many("old")).await;
    // Local servers' names belong to one source each, so none of these is
    // refused; what is new and what is gone is long enough.
    w.found("more", "m2", many("new")).await;
    w.apply("more").await;
    let rows = of(w.store.pool(), "catalog_source.applied").await;
    let detail = rows.last().unwrap().detail();
    assert_eq!(
        (&detail["updated"], &detail["removed"]),
        (&json!(120), &json!(120))
    );
    for list in ["updated_entries", "removed_entries"] {
        let list = detail[list].as_array().unwrap();
        assert!(list.last().unwrap().as_str().unwrap().starts_with("… and "));
        assert!(list.len() > 5, "{list:?}");
    }

    // Git mode's.
    w.git_mode("r3ad", "wr1te", w.admin).await;
    let long = |what: &str| -> Vec<String> { (0..80).map(|i| format!("{what}{i:0>50}")).collect() };
    let refused = long("refused");
    let report = json!({
        "applied": long("applied"),
        "refused": refused.iter().map(|n| json!({
            "path": format!("environments/{n}.yaml"), "name": n, "fields": [],
        })).collect::<Vec<_>>(),
        "not_in_git": long("gone"),
    });
    w.git_applied("g1", report).await;
    let detail = one(&w.store, "git_mode.applied").await.detail();
    assert_eq!(detail["applied"], 80);
    assert_eq!(detail["refused"], 80);
    assert_eq!(detail["not_in_git"], 80);
    for list in ["refused_environments", "not_in_git_environments"] {
        assert!(detail[list].as_array().unwrap().len() > 5, "{list}");
    }
}

#[tokio::test]
async fn an_entrys_new_owner_is_recorded() {
    let w = world().await;
    w.store
        .set_entry_owner(&alpha(), w.ada, &w.admins)
        .await
        .unwrap();
    let rows = w.since(w.made).await;
    assert_eq!(names(&rows), ["catalog.entry_owner_changed"]);
    acted(&rows[0], "person", Some(w.admin));
    about(&rows[0], "mcp_server", w.alpha, "mcp-servers/tools/alpha");
    let was = json!({"owner": w.owen, "owner_email": "owen@example.com"});
    let is = json!({"owner": w.ada, "owner_email": "ada@example.com"});
    assert_eq!((&rows[0].before, &rows[0].after), (&Some(was), &Some(is)));
}

/// The applied revision of an entry: its commit and digest.
async fn revision(w: &World, entry: &EntryKey) -> (Value, Value) {
    let entry = w.store.get_entry(entry).await.unwrap();
    let applied = entry.applied.unwrap();
    (json!(applied.commit), json!(applied.digest))
}

#[tokio::test]
async fn a_quarantine_and_its_lifting_are_recorded() {
    let w = world().await;
    let (commit, digest) = revision(&w, &alpha()).await;
    let t = now();
    w.store
        .quarantine(&alpha(), "leaks tokens", w.admin, t, &w.admins)
        .await
        .unwrap();
    w.store
        .lift_quarantine(&alpha(), w.admin, t, &w.admins)
        .await
        .unwrap();
    let rows = w.since(w.made).await;
    assert_eq!(
        names(&rows),
        [
            "catalog.entry_quarantined",
            "catalog.entry_quarantine_lifted"
        ]
    );
    for row in &rows {
        acted(row, "person", Some(w.admin));
        about(row, "mcp_server", w.alpha, "mcp-servers/tools/alpha");
        assert_eq!(
            row.detail(),
            json!({"reason": "leaks tokens", "commit": commit, "digest": digest})
        );
    }

    // One found by a sync nobody has applied has no revision in use.
    let mut found = both();
    found.push(mcp_entry("beta"));
    w.found("tools", "c2", found).await;
    let beta = entry(EntryKind::McpServer, "beta");
    w.store
        .quarantine(&beta, "unread", w.admin, now(), &w.admins)
        .await
        .unwrap();
    let rows = of(w.store.pool(), "catalog.entry_quarantined").await;
    assert_eq!(
        rows[1].detail(),
        json!({"reason": "unread", "commit": null, "digest": null})
    );
}

#[tokio::test]
async fn deleting_an_entry_keeps_its_quarantine_records() {
    let w = world().await;
    w.store
        .quarantine(&alpha(), "leaks tokens", w.admin, now(), &w.admins)
        .await
        .unwrap();
    w.store.delete_environment(&env(), &w.admins).await.unwrap();
    w.store
        .delete_source(&source("tools"), &w.admins)
        .await
        .unwrap();
    let left: i64 = sqlx::query_scalar("select count(*) from catalog_quarantines")
        .fetch_one(w.store.pool())
        .await
        .unwrap();
    assert_eq!(left, 0);
    let row = one(&w.store, "catalog.entry_quarantined").await;
    about(&row, "mcp_server", w.alpha, "mcp-servers/tools/alpha");
    assert_eq!(row.detail()["reason"], "leaks tokens");
}

// ---- Git mode ----

fn git_settings(token: Option<&str>, github: &str) -> GitModeSettings {
    GitModeSettings {
        url: SourceUrl::parse("https://git.example.com/envs.git", false).unwrap(),
        git_ref: Some(GitRef::parse("main").unwrap()),
        folder: Folder::default(),
        username: None,
        token: token.map(str::to_owned),
        allow_private_network: false,
        github_api_url: "https://api.github.com".into(),
        github_token: github.into(),
    }
}

impl World {
    async fn git_mode(&self, token: &str, github: &str, owner: Uuid) {
        let settings = git_settings(Some(token), github);
        self.store
            .enable_git_mode(&self.sb, settings, owner, &self.admins)
            .await
            .unwrap();
    }

    /// Records a sync of Git mode's source with `report`.
    async fn git_applied(&self, commit: &str, report: Value) {
        let found = SyncFound {
            environments: report,
            ..SyncFound::default()
        };
        self.synced(&SourceName::git_mode(), commit, SyncOutcome::Ok(found))
            .await;
    }
}

#[tokio::test]
async fn git_modes_life_is_recorded() {
    let w = world().await;
    w.git_mode("read", "write", w.admin).await;
    let id = w.source_id("environments").await;
    let state = json!({
        "url": "https://git.example.com/envs.git", "ref": "main", "folder": "",
        "username": null, "has_token": true, "allow_private_network": false,
        "github_api_url": "https://api.github.com",
        "owner": w.admin, "owner_email": "admin@example.com",
    });
    let rows = w.since(w.made).await;
    // Its source is part of it, with no row of its own.
    assert_eq!(names(&rows), ["git_mode.enabled"]);
    acted(&rows[0], "person", Some(w.admin));
    about(&rows[0], "git_mode", id, "environments");
    assert_eq!(
        (&rows[0].before, &rows[0].after),
        (&None, &Some(state.clone()))
    );
    assert_eq!(rows[0].detail(), json!({"secret_replaced": true}));

    let report = json!({
        "applied": ["dev", "team"],
        "refused": [
            {"path": "environments/bad.yaml", "name": null, "fields": []},
            {"path": "environments/ops.yaml", "name": "ops", "fields": []},
        ],
        "not_in_git": ["old"],
    });
    w.git_applied("g1", report.clone()).await;
    // The same commit again, as after a `PUT` of the settings.
    w.git_applied("g1", report).await;
    let rows = w.since(w.made + 1).await;
    assert_eq!(names(&rows), ["git_mode.applied", "git_mode.applied"]);
    for (row, was) in rows.iter().zip([json!(null), json!("g1")]) {
        about(row, "git_mode", id, "environments");
        assert_eq!(change(row, "commit"), (was, json!("g1")));
        assert_eq!(
            row.detail(),
            json!({
                "applied": 2, "refused": 2, "not_in_git": 1,
                "refused_environments": ["environments/bad.yaml", "ops"],
                "not_in_git_environments": ["old"],
            })
        );
    }
    // A sync that ends otherwise applied nothing.
    let git = SourceName::git_mode();
    w.synced(&git, "g1", SyncOutcome::Unchanged).await;
    w.synced(&git, "g2", SyncOutcome::Failed("no".into())).await;
    assert_eq!(w.count().await, w.made + 3);

    // Changed: by its own route, and by a source's were one to reach it.
    w.store
        .enable_git_mode(&w.sb, git_settings(None, "write"), w.owen, &w.admins)
        .await
        .unwrap();
    let patch = SourcePatch {
        folder: Some(Folder::parse("envs").unwrap()),
        ..SourcePatch::default()
    };
    w.store
        .update_source(&w.sb, &git, patch, &w.admins)
        .await
        .unwrap();
    let rows = w.since(w.made + 3).await;
    assert_eq!(names(&rows), ["git_mode.updated", "git_mode.updated"]);
    assert_eq!(rows[0].before, Some(state));
    assert_eq!(change(&rows[0], "has_token"), (json!(true), json!(false)));
    assert_eq!(change(&rows[0], "owner"), (json!(w.admin), json!(w.owen)));
    assert_eq!(change(&rows[1], "folder"), (json!(""), json!("envs")));
    assert_eq!(rows[1].detail(), json!({}));
    about(&rows[1], "git_mode", id, "environments");

    w.store.disable_git_mode(&w.admins).await.unwrap();
    let row = one(&w.store, "git_mode.disabled").await;
    acted(&row, "person", Some(w.admin));
    about(&row, "git_mode", id, "environments");
    assert_eq!(
        (&row.before.unwrap()["folder"], row.after),
        (&json!("envs"), None)
    );

    // Turned on again, it starts over; and deleted as a source, it is off.
    w.git_mode("read", "write", w.admin).await;
    w.store.delete_source(&git, &w.admins).await.unwrap();
    let rows = w.since(w.made + 6).await;
    assert_eq!(names(&rows), ["git_mode.enabled", "git_mode.disabled"]);
    assert_eq!(rows[1].before.clone().unwrap()["owner"], json!(w.admin));
    assert!(w.store.git_mode().await.unwrap().is_none());
    let rows = rows_but_sessions(w.store.pool()).await;
    for row in rows
        .iter()
        .filter(|r| r.event.starts_with("catalog_source."))
    {
        assert_eq!(row.target_name.as_deref(), Some("tools"), "{row:#?}");
    }
}

#[tokio::test]
async fn git_mode_turns_on_whole_or_not_at_all() {
    let w = world().await;
    for statement in [
        "create function refuse() returns trigger language plpgsql as \
         $$ begin raise exception 'no'; end $$",
        "create trigger refuse before insert on git_mode \
         for each row execute function refuse()",
    ] {
        sqlx::query(statement)
            .execute(w.store.pool())
            .await
            .unwrap();
    }
    let enable = || {
        let settings = git_settings(Some("read"), "write");
        w.store.enable_git_mode(&w.sb, settings, w.admin, &w.admins)
    };
    assert!(enable().await.is_err());
    let git = SourceName::git_mode();
    let source = w.store.get_source(&git).await;
    assert!(matches!(source, Err(StoreError::NotFound)), "{source:?}");
    assert_eq!(w.count().await, w.made);

    sqlx::query("drop trigger refuse on git_mode")
        .execute(w.store.pool())
        .await
        .unwrap();
    enable().await.unwrap();
    // Two first enables at once: the second finds the source there.
    w.store.disable_git_mode(&w.admins).await.unwrap();
    let before = w.count().await;
    let mut tx = w.store.pool().begin().await.unwrap();
    sqlx::query(
        "insert into catalog_sources (name, kind, url, added_by) \
         values ('environments', 'environments', 'https://git.example.com/other.git', $1)",
    )
    .bind(w.owen)
    .execute(&mut *tx)
    .await
    .unwrap();
    let (store, admin, admins) = (w.store.clone(), w.admin, w.admins.clone());
    let sb = SecretBox::from_base64_key(common::TEST_ENCRYPTION_KEY).unwrap();
    let second = waits(&w.store, async move {
        let settings = git_settings(Some("read"), "write");
        store.enable_git_mode(&sb, settings, admin, &admins).await
    })
    .await;
    tx.commit().await.unwrap();
    let second = second.await.unwrap();
    assert!(matches!(second, Err(StoreError::Conflict(_))), "{second:?}");
    assert_eq!(w.count().await, before);
}

// ---- settings and credentials ----

#[tokio::test]
async fn a_registry_credentials_life_is_recorded() {
    let w = world().await;
    let set = |user: &'static str| {
        let (store, sb, admins) = (&w.store, &w.sb, &w.admins);
        async move {
            store
                .set_registry_credential(sb, "GHCR.io", user, "pass", admins)
                .await
                .unwrap();
        }
    };
    set("bot").await;
    set("robot").await;
    w.store
        .delete_registry_credential("ghcr.io", &w.admins)
        .await
        .unwrap();
    let rows = w.since(w.made).await;
    assert_eq!(
        names(&rows),
        [
            "registry_credential.created",
            "registry_credential.updated",
            "registry_credential.deleted"
        ]
    );
    let state = |user: &str| Some(json!({"host": "ghcr.io", "username": user}));
    let states = [
        (None, state("bot")),
        (state("bot"), state("robot")),
        (state("robot"), None),
    ];
    for (row, (before, after)) in rows.iter().zip(states) {
        acted(row, "person", Some(w.admin));
        assert_eq!(row.target_kind.as_deref(), Some("registry_credential"));
        assert_eq!(row.target_name.as_deref(), Some("ghcr.io"));
        assert_eq!((&row.before, &row.after), (&before, &after));
    }
    assert_eq!(rows[1].detail(), json!({"secret_replaced": true}));
    assert_eq!(rows[2].detail(), json!({}));
}

#[tokio::test]
async fn package_registries_are_recorded_one_by_one() {
    let w = world().await;
    let set = |npm: Option<&str>, python: Option<&str>| {
        let registries = PackageRegistries {
            npm: npm.map(str::to_owned),
            python: python.map(str::to_owned),
        };
        let (store, admins) = (&w.store, &w.admins);
        async move {
            store
                .set_package_registries(&registries, now(), admins)
                .await
                .unwrap();
        }
    };
    let (npm, other) = ("https://npm.example.com/", "https://npm2.example.com/");
    let python = "https://pypi.example.com/simple";
    set(Some(npm), Some(python)).await;
    set(Some(other), Some(python)).await;
    set(Some(other), None).await;
    let rows = w.since(w.made).await;
    let state = |url: &str| Some(json!({ "url": url }));
    let expected = [
        ("package_registry.created", "npm", None, state(npm)),
        ("package_registry.created", "python", None, state(python)),
        ("package_registry.updated", "npm", state(npm), state(other)),
        ("package_registry.deleted", "python", state(python), None),
    ];
    assert_eq!(rows.len(), expected.len());
    for (row, (event, name, before, after)) in rows.iter().zip(expected) {
        acted(row, "person", Some(w.admin));
        assert_eq!(row.event, event);
        assert_eq!(row.target_kind.as_deref(), Some("package_registry"));
        assert_eq!(row.target_name.as_deref(), Some(name));
        assert_eq!((&row.before, &row.after), (&before, &after));
    }
}

#[tokio::test]
async fn new_mcp_settings_are_recorded() {
    let w = world().await;
    let mut settings = McpSettings {
        allowed_redirect_hosts: vec!["app.example.com".into()],
        metadata_document_hosts: Some(Vec::new()),
        dynamic_registration: false,
    };
    w.store
        .set_mcp_settings(&settings, now(), &w.admins)
        .await
        .unwrap();
    let row = one(&w.store, "mcp_settings.updated").await;
    acted(&row, "person", Some(w.admin));
    assert_eq!(row.target_kind.as_deref(), Some("mcp_settings"));
    // What was never set is what Sekisho does without it.
    assert_eq!(
        row.before,
        Some(json!({
            "allowed_redirect_hosts": [], "metadata_document_hosts": null,
            "dynamic_registration": true,
        }))
    );
    assert_eq!(
        row.after,
        Some(json!({
            "allowed_redirect_hosts": ["app.example.com"], "metadata_document_hosts": [],
            "dynamic_registration": false,
        }))
    );
    // Lists of any length fit.
    let hosts: Vec<String> = (0..400).map(|i| format!("{i:0>60}.example.com")).collect();
    settings.allowed_redirect_hosts = hosts.clone();
    settings.metadata_document_hosts = Some(hosts);
    w.store
        .set_mcp_settings(&settings, now(), &w.admins)
        .await
        .unwrap();
    let rows = of(w.store.pool(), "mcp_settings.updated").await;
    assert!(change(&rows[1], "metadata_document_hosts").1.is_array());
}

#[tokio::test]
async fn a_new_session_limit_is_recorded() {
    let w = world().await;
    let hours = |n: i64| Some(json!({"session_lifetime_hours": n}));
    for (n, before) in [(12, 168), (720, 12), (1, 720)] {
        w.store
            .set_session_lifetime_hours(n, now(), &w.admins)
            .await
            .unwrap();
        assert_eq!(w.store.session_lifetime_hours().await.unwrap(), n);
        let rows = of(w.store.pool(), "setting.changed").await;
        let row = rows.last().unwrap();
        acted(row, "person", Some(w.admin));
        assert_eq!(row.target_kind.as_deref(), Some("setting"));
        assert_eq!(row.target_id, None);
        assert_eq!(row.target_name.as_deref(), Some("session_lifetime_hours"));
        // What was never set is the default.
        assert_eq!((&row.before, &row.after), (&hours(before), &hours(n)));
    }
    // The same again, and what is refused, change and record nothing.
    w.store
        .set_session_lifetime_hours(1, now(), &w.admins)
        .await
        .unwrap();
    for refused in [0, 721, -1, i64::MAX] {
        let answer = w
            .store
            .set_session_lifetime_hours(refused, now(), &w.admins)
            .await;
        let Err(StoreError::Validation(fields)) = answer else {
            panic!("{refused}: {answer:?}");
        };
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].field, "session_lifetime_hours");
    }
    assert_eq!(w.store.session_lifetime_hours().await.unwrap(), 1);
    assert_eq!(of(w.store.pool(), "setting.changed").await.len(), 3);
}

/// The one row of `event` since the last look, about the setting `name`: its
/// states.
async fn setting_change(w: &World, event: &str, name: &str, seen: &mut usize) -> (Value, Value) {
    let rows = of(w.store.pool(), event).await;
    *seen += 1;
    assert_eq!(rows.len(), *seen, "{event}: {rows:#?}");
    let row = rows.last().unwrap();
    acted(row, "person", Some(w.admin));
    assert_eq!(row.target_kind.as_deref(), Some("setting"));
    assert_eq!(row.target_id, None);
    assert_eq!(row.target_name.as_deref(), Some(name));
    assert_eq!(row.detail(), json!({}));
    (row.before.clone().unwrap(), row.after.clone().unwrap())
}

#[tokio::test]
async fn the_log_level_retention_and_hold_are_recorded() {
    let w = world().await;

    // The log level: null while none is stored.
    let (event, name) = ("audit.log_level_changed", "log_level");
    let mut seen = 0;
    let mut before = Value::Null;
    for level in [Some(LogLevel::Debug), Some(LogLevel::Error), None] {
        for _ in 0..2 {
            // The second time it is the same value.
            w.store
                .set_log_level(level, now(), &w.admins)
                .await
                .unwrap();
        }
        assert_eq!(w.store.log_level().await.unwrap(), level);
        let after = json!(level.map(LogLevel::as_str));
        let states = setting_change(&w, event, name, &mut seen).await;
        let state = |level: &Value| json!({ "log_level": level });
        assert_eq!(states, (state(&before), state(&after)));
        before = after;
    }

    // The days: the defaults before the first change.
    let (event, name) = ("audit.retention_changed", "audit_retention");
    let mut seen = 0;
    let days = |security_days, usage_days, spend_days| Retention {
        security_days,
        usage_days,
        spend_days,
    };
    let shown = |d: &Retention| {
        json!({
            "security_days": d.security_days, "usage_days": d.usage_days,
            "spend_days": d.spend_days,
        })
    };
    let mut before = days(365, 90, 400);
    assert_eq!(w.store.audit_retention().await.unwrap(), before);
    // What is in use already is no change, stored or not.
    let defaults = before;
    w.store
        .set_audit_retention(&defaults, now(), &w.admins)
        .await
        .unwrap();
    for after in [days(90, 30, 3650), days(3650, 730, 90)] {
        for _ in 0..2 {
            w.store
                .set_audit_retention(&after, now(), &w.admins)
                .await
                .unwrap();
        }
        assert_eq!(w.store.audit_retention().await.unwrap(), after);
        let states = setting_change(&w, event, name, &mut seen).await;
        assert_eq!(states, (shown(&before), shown(&after)));
        before = after;
    }
    let answer = w
        .store
        .set_audit_retention(&days(89, 731, 0), now(), &w.admins)
        .await;
    let Err(StoreError::Validation(fields)) = answer else {
        panic!("{answer:?}");
    };
    let fields: Vec<&str> = fields.iter().map(|f| f.field.as_str()).collect();
    assert_eq!(fields, ["security_days", "usage_days", "spend_days"]);
    assert_eq!(w.store.audit_retention().await.unwrap(), before);

    // The hold: another reason keeps when it began.
    let (event, name) = ("audit.legal_hold_changed", "legal_hold");
    let mut seen = 0;
    let off = json!({ "on": false, "reason": null, "since": null });
    let since = now();
    let on = |reason: &str| {
        let since = since.format(&Rfc3339).unwrap();
        json!({ "on": true, "reason": reason, "since": since })
    };
    assert_eq!(w.store.legal_hold().await.unwrap(), None);
    // Turned off while it is off: nothing.
    let hold = w.store.set_legal_hold(None, since, &w.admins).await;
    assert_eq!(hold.unwrap(), None);
    let mut before = off.clone();
    for (reason, after) in [
        (Some("case 12"), on("case 12")),
        (Some("  case 13 "), on("case 13")),
        (None, off.clone()),
    ] {
        for later in 0..2 {
            let at = since + Duration::minutes(seen as i64 + later);
            let hold = w.store.set_legal_hold(reason, at, &w.admins).await.unwrap();
            assert_eq!(hold, w.store.legal_hold().await.unwrap());
            let held = hold.map(|h| (h.reason, h.since));
            let expected = reason.map(|r| (r.trim().to_owned(), since));
            assert_eq!(held, expected);
        }
        let states = setting_change(&w, event, name, &mut seen).await;
        assert_eq!(states, (before, after.clone()));
        before = after;
    }
    let too_long = "x".repeat(501);
    for refused in ["", " \t ", "two\nlines", too_long.as_str()] {
        let answer = w
            .store
            .set_legal_hold(Some(refused), now(), &w.admins)
            .await;
        let Err(StoreError::Validation(fields)) = answer else {
            panic!("{refused:?}: {answer:?}");
        };
        assert_eq!((fields.len(), fields[0].field.as_str()), (1, "reason"));
    }
    let longest = "é".repeat(500);
    // After the changes above, whose times are minutes ahead.
    let later = since + Duration::hours(1);
    let hold = w
        .store
        .set_legal_hold(Some(&longest), later, &w.admins)
        .await;
    assert_eq!(hold.unwrap().unwrap().reason, longest);
    let states = setting_change(&w, event, name, &mut seen).await;
    assert_eq!(states.1["reason"], longest);
}

fn client(issuer: &str, id: &str) -> Option<Value> {
    Some(json!({
        "server": "mcp-servers/tools/alpha", "issuer": issuer, "client_id": id,
    }))
}

impl World {
    async fn set_client(&self, issuer: &str, id: &str) -> Uuid {
        self.store
            .set_admin_oauth_client(
                &self.sb,
                &alpha(),
                issuer,
                id,
                &Secret::new("s"),
                &self.admins,
            )
            .await
            .unwrap()
    }

    /// Ada's connection to `alpha`, made through `client`.
    async fn connected(&self, client: Uuid) {
        let env = self.env_id().await;
        let servers = self.store.env_servers(&[env]).await.unwrap();
        let server = servers[&env].as_ref().unwrap()[0].clone();
        let key = ConnectionKey {
            user: self.ada,
            entry: self.alpha,
            url: server.url.clone(),
            cap: server.cap.clone(),
        };
        let url = |path: &str| url::Url::parse(&format!("{ISSUER}/{path}")).unwrap();
        let connection = NewConnection {
            access: Secret::new("access"),
            refresh: None,
            expires_at: None,
            scopes: Vec::new(),
            issued_by: Some(IssuedBy {
                client,
                issuer: ISSUER.into(),
                token_endpoint: url("token"),
                revocation_endpoint: None,
                resource: URL.into(),
                secret_in_body: false,
            }),
        };
        self.store
            .save_connection(&self.sb, &key, connection, 0, &self.adas)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn deleting_a_replaced_mcp_client_records_the_current_one() {
    let w = world().await;
    let old = w.set_client(ISSUER, "old").await;
    w.connected(old).await;
    let new = w.set_client(ISSUER, "new").await;
    let kept: i64 = sqlx::query_scalar("select count(*) from mcp_oauth_clients")
        .fetch_one(w.store.pool())
        .await
        .unwrap();
    assert_eq!(kept, 2, "the connection keeps the replaced client");
    w.store
        .delete_admin_oauth_client(&alpha(), &w.admins)
        .await
        .unwrap();
    let rows: Vec<AuditRow> = w
        .since(w.made)
        .await
        .into_iter()
        .filter(|r| r.event.starts_with("mcp_client."))
        .collect();
    assert_eq!(
        names(&rows),
        ["mcp_client.set", "mcp_client.set", "mcp_client.deleted"]
    );
    let states = [
        (old, None, client(ISSUER, "old")),
        (new, client(ISSUER, "old"), client(ISSUER, "new")),
        (new, client(ISSUER, "new"), None),
    ];
    for (row, (id, before, after)) in rows.iter().zip(states) {
        acted(row, "person", Some(w.admin));
        about(row, "mcp_client", id, "mcp-servers/tools/alpha");
        assert_eq!((&row.before, &row.after), (&before, &after));
    }
    assert_eq!(rows[1].detail(), json!({"secret_replaced": true}));
}

#[tokio::test]
async fn an_mcp_client_deleted_while_it_is_replaced_is_recorded_as_the_new_one() {
    let w = world().await;
    w.set_client(ISSUER, "old").await;
    // A replacement as `set_admin_oauth_client` makes it, not yet committed.
    let mut tx = w.store.pool().begin().await.unwrap();
    for statement in [
        "select id from catalog_entries where id = $1 for no key update",
        "update mcp_oauth_clients set replaced_at = now() where entry_id = $1",
        "insert into mcp_oauth_clients (entry_id, issuer, kind, client_id) \
         values ($1, 'https://other.example.com', 'admin', 'new')",
        "delete from mcp_oauth_clients where entry_id = $1 and replaced_at is not null",
    ] {
        sqlx::query(statement)
            .bind(w.alpha)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    let (store, admins) = (w.store.clone(), w.admins.clone());
    let deletion = waits(&w.store, async move {
        store.delete_admin_oauth_client(&alpha(), &admins).await
    })
    .await;
    tx.commit().await.unwrap();
    deletion.await.unwrap().unwrap();
    let row = one(&w.store, "mcp_client.deleted").await;
    assert_eq!(row.before, client("https://other.example.com", "new"));
    let left: i64 = sqlx::query_scalar("select count(*) from mcp_oauth_clients")
        .fetch_one(w.store.pool())
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn an_agent_credentials_life_is_recorded() {
    let w = world().await;
    for header in ["authorization", "x-api-key"] {
        w.store
            .set_agent_credential(&w.sb, &weather(), header, &Secret::new("s"), &w.admins)
            .await
            .unwrap();
    }
    w.store
        .delete_agent_credential(&weather(), &w.admins)
        .await
        .unwrap();
    let rows = w.since(w.made).await;
    assert_eq!(
        names(&rows),
        [
            "agent_credential.set",
            "agent_credential.set",
            "agent_credential.deleted"
        ]
    );
    let path = "a2a-agents/tools/weather";
    let state = |header: &str| Some(json!({"entry": path, "header": header}));
    let states = [
        (None, state("authorization")),
        (state("authorization"), state("x-api-key")),
        (state("x-api-key"), None),
    ];
    for (row, (before, after)) in rows.iter().zip(states) {
        acted(row, "person", Some(w.admin));
        assert_eq!(row.target_kind.as_deref(), Some("agent_credential"));
        assert_eq!(row.target_name.as_deref(), Some(path));
        assert_eq!((&row.before, &row.after), (&before, &after));
    }
    assert_eq!(rows[0].detail(), json!({"secret_replaced": true}));
}

#[tokio::test]
async fn an_agent_credential_deleted_while_it_is_replaced_is_recorded_as_the_new_one() {
    let w = world().await;
    w.store
        .set_agent_credential(&w.sb, &weather(), "x-old", &Secret::new("s"), &w.admins)
        .await
        .unwrap();
    // As a replacement does: the entry, then the credential.
    let mut tx = w.store.pool().begin().await.unwrap();
    sqlx::query("select 1 from catalog_entries where name = 'weather' for no key update")
        .execute(&mut *tx)
        .await
        .unwrap();
    let (store, admins) = (w.store.clone(), w.admins.clone());
    let deletion = waits(&w.store, async move {
        store.delete_agent_credential(&weather(), &admins).await
    })
    .await;
    sqlx::query("update a2a_agent_credentials set header = 'x-new'")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    deletion.await.unwrap().unwrap();
    let row = one(&w.store, "agent_credential.deleted").await;
    assert_eq!(row.before.unwrap()["header"], "x-new");
}

/// Two changes of one setting at once: the second's `before` is the first's
/// `after`, also when it was never set and has no row to lock.
#[tokio::test]
async fn settings_changed_at_once_are_recorded_one_after_the_other() {
    let w = world().await;
    let mut going = Vec::new();
    for i in 0..6 {
        let (store, admins) = (w.store.clone(), w.admins.clone());
        let sb = SecretBox::from_base64_key(common::TEST_ENCRYPTION_KEY).unwrap();
        going.push(tokio::spawn(async move {
            let host = format!("h{i}.example.com");
            let settings = McpSettings {
                allowed_redirect_hosts: vec![host.clone()],
                ..McpSettings::default()
            };
            let registries = PackageRegistries {
                npm: Some(format!("https://{host}/")),
                python: None,
            };
            let t = now();
            store.set_mcp_settings(&settings, t, &admins).await.unwrap();
            store
                .set_session_lifetime_hours(i + 1, t, &admins)
                .await
                .unwrap();
            store
                .set_package_registries(&registries, t, &admins)
                .await
                .unwrap();
            store
                .set_registry_credential(&sb, "ghcr.io", &host, "p", &admins)
                .await
                .unwrap();
        }));
    }
    for task in going {
        task.await.unwrap();
    }
    for prefix in [
        "mcp_settings.",
        "setting.",
        "package_registry.",
        "registry_credential.",
    ] {
        let mut rows = w.since(w.made).await;
        rows.retain(|r| r.event.starts_with(prefix));
        assert_eq!(rows.len(), 6, "{prefix}");
        // Followed from the first, each state leads to the next.
        let first = |r: &AuditRow| match prefix {
            "mcp_settings." => r.before.clone().unwrap()["allowed_redirect_hosts"] == json!([]),
            "setting." => r.before.clone().unwrap()["session_lifetime_hours"] == 168,
            _ => r.before.is_none(),
        };
        let start = rows.iter().position(first).unwrap();
        let mut state = rows.remove(start).after;
        while !rows.is_empty() {
            let next = rows.iter().position(|r| r.before == state);
            state = rows.remove(next.expect(prefix)).after;
        }
    }
}

// ---- the quarantines from before the audit ----

#[tokio::test]
async fn the_backfill_runs_once_across_replicas() {
    let w = world().await;
    let t = OffsetDateTime::from_unix_timestamp(now().unix_timestamp() - 3600).unwrap();
    let lifted = t + Duration::minutes(5);
    sqlx::query(
        "insert into catalog_quarantines \
         (entry_id, reason, quarantined_by, quarantined_at, lifted_by, lifted_at) \
         values ($1, 'leaks tokens', $2, $3, $4, $5), ($1, 'again', $2, $6, null, null)",
    )
    .bind(w.alpha)
    .bind(w.admin)
    .bind(t)
    .bind(w.owen)
    .bind(lifted)
    .bind(t + Duration::minutes(9))
    .execute(w.store.pool())
    .await
    .unwrap();
    // Their email of today.
    sqlx::query("update users set email = 'new@example.com' where id = $1")
        .bind(w.admin)
        .execute(w.store.pool())
        .await
        .unwrap();
    // Two replicas that both found nothing copied yet: this holds up their
    // writes, not their reads.
    let mut held = w.store.pool().begin().await.unwrap();
    sqlx::query("lock table install_settings in share row exclusive mode")
        .execute(&mut *held)
        .await
        .unwrap();
    let mut replicas = Vec::new();
    for n in 1..=2 {
        let store = w.store.clone();
        let copying = async move { store.backfill_quarantines().await };
        replicas.push(waiting(&w.store, n, copying).await);
    }
    held.rollback().await.unwrap();
    for replica in replicas {
        replica.await.unwrap().unwrap();
    }
    // One made since is in the audit already, and isn't copied by a later
    // start.
    w.store
        .quarantine(&alpha(), "since", w.admin, now(), &w.admins)
        .await
        .unwrap();
    let made = w.count().await;
    w.store.backfill_quarantines().await.unwrap();
    assert_eq!(w.count().await, made);

    let mut rows = rows(w.store.pool()).await;
    rows.retain(|r| r.detail().get("backfilled").is_some());
    assert_eq!(
        names(&rows),
        [
            "catalog.entry_quarantined",
            "catalog.entry_quarantine_lifted",
            "catalog.entry_quarantined"
        ]
    );
    let who = [
        (w.admin, "new@example.com"),
        (w.owen, "owen@example.com"),
        (w.admin, "new@example.com"),
    ];
    let reasons = ["leaks tokens", "leaks tokens", "again"];
    for ((row, (id, email)), reason) in rows.iter().zip(who).zip(reasons) {
        assert_eq!(row.actor_kind, "person");
        assert_eq!(row.actor_id, Some(id));
        assert_eq!(row.actor_name.as_deref(), Some(email));
        assert_eq!((&row.client_address, &row.credential_id), (&None, &None));
        about(row, "mcp_server", w.alpha, "mcp-servers/tools/alpha");
        assert_eq!(row.detail(), json!({"reason": reason, "backfilled": true}));
    }
    let text = lifted.format(&Rfc3339).unwrap();
    let time = text.trim_end_matches('Z');
    assert!(rows[1].text.contains(time), "{} at {time}", rows[1].text);
    let marker: bool = sqlx::query_scalar(
        "select exists (select 1 from install_settings \
         where name = 'audit_quarantine_backfilled')",
    )
    .fetch_one(w.store.pool())
    .await
    .unwrap();
    assert!(marker);
}

#[tokio::test]
async fn the_backfill_makes_old_months() {
    let w = world().await;
    let ago = |days: i64| now() - Duration::days(days);
    sqlx::query(
        "insert into catalog_quarantines \
         (entry_id, reason, quarantined_by, quarantined_at, lifted_by, lifted_at) \
         values ($1, 'old', $2, $3, $2, $4)",
    )
    .bind(w.alpha)
    .bind(w.admin)
    .bind(ago(400))
    .bind(ago(200))
    .execute(w.store.pool())
    .await
    .unwrap();
    w.store.backfill_quarantines().await.unwrap();
    let rows = rows(w.store.pool()).await;
    // The oldest records there are, in months that had no partition.
    assert_eq!(
        names(&rows[..2]),
        [
            "catalog.entry_quarantined",
            "catalog.entry_quarantine_lifted"
        ]
    );
}

#[tokio::test]
async fn a_replaced_secret_is_recorded_though_nothing_else_changed() {
    let w = world().await;
    let (store, sb, admins) = (&w.store, &w.sb, &w.admins);
    store
        .add_source(sb, new_source("more", Some("t")), w.owen, admins)
        .await
        .unwrap();
    store
        .set_registry_credential(sb, "ghcr.io", "bot", "p", admins)
        .await
        .unwrap();
    w.set_client(ISSUER, "sekisho").await;
    let credential = || {
        let secret = Secret::new("s");
        async move {
            store
                .set_agent_credential(sb, &weather(), "x-api-key", &secret, admins)
                .await
                .unwrap();
        }
    };
    credential().await;
    w.git_mode("read", "write", w.admin).await;

    // Each given again as it was: Sekisho can't say that it is the same.
    let before = w.count().await;
    let patch = SourcePatch {
        token: Some(Some("t".into())),
        ..SourcePatch::default()
    };
    store
        .update_source(sb, &source("more"), patch, admins)
        .await
        .unwrap();
    store
        .set_registry_credential(sb, "ghcr.io", "bot", "p", admins)
        .await
        .unwrap();
    w.set_client(ISSUER, "sekisho").await;
    credential().await;
    let key = ProviderUpdate {
        credential: key_of("k"),
        ..ProviderUpdate::default()
    };
    store
        .update_provider(sb, &provider("openai"), key, admins)
        .await
        .unwrap();
    w.git_mode("read", "write", w.admin).await;
    let rows = w.since(before).await;
    assert_eq!(
        names(&rows),
        [
            "catalog_source.updated",
            "registry_credential.updated",
            "mcp_client.set",
            "agent_credential.set",
            "provider.key_replaced",
            "git_mode.updated"
        ]
    );
    for row in &rows {
        assert_eq!(row.before, row.after, "{}", row.event);
        assert_eq!(row.detail(), json!({"secret_replaced": true}));
    }
}

// ---- what every record has in common ----

#[tokio::test]
async fn a_rolled_back_change_leaves_no_row() {
    let w = world().await;
    // The link is changed first; then the change is refused, whole.
    let taken = AgentName::parse("weather-bot").unwrap();
    w.store
        .create_agent(&taken, "", w.ada, &system())
        .await
        .unwrap();
    w.store
        .set_agent_link(&taken, Some(&weather()), &system())
        .await
        .unwrap();
    let before = w.count().await;
    let refused = w
        .store
        .update_agent(&bot_name(), Some("New."), Some(Some(&weather())), &w.admins)
        .await;
    assert!(matches!(refused, Err(StoreError::Conflict(_))));
    let long = "x".repeat(501);
    let refused = w
        .store
        .update_agent(&taken, Some(&long), Some(None), &w.admins)
        .await;
    assert!(matches!(refused, Err(StoreError::Validation(_))));
    let agent = w.store.agent(&taken).await.unwrap();
    assert_eq!(agent.entry, Some(weather()));
    assert_eq!(w.store.agent(&bot_name()).await.unwrap().description, "");
    assert_eq!(w.count().await, before);

    // And the other way round: without room for the record, no change.
    sqlx::query("alter table audit_events add constraint full_up check (event <> 'key.created')")
        .execute(w.store.pool())
        .await
        .unwrap();
    let failed = w
        .store
        .create_key(&env(), w.ada, "laptop", in_a_month(), &w.adas)
        .await;
    assert!(failed.is_err());
    assert!(w.store.list_keys(&env()).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_change_that_changes_nothing_writes_nothing() {
    let w = world().await;
    let t = now();
    let (store, admins) = (&w.store, &w.admins);
    let bots = group("bots");
    let run = Subject::User(w.owen);
    w.probe(&[tool("write", false, 1), tool("drop", false, 1)])
        .await;
    w.request(&["write", "drop"]).await;
    w.approve(&alpha(), "write").await;
    let (bot, server) = (bot_name(), alpha());
    let refuse = || store.refuse_grant(&bot, &server, "drop", w.admin, true, admins);
    refuse().await.unwrap();
    store
        .set_admin(&w.admin, true, AdminVia::Api, admins)
        .await
        .unwrap();
    store.set_disabled(&w.owen, true, t, admins).await.unwrap();
    store
        .grant_access(&bot_name(), AgentLevel::Run, &run, w.ada, admins)
        .await
        .unwrap();
    let (gone, paused) = (w.key("gone").await, w.key("paused").await);
    let theirs = w.agent_key("theirs").await;
    store.revoke_key(&gone.id, admins).await.unwrap();
    store.revoke_key(&theirs.id, admins).await.unwrap();
    store.set_suspended(&paused.id, true, admins).await.unwrap();
    store
        .update_agent(
            &bot_name(),
            Some("Reports."),
            Some(Some(&weather())),
            admins,
        )
        .await
        .unwrap();
    store
        .set_agent_disabled(&bot_name(), true, admins)
        .await
        .unwrap();
    let before = w.count().await;

    store
        .set_admin(&w.admin, true, AdminVia::Api, admins)
        .await
        .unwrap();
    store
        .set_admin(&w.ada, false, AdminVia::Api, admins)
        .await
        .unwrap();
    store.set_disabled(&w.owen, true, t, admins).await.unwrap();
    store.set_disabled(&w.ada, false, t, admins).await.unwrap();
    store
        .update_user(
            &w.owen,
            UserChange {
                admin: Some(false),
                auditor: Some(false),
                disabled: Some(true),
            },
            t,
            admins,
        )
        .await
        .unwrap();
    store.add_member(&bots, &w.bot.id, admins).await.unwrap();
    store.remove_member(&bots, &w.ada, admins).await.unwrap();
    store
        .grant_access(&bot_name(), AgentLevel::Run, &run, w.ada, admins)
        .await
        .unwrap();
    store
        .revoke_access(&bot_name(), AgentLevel::Manage, &run, admins)
        .await
        .unwrap();
    store.revoke_key(&gone.id, admins).await.unwrap();
    store.revoke_key(&theirs.id, admins).await.unwrap();
    store.set_suspended(&paused.id, true, admins).await.unwrap();
    store
        .update_agent(
            &bot_name(),
            Some("Reports."),
            Some(Some(&weather())),
            admins,
        )
        .await
        .unwrap();
    store
        .set_agent_link(&bot_name(), Some(&weather()), admins)
        .await
        .unwrap();
    store
        .set_agent_disabled(&bot_name(), true, admins)
        .await
        .unwrap();
    // `write` is approved, and `drop` refused.
    w.request(&["write"]).await;
    w.approve(&alpha(), "write").await;
    refuse().await.unwrap();
    w.probe(&[tool("write", false, 1), tool("drop", false, 1)])
        .await;
    let rows = w.since(before).await;
    assert!(rows.is_empty(), "{:?}", names(&rows));
    // A grant asked for already stays as it was asked for.
    w.request(&["drop"]).await;
    let before = w.count().await;
    w.request(&["drop"]).await;
    assert_eq!(w.count().await, before);

    // Settings, sources and the rest, each set to what it is already.
    let sb = &w.sb;
    store
        .add_source(sb, new_source("more", Some("t")), w.owen, admins)
        .await
        .unwrap();
    let npm = PackageRegistries {
        npm: Some("https://npm.example.com/".into()),
        python: None,
    };
    store.set_package_registries(&npm, t, admins).await.unwrap();
    store
        .set_entry_owner(&alpha(), w.ada, admins)
        .await
        .unwrap();
    let before = w.count().await;
    let same = ProviderUpdate {
        base_url: Some(None),
        options: Some(ProviderOptions::None),
        allow_private_network: Some(false),
        ..ProviderUpdate::default()
    };
    for update in [ProviderUpdate::default(), same] {
        let saved = store
            .update_provider(sb, &provider("openai"), update, admins)
            .await
            .unwrap();
        assert_eq!(saved.name.as_str(), "openai");
    }
    let more = new_source("more", None);
    let patch = SourcePatch {
        url: Some(more.url),
        git_ref: Some(more.git_ref),
        folder: Some(more.folder),
        username: Some(Some("bot".into())),
        token: None,
        allow_private_network: Some(false),
    };
    for patch in [SourcePatch::default(), patch] {
        let saved = store
            .update_source(sb, &source("more"), patch, admins)
            .await
            .unwrap();
        assert!(saved.has_token);
    }
    let saved = store.get_environment(&env()).await.unwrap();
    // Without an owner, and with the one it has; and by its admin or another.
    for owner in [None, Some(w.admin)] {
        let mut spec = team();
        spec.owner = owner;
        store
            .upsert_environment(spec, w.owen, admins)
            .await
            .unwrap();
    }
    store
        .set_environment_owner(&env(), w.admin, admins)
        .await
        .unwrap();
    let again = store.get_environment(&env()).await.unwrap();
    assert_eq!(again.updated_at, saved.updated_at, "nothing was written");
    store
        .check_environment(with_tools(&["search"]), w.admin)
        .await
        .unwrap();
    let mcp = store.mcp_settings().await.unwrap();
    store.set_mcp_settings(&mcp, t, admins).await.unwrap();
    // The default, which was never written.
    store
        .set_session_lifetime_hours(168, t, admins)
        .await
        .unwrap();
    store.set_package_registries(&npm, t, admins).await.unwrap();
    store
        .set_entry_owner(&alpha(), w.ada, admins)
        .await
        .unwrap();
    store
        .delete_admin_oauth_client(&alpha(), admins)
        .await
        .unwrap();
    let rows = w.since(before).await;
    assert!(rows.is_empty(), "{:?}", names(&rows));
}

#[tokio::test]
async fn a_huge_state_is_dropped_not_lost() {
    let (store, _) = common::store().await;
    let mut tx = store.pool().begin().await.unwrap();
    let huge = json!({"name": "x".repeat(16_384)});
    let bytes = huge.to_string().len();
    let event = AuditEvent::new("group.deleted", Outcome::Success, Actor::system(), now())
        .with_before(huge)
        .with_after(json!({"name": "small"}));
    sekisho_store::audit::record(&mut tx, &event).await.unwrap();
    tx.commit().await.unwrap();
    let row = one(&store, "group.deleted").await;
    assert_eq!(row.before, Some(json!({"dropped": true, "bytes": bytes})));
    assert_eq!(row.after, Some(json!({"name": "small"})));
}

#[tokio::test]
async fn no_secret_reaches_an_admin_record() {
    let w = world().await;
    let t = now();
    let (kim, invite, _) = w
        .store
        .create_invited_account("kim@example.com", "Kim", t, &w.admins)
        .await
        .unwrap();
    let (reset, _) = w
        .store
        .reset_local_account(&kim.id, t, &w.admins)
        .await
        .unwrap();
    let (_, key) = w
        .store
        .create_key(&env(), w.ada, "laptop", in_a_month(), &w.adas)
        .await
        .unwrap();
    let expires = t + Duration::days(30);
    let (made, agent_key) = w
        .store
        .create_agent_key(&bot_name(), &env(), w.ada, "deploys", expires, &w.adas)
        .await
        .unwrap();
    let (_, rotated) = w
        .store
        .rotate_agent_key(&made.id, w.ada, "deploys-2", expires, t, &w.adas)
        .await
        .unwrap();
    w.store
        .rotate_signing_key(&w.sb, t, true, &w.admins)
        .await
        .unwrap();
    let signing = w.store.active_signing_key(&w.sb, t).await.unwrap().unwrap();
    let sealed: Vec<Vec<u8>> = sqlx::query_scalar("select seed_ciphertext from signing_keys")
        .fetch_all(w.store.pool())
        .await
        .unwrap();

    // Each kind of secret an admin gives Sekisho to keep, given, replaced and
    // taken away again.
    let given = |what: &str, n: usize| format!("{what}-secret-{n}-9f8e7d6c5b4a");
    let whats = [
        "provider", "source", "registry", "client", "header", "read", "github",
    ];
    for n in 1..=2 {
        let new = |what: &str| given(what, n);
        let key = NewProvider::keyed(
            provider("other"),
            ProviderKind::OpenAi,
            None,
            new("provider"),
        );
        if n == 1 {
            w.store
                .create_provider(&w.sb, key, &w.admins)
                .await
                .unwrap();
            let more = new_source("more", Some(&new("source")));
            w.store
                .add_source(&w.sb, more, w.owen, &w.admins)
                .await
                .unwrap();
        } else {
            let update = ProviderUpdate {
                credential: Some(key.credential),
                ..ProviderUpdate::default()
            };
            w.store
                .update_provider(&w.sb, &provider("other"), update, &w.admins)
                .await
                .unwrap();
            let patch = SourcePatch {
                token: Some(Some(new("source"))),
                ..SourcePatch::default()
            };
            w.store
                .update_source(&w.sb, &source("more"), patch, &w.admins)
                .await
                .unwrap();
        }
        w.store
            .set_registry_credential(&w.sb, "ghcr.io", "bot", &new("registry"), &w.admins)
            .await
            .unwrap();
        w.store
            .set_admin_oauth_client(
                &w.sb,
                &alpha(),
                ISSUER,
                "sekisho",
                &Secret::new(new("client")),
                &w.admins,
            )
            .await
            .unwrap();
        w.store
            .set_agent_credential(
                &w.sb,
                &weather(),
                "x-api-key",
                &Secret::new(new("header")),
                &w.admins,
            )
            .await
            .unwrap();
        w.git_mode(&new("read"), &new("github"), w.admin).await;
    }
    // A sync whose commit and report repeat the source's token.
    let read = given("read", 2);
    let report = json!({
        "applied": [], "not_in_git": [],
        "refused": [{"path": format!("environments/{read}.yaml"), "name": null, "fields": []}],
    });
    w.git_applied(&read, report).await;
    w.store
        .delete_provider(&provider("other"), &w.admins)
        .await
        .unwrap();
    w.store
        .delete_source(&source("more"), &w.admins)
        .await
        .unwrap();
    w.store
        .delete_registry_credential("ghcr.io", &w.admins)
        .await
        .unwrap();
    w.store
        .delete_admin_oauth_client(&alpha(), &w.admins)
        .await
        .unwrap();
    w.store
        .delete_agent_credential(&weather(), &w.admins)
        .await
        .unwrap();
    w.store.disable_git_mode(&w.admins).await.unwrap();

    use base64::Engine;
    let mut secrets: Vec<Vec<u8>> = sealed;
    secrets.push(signing.private_bytes().to_vec());
    let mut texts: Vec<String> = Vec::new();
    for token in [&invite, &reset, &key, &agent_key, &rotated] {
        // A key's token is `sek_<id>_<secret>`, whose ID may be told; a
        // secret can have a `_` of its own.
        let secret = match token.strip_prefix("sek_") {
            Some(rest) => rest.split_once('_').unwrap().1,
            None => token.as_str(),
        };
        assert!(secret.len() > 20);
        texts.push(secret.to_owned());
        secrets.push(hash_secret(secret).to_vec());
        secrets.push(hash_secret(token).to_vec());
    }
    for what in whats {
        for secret in [given(what, 1), given(what, 2)] {
            secrets.push(secret.as_bytes().to_vec());
            secrets.push(hash_secret(&secret).to_vec());
            texts.push(secret);
        }
    }
    let stored: Vec<Vec<u8>> = sqlx::query_scalar(
        "select secret_sha256 from env_keys union select token_sha256 from setup_links",
    )
    .fetch_all(w.store.pool())
    .await
    .unwrap();
    secrets.extend(stored);
    for secret in &secrets {
        texts.push(secret.iter().map(|b| format!("{b:02x}")).collect());
        for engine in [
            &base64::engine::general_purpose::STANDARD_NO_PAD,
            &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        ] {
            texts.push(engine.encode(secret));
        }
    }
    let rows = rows_but_sessions(w.store.pool()).await;
    assert!(rows.len() >= w.made + 25, "{:?}", names(&rows[w.made..]));
    for row in &rows {
        for text in &texts {
            assert!(!row.text.contains(text), "{} holds a secret", row.event);
        }
    }
}

// ---- webhooks ----

/// A URL whose path and query, both of them secrets, are easy to look for.
fn marked_url(n: u32) -> Url {
    Url::parse(&format!(
        "https://hooks.example.com:8443/pathmarker{n}?sig=querymarker{n}"
    ))
    .unwrap()
}

#[tokio::test]
async fn a_webhooks_life_is_recorded() {
    let w = world().await;
    let new = NewWebhook {
        name: "ops".into(),
        url: marked_url(1),
        format: WebhookFormat::Chat,
        events: vec![EventType::BudgetExhausted],
        environment: Some(env()),
        include_person_names: true,
        allow_private_network: false,
    };
    // One that is refused leaves nothing.
    let nameless = NewWebhook {
        name: " ".into(),
        ..new.clone()
    };
    let refused = w
        .store
        .create_webhook(&w.sb, nameless, w.admin, &w.admins)
        .await;
    assert!(matches!(refused, Err(StoreError::Validation(_))));
    assert_eq!(w.since(w.made).await.len(), 0);

    let (made, first) = w
        .store
        .create_webhook(&w.sb, new, w.admin, &w.admins)
        .await
        .unwrap();
    let row = one(&w.store, "webhook.created").await;
    acted(&row, "person", Some(w.admin));
    about(&row, "webhook", made.id, "ops");
    assert_eq!(row.environment_name.as_deref(), Some("team"));
    assert_eq!(row.before, None);
    let state = json!({
        "name": "ops",
        "url_host": "hooks.example.com:8443",
        "format": "chat",
        "events": ["budget.exhausted"],
        "environment": "team",
        "include_person_names": true,
        "allow_private_network": false,
        "disabled": false,
    });
    assert_eq!(row.after.as_ref(), Some(&state));

    // What changes nothing records nothing.
    let patch = async |patch: WebhookPatch| {
        w.store
            .update_webhook(&w.sb, made.id, patch, &w.admins)
            .await
            .unwrap()
    };
    let before = w.count().await;
    patch(WebhookPatch {
        name: Some("ops".into()),
        disabled: Some(false),
        ..WebhookPatch::default()
    })
    .await;
    assert_eq!(w.count().await, before);
    patch(WebhookPatch {
        format: Some(WebhookFormat::Teams),
        events: Some(Vec::new()),
        disabled: Some(true),
        ..WebhookPatch::default()
    })
    .await;
    // A URL that is given is recorded as replaced, the same one or not.
    patch(WebhookPatch {
        url: Some(marked_url(1)),
        disabled: Some(false),
        ..WebhookPatch::default()
    })
    .await;
    patch(WebhookPatch {
        url: Some(marked_url(1)),
        ..WebhookPatch::default()
    })
    .await;
    let rows = w.since(before).await;
    assert_eq!(names(&rows), ["webhook.updated"; 3]);
    acted(&rows[0], "person", Some(w.admin));
    about(&rows[0], "webhook", made.id, "ops");
    assert_eq!(change(&rows[0], "format"), (json!("chat"), json!("teams")));
    assert_eq!(change(&rows[0], "disabled"), (json!(false), json!(true)));
    assert_eq!(
        change(&rows[0], "events"),
        (json!(["budget.exhausted"]), json!([]))
    );
    assert_eq!(rows[0].detail().get("url_replaced"), None);
    for row in &rows[1..] {
        assert_eq!(row.detail(), json!({"url_replaced": true}));
    }

    let (_, second) = w
        .store
        .rotate_webhook_secret(&w.sb, made.id, &w.admins)
        .await
        .unwrap();
    let row = one(&w.store, "webhook.secret_rotated").await;
    acted(&row, "person", Some(w.admin));
    about(&row, "webhook", made.id, "ops");
    assert_eq!(row.detail(), json!({"secret_replaced": true}));

    // A 410 is Sekisho's own doing.
    w.store.enqueue_test(made.id).await.unwrap();
    let now = w.store.database_time().await.unwrap();
    let claim = w.store.claim_delivery(now).await.unwrap().unwrap();
    let gone = Attempt {
        started_at: now,
        duration: std::time::Duration::from_millis(5),
        status: Some(410),
        error: None,
        retry_at: None,
    };
    w.store.finish_attempt(&claim, &gone, now).await.unwrap();
    let row = one(&w.store, "webhook.disabled").await;
    acted(&row, "system", None);
    about(&row, "webhook", made.id, "ops");
    assert_eq!(change(&row, "disabled"), (json!(false), json!(true)));
    assert_eq!(row.detail(), json!({"status": 410}));

    w.store.delete_webhook(made.id, &w.admins).await.unwrap();
    let row = one(&w.store, "webhook.deleted").await;
    acted(&row, "person", Some(w.admin));
    about(&row, "webhook", made.id, "ops");
    assert_eq!(row.reason, None);
    assert_eq!(row.after, None);
    assert_eq!(row.before.as_ref().unwrap()["disabled"], true);

    let everything = rows_of_text(&w).await;
    for secret in [&first, &second] {
        let secret = secret.text();
        let bare = secret.expose().strip_prefix("whsec_").unwrap();
        assert!(!everything.contains(bare));
    }
    for marker in ["pathmarker", "querymarker"] {
        assert!(!everything.contains(marker), "{marker}");
    }
}

/// Every record there is, as text.
async fn rows_of_text(w: &World) -> String {
    let texts: Vec<String> = sqlx::query_scalar("select a::text from audit_events a")
        .fetch_all(w.store.pool())
        .await
        .unwrap();
    assert!(texts.len() > w.made);
    texts.join("\n")
}

/// An environment's webhooks end with it, and say so as its keys do.
#[tokio::test]
async fn deleting_an_environment_records_its_webhooks() {
    let w = world().await;
    let new = NewWebhook {
        name: "ops".into(),
        url: marked_url(1),
        format: WebhookFormat::Standard,
        events: Vec::new(),
        environment: Some(env()),
        include_person_names: false,
        allow_private_network: false,
    };
    let (made, _) = w
        .store
        .create_webhook(&w.sb, new, w.admin, &w.admins)
        .await
        .unwrap();
    w.key("laptop").await;
    let before = w.count().await;
    w.store.delete_environment(&env(), &w.admins).await.unwrap();
    let rows = w.since(before).await;
    assert_eq!(
        names(&rows),
        ["environment.deleted", "key.revoked", "webhook.deleted"]
    );
    acted(&rows[2], "person", Some(w.admin));
    about(&rows[2], "webhook", made.id, "ops");
    assert_eq!(rows[2].reason.as_deref(), Some("no_environment"));
    assert_eq!(rows[2].environment_name.as_deref(), Some("team"));
}
