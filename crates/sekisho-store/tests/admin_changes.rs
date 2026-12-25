//! What a change to a person, a group, a key, an agent, a tool grant, a
//! budget or a signing key leaves in the audit store: who did it, whom it is
//! about, and the state before and after, written with the change itself
//! (D345, D358, D377).

mod common;

use std::collections::BTreeSet;

use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{
    A2aAgentSpec, CheckedEntry, EntrySpec, McpRuntime, McpServerSpec, ServerInstructions, SignIn,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::agents::{AgentLevel, Subject};
use sekisho_core::audit::{Actor, AuditContext, AuditEvent, Credential, CredentialKind, Outcome};
use sekisho_core::formats::ProviderKind;
use sekisho_core::keys::hash_secret;
use sekisho_core::money::MicroUsd;
use sekisho_core::names::{AgentName, EnvName, GroupName, ModelName, ProviderName};
use sekisho_core::secret_box::SecretBox;
use sekisho_core::window::{BudgetWindow, WindowKind};
use sekisho_store::{
    AdminVia, Agent, BudgetScope, Confirmation, EntryKey, EnvironmentSpec, FoundEntry, LimitsSpec,
    NewBudget, NewModel, NewProvider, NewSource, Store, StoreError, SyncFound, SyncOutcome,
    SyncRecord, ToolDef,
};
use sekisho_testkit::TestStore;
use sekisho_testkit::audit::{AuditRow, of, rows, rows_but_sessions};
use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

const URL: &str = "https://mcp.example.com/alpha";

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
        )
        .await
        .unwrap();
    store
        .create_model(NewModel {
            name: ModelName::parse("gpt-5").unwrap(),
            provider: ProviderName::parse("openai").unwrap(),
            input_price: None,
            output_price: None,
            cache_read_price: None,
            cache_write_price: None,
        })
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
        )
        .await
        .unwrap();
    let found = vec![mcp_entry("alpha"), a2a_entry("weather", "1.0.0")];
    sync(&store, &sb, "c1", found).await;
    for key in [alpha(), weather()] {
        store.set_entry_owner(&key, owen).await.unwrap();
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
            .create_key(&env(), self.ada, name, None, &self.adas)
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
        BTreeSet::from(["email", "name", "local", "admin", "disabled", "idp_groups"])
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
    w.store
        .update_user(&w.ada, Some(true), Some(true), now(), &w.admins)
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
        .update_user(&w.bot.id, Some(true), Some(true), now(), &w.admins)
        .await;
    assert!(matches!(refused, Err(StoreError::Validation(_))));
    assert!(w.store.user(&w.bot.id).await.unwrap().disabled_at.is_none());
    assert_eq!(w.count().await, before);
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
    claim.use_up(t, &nobody()).await.unwrap();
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
        .create_key(&env(), w.ada, "laptop", None, &w.adas)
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
        .update_user(&w.owen, Some(false), Some(true), t, admins)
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
        .create_key(&env(), w.ada, "laptop", None, &w.adas)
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
    assert!(rows.len() > w.made + 5);
    for row in &rows {
        for text in &texts {
            assert!(!row.text.contains(text), "{} holds a secret", row.event);
        }
    }
}
