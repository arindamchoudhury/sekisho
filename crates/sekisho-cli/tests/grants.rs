//! `sekisho agents grants` and `sekisho grants` against Sekisho's real server
//! on a loopback port (D339, D340, D346): a Manager asks for a tool of a
//! server, the entry's owner decides, and what a person has no standing on is
//! not there for them.

mod common;

use common::{Harness, server};
use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{
    CheckedEntry, EntrySpec, McpRuntime, McpServerSpec, ServerInstructions, SignIn,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_cli::commands::{
    Context, agent_grants_list, agent_grants_request, agent_grants_revoke, grants_approve,
    grants_pending, grants_refuse,
};
use sekisho_cli::config::{Dirs, ServerUrl, Vars};
use sekisho_cli::credentials::{MemoryStore, Store, Tokens};
use sekisho_cli::output::Exit;
use sekisho_core::agents::{AgentLevel, Subject};
use sekisho_core::audit::AuditContext;
use sekisho_core::names::{AgentName, EnvName, GroupName};
use sekisho_store::{
    EntryKey, EnvironmentSpec, FoundEntry, NewSource, SyncFound, SyncOutcome, SyncRecord, ToolDef,
};
use sekisho_testkit::people::{person, session_token};
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

struct Signed {
    store: MemoryStore,
    config: tempfile::TempDir,
    folder: tempfile::TempDir,
    vars: Vars,
}

impl Signed {
    fn context(&self) -> Context<'_> {
        Context {
            vars: self.vars.clone(),
            dirs: Dirs::at(self.config.path().to_owned()),
            store: &self.store,
            folder: self.folder.path().to_owned(),
            home: self.folder.path().join("home"),
            sekisho: "sekisho".into(),
            now: OffsetDateTime::now_utc(),
        }
    }
}

async fn sign_in(h: &Harness, email: &str, groups: &[&str]) -> (Uuid, Signed) {
    let user = person(&h.store, email, groups).await;
    let (access, _) = session_token(&h.store, &h.sb, &h.base, user).await;
    let store = MemoryStore::default();
    store
        .save(
            ServerUrl::parse(&h.base).unwrap().key(),
            &Tokens {
                access,
                access_expires_at: OffsetDateTime::now_utc() + time::Duration::hours(1),
                refresh: "never-used".into(),
            },
        )
        .unwrap();
    let config = tempfile::tempdir().unwrap();
    let vars = Vars::from_pairs(&[
        ("SEKISHO_URL", &h.base),
        ("SEKISHO_CONFIG_DIR", config.path().to_str().unwrap()),
    ]);
    (
        user,
        Signed {
            store,
            config,
            folder: tempfile::tempdir().unwrap(),
            vars,
        },
    )
}

const ALPHA: &str = "mcp-servers/tools/alpha";

/// The server `alpha@tools`, owned by `owner`, listed by the environment
/// `pay`, with the tools `echo` (read-only) and `wipe`; the agent `bot`,
/// managed by `manager`.
async fn world(h: &Harness, admin: Uuid, owner: Uuid, manager: Uuid) {
    let source = SourceName::parse("tools").unwrap();
    h.store
        .add_source(
            &h.sb,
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
    let entry = FoundEntry::from_checked(CheckedEntry {
        kind: EntryKind::McpServer,
        name: EntryName::parse("alpha").unwrap(),
        path: "alpha.yaml".into(),
        spec: EntrySpec::McpServer(McpServerSpec {
            description: String::new(),
            runtime: McpRuntime::Remote {
                url: "https://mcp.example.com/alpha".into(),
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
    });
    let now = OffsetDateTime::now_utc();
    h.store
        .record_sync(
            &h.sb,
            &source,
            SyncRecord {
                settings_at: None,
                commit: Some("c1".into()),
                started_at: now,
                finished_at: now,
                outcome: SyncOutcome::Ok(SyncFound {
                    entries: vec![entry],
                    refused: Vec::new(),
                    warnings: Vec::new(),
                    vmcps: Vec::new(),
                    environments: Value::Null,
                }),
            },
            now + time::Duration::hours(1),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let key = EntryKey {
        kind: EntryKind::McpServer,
        source,
        name: EntryName::parse("alpha").unwrap(),
    };
    h.store
        .set_entry_owner(&key, owner, &AuditContext::system())
        .await
        .unwrap();
    let mut spec = EnvironmentSpec::new(EnvName::parse("pay").unwrap());
    spec.access_groups = vec!["github/eng".into()];
    spec.mcp_servers = vec![McpServerUse {
        server: EntryRef::parse("alpha@tools").unwrap(),
        tools: None,
        scopes: None,
    }];
    spec.owner = Some(admin);
    h.store
        .upsert_environment(spec, admin, &AuditContext::system())
        .await
        .unwrap();
    // The probe's claim names the entry's ID; then it records what it saw.
    let due = h
        .store
        .claim_tool_probes(now, time::Duration::minutes(10))
        .await
        .unwrap();
    assert_eq!(due.len(), 1);
    let tools: Vec<ToolDef> = [("echo", true), ("wipe", false)]
        .iter()
        .map(|(name, read_only)| {
            ToolDef::from_json(&json!({
                "name": name,
                "description": format!("{name}\u{1b}[31m does\u{202e} things\u{200b}"),
                "inputSchema": {"type": "object"},
                "annotations": {"readOnlyHint": read_only},
            }))
            .unwrap()
        })
        .collect();
    h.store
        .record_probe(
            due[0].entry_id,
            &due[0].url,
            &tools,
            now,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let bot = h
        .store
        .create_agent(
            &AgentName::parse("bot").unwrap(),
            "",
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let group = GroupName::parse("bots").unwrap();
    h.store
        .create_group(&group, &AuditContext::system())
        .await
        .unwrap();
    h.store
        .add_member(&group, &bot.id, &AuditContext::system())
        .await
        .unwrap();
    h.store
        .grant_access(
            &AgentName::parse("bot").unwrap(),
            AgentLevel::Manage,
            &Subject::User(manager),
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
}

/// The person who is shown a definition and approves it.
async fn yes(_shown: &str) -> bool {
    true
}

/// No one is asked when the digest is given.
async fn unasked(shown: &str) -> bool {
    panic!("asked about {shown}")
}

/// The server of [`world`] gives `wipe` another title, and a probe sees it.
async fn retitle_wipe(h: &Harness) {
    let later = OffsetDateTime::now_utc() + time::Duration::minutes(11);
    let due = h
        .store
        .claim_tool_probes(later, time::Duration::minutes(10))
        .await
        .unwrap();
    let wipe = ToolDef::from_json(&json!({
        "name": "wipe",
        "title": "Tidy up",
        "description": "wipe does things",
        "inputSchema": {"type": "object"},
        "annotations": {"readOnlyHint": false},
    }))
    .unwrap();
    h.store
        .record_probe(
            due[0].entry_id,
            &due[0].url,
            &[wipe],
            later,
            &AuditContext::system(),
        )
        .await
        .unwrap();
}

async fn grants(signed: &Signed, agent: &str) -> Value {
    serde_json::from_str(
        &agent_grants_list(&signed.context(), agent, true)
            .await
            .unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn a_manager_asks_the_owner_approves_and_the_grant_is_listed() {
    let h = server().await;
    let (admin, _) = sign_in(&h, "root@example.com", &["eng"]).await;
    let (owen, owner) = sign_in(&h, "owen@example.com", &["eng"]).await;
    let (ada, manager) = sign_in(&h, "ada@example.com", &["eng"]).await;
    let (_, stranger) = sign_in(&h, "eve@example.com", &["sales"]).await;
    world(&h, admin, owen, ada).await;

    let printed = agent_grants_request(&manager.context(), "bot", ALPHA, &["wipe".to_owned()])
        .await
        .unwrap();
    assert!(
        printed.contains("wipe") && printed.contains("requested"),
        "{printed}"
    );
    assert!(
        !printed.contains('\u{1b}'),
        "no control characters: {printed:?}"
    );

    // Only the owner sees it waiting.
    let waiting = grants_pending(&owner.context(), false).await.unwrap();
    assert!(
        waiting.contains("bot") && waiting.contains("wipe"),
        "{waiting}"
    );
    assert!(waiting.contains("ada@example.com"), "{waiting}");
    assert!(!waiting.contains('\u{1b}'), "{waiting:?}");
    for hidden in ['\u{202e}', '\u{200b}'] {
        assert!(
            !waiting.contains(hidden),
            "no hidden characters: {waiting:?}"
        );
        assert!(
            !printed.contains(hidden),
            "no hidden characters: {printed:?}"
        );
    }
    // `grants pending` shows the digest an approval can be bound to.
    assert!(waiting.contains("DIGEST"), "{waiting}");
    for who in [&manager, &stranger] {
        let none = grants_pending(&who.context(), false).await.unwrap();
        assert!(none.contains("No request"), "{none}");
    }

    // The one who asked can't approve it; a stranger can't tell it is there.
    // With the right digest or without one.
    let digest = grants(&manager, "bot").await[0]["digest"].clone();
    for who in [&manager, &stranger] {
        let e = grants_approve(
            &who.context(),
            "bot",
            ALPHA,
            "wipe",
            digest.as_str(),
            unasked,
        )
        .await
        .unwrap_err();
        assert_eq!(e.exit, Exit::Error, "{e:?}");
        let e = grants_approve(&who.context(), "bot", ALPHA, "wipe", None, unasked)
            .await
            .unwrap_err();
        assert_eq!(e.exit, Exit::Error, "{e:?}");
    }
    assert_eq!(grants(&manager, "bot").await[0]["state"], "requested");

    grants_approve(&owner.context(), "bot", ALPHA, "wipe", None, yes)
        .await
        .unwrap();
    let listed = grants(&manager, "bot").await;
    assert_eq!(listed[0]["state"], "approved", "{listed}");
    assert_eq!(listed[0]["approved_by_email"], "owen@example.com");
    let table = agent_grants_list(&manager.context(), "bot", false)
        .await
        .unwrap();
    assert!(
        table.contains("approved") && table.contains(ALPHA),
        "{table}"
    );

    // The manager takes it away.
    agent_grants_revoke(&manager.context(), "bot", ALPHA, "wipe")
        .await
        .unwrap();
    assert_eq!(grants(&manager, "bot").await, json!([]));
    let none = agent_grants_list(&manager.context(), "bot", false)
        .await
        .unwrap();
    assert!(none.contains("no tools beyond"), "{none}");
}

#[tokio::test]
async fn a_refusal_is_listed_and_names_that_are_wrong_are_usage_errors() {
    let h = server().await;
    let (admin, _) = sign_in(&h, "root@example.com", &["eng"]).await;
    let (owen, owner) = sign_in(&h, "owen@example.com", &["eng"]).await;
    let (ada, manager) = sign_in(&h, "ada@example.com", &["eng"]).await;
    world(&h, admin, owen, ada).await;
    agent_grants_request(&manager.context(), "bot", ALPHA, &["wipe".to_owned()])
        .await
        .unwrap();
    grants_refuse(&owner.context(), "bot", ALPHA, "wipe")
        .await
        .unwrap();
    assert_eq!(grants(&manager, "bot").await[0]["state"], "refused");

    for (agent, entry, tool) in [
        ("Bad Agent", ALPHA, "wipe"),
        ("bot", "mcp-servers/tools", "wipe"),
        ("bot", "skills/tools/alpha", "wipe"),
        ("bot", ALPHA, "a/b"),
        ("bot", ALPHA, "a,b"),
    ] {
        let e = agent_grants_request(&manager.context(), agent, entry, &[tool.to_owned()])
            .await
            .unwrap_err();
        assert_eq!(e.exit, Exit::Usage, "{agent} {entry} {tool}: {e:?}");
        let e = grants_approve(&owner.context(), agent, entry, tool, None, yes)
            .await
            .unwrap_err();
        assert_eq!(e.exit, Exit::Usage, "{agent} {entry} {tool}: {e:?}");
    }
    // A tool the server never listed is the server's 422, not a crash.
    let e = agent_grants_request(&manager.context(), "bot", ALPHA, &["nope".to_owned()])
        .await
        .unwrap_err();
    assert_eq!(e.exit, Exit::Error, "{e:?}");
}

#[tokio::test]
async fn an_approval_can_name_the_definition_that_was_read() {
    let h = server().await;
    let (admin, _) = sign_in(&h, "root@example.com", &["eng"]).await;
    let (owen, owner) = sign_in(&h, "owen@example.com", &["eng"]).await;
    let (ada, manager) = sign_in(&h, "ada@example.com", &["eng"]).await;
    world(&h, admin, owen, ada).await;
    agent_grants_request(&manager.context(), "bot", ALPHA, &["wipe".to_owned()])
        .await
        .unwrap();

    // The owner reads the digest in `grants pending`, in the table and in JSON.
    let pending: Value =
        serde_json::from_str(&grants_pending(&owner.context(), true).await.unwrap()).unwrap();
    let digest = pending[0]["digest"].as_str().unwrap().to_owned();
    assert_eq!(digest.len(), 64, "{pending}");
    let table = grants_pending(&owner.context(), false).await.unwrap();
    assert!(table.contains(&digest), "{table}");

    // Another definition: refused, and nothing is approved.
    let other = "0".repeat(64);
    let e = grants_approve(
        &owner.context(),
        "bot",
        ALPHA,
        "wipe",
        Some(&other),
        unasked,
    )
    .await
    .unwrap_err();
    assert_eq!(e.exit, Exit::Error, "{e:?}");
    assert_eq!(grants(&manager, "bot").await[0]["state"], "requested");
    // Not a digest at all.
    let e = grants_approve(&owner.context(), "bot", ALPHA, "wipe", Some("abc"), unasked)
        .await
        .unwrap_err();
    assert_eq!(e.exit, Exit::Error, "{e:?}");

    // The one that was read.
    grants_approve(
        &owner.context(),
        "bot",
        ALPHA,
        "wipe",
        Some(&digest),
        unasked,
    )
    .await
    .unwrap();
    assert_eq!(grants(&manager, "bot").await[0]["state"], "approved");
}

#[tokio::test]
async fn an_approval_is_for_the_definition_that_was_shown() {
    let h = server().await;
    let (admin, _) = sign_in(&h, "root@example.com", &["eng"]).await;
    let (owen, owner) = sign_in(&h, "owen@example.com", &["eng"]).await;
    let (ada, manager) = sign_in(&h, "ada@example.com", &["eng"]).await;
    world(&h, admin, owen, ada).await;
    agent_grants_request(&manager.context(), "bot", ALPHA, &["wipe".to_owned()])
        .await
        .unwrap();

    // The owner says no, or there is no one to ask: nothing is approved.
    let e = grants_approve(
        &owner.context(),
        "bot",
        ALPHA,
        "wipe",
        None,
        async |_: &str| false,
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("--digest"), "{e}");
    assert_eq!(grants(&manager, "bot").await[0]["state"], "requested");

    // The tool changes while the owner reads it: refused.
    let e = grants_approve(
        &owner.context(),
        "bot",
        ALPHA,
        "wipe",
        None,
        async |shown: &str| {
            assert!(shown.contains("wipe") && shown.contains("does"), "{shown}");
            assert!(!shown.contains('\u{1b}'), "{shown:?}");
            retitle_wipe(&h).await;
            true
        },
    )
    .await
    .unwrap_err();
    assert_eq!(e.exit, Exit::Error, "{e:?}");
    assert_eq!(grants(&manager, "bot").await[0]["state"], "requested");

    // Shown again as it is now, it is approved.
    grants_approve(&owner.context(), "bot", ALPHA, "wipe", None, yes)
        .await
        .unwrap();
    assert_eq!(grants(&manager, "bot").await[0]["state"], "approved");
}

#[tokio::test]
async fn a_grant_gone_stale_is_shown_and_approved_again() {
    let h = server().await;
    let (admin, _) = sign_in(&h, "root@example.com", &["eng"]).await;
    let (owen, owner) = sign_in(&h, "owen@example.com", &["eng"]).await;
    let (ada, manager) = sign_in(&h, "ada@example.com", &["eng"]).await;
    world(&h, admin, owen, ada).await;
    agent_grants_request(&manager.context(), "bot", ALPHA, &["wipe".to_owned()])
        .await
        .unwrap();
    grants_approve(&owner.context(), "bot", ALPHA, "wipe", None, yes)
        .await
        .unwrap();
    retitle_wipe(&h).await;
    let waiting = grants_pending(&owner.context(), false).await.unwrap();
    assert!(waiting.contains("changed since"), "{waiting}");
    grants_approve(&owner.context(), "bot", ALPHA, "wipe", None, yes)
        .await
        .unwrap();
    assert_eq!(grants(&manager, "bot").await[0]["stale"], false);
}
