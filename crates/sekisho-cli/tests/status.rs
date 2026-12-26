//! `sekisho status` (plan 4, Task 10; D203, D211, D214, D215, D216): what
//! is installed against what the server delivers now, the person's spend,
//! quarantined entries still on the machine, hand edits and missing files,
//! and MCP servers and marketplaces Sekisho didn't write, against
//! Sekisho's real server on a loopback port.

mod common;

use std::path::PathBuf;

use common::{Harness, server};
use sekisho_catalog::model::{CheckedEntry, EntrySpec, SkillSpec};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_catalog::tree::TreeFile;
use sekisho_cli::adapters::Tool;
use sekisho_cli::commands::{Context, StatusArgs, UseArgs, status, status_report, use_};
use sekisho_cli::config::{Dirs, ServerUrl, Vars};
use sekisho_cli::credentials::{MemoryStore, Store, Tokens};
use sekisho_core::audit::AuditContext;
use sekisho_core::formats::ProviderKind;
use sekisho_core::money::MicroUsd;
use sekisho_core::names::{EnvName, ModelName, ProviderName};
use sekisho_store::{
    EntryKey, EnvironmentSpec, NewModel, NewProvider, NewSource, SyncFound, SyncOutcome, SyncRecord,
};
use sekisho_testkit::people::{person, session_token};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

struct Machine {
    store: MemoryStore,
    tmp: tempfile::TempDir,
    vars: Vars,
}

impl Machine {
    fn context(&self) -> Context<'_> {
        Context {
            vars: self.vars.clone(),
            dirs: Dirs::at(self.tmp.path().join("config")),
            store: &self.store,
            folder: self.project(),
            home: self.tmp.path().join("home"),
            sekisho: "sekisho".into(),
            now: OffsetDateTime::now_utc(),
        }
    }

    fn project(&self) -> PathBuf {
        self.tmp.path().join("project")
    }
}

async fn machine(h: &Harness, user: Uuid) -> Machine {
    machine_at(h, user, &h.base).await
}

/// A machine signed in to `h`, its server URL `url`.
async fn machine_at(h: &Harness, user: Uuid, url: &str) -> Machine {
    let (access, _) = session_token(&h.store, &h.sb, &h.base, user).await;
    let store = MemoryStore::default();
    store
        .save(
            ServerUrl::parse(url).unwrap().key(),
            &Tokens {
                access,
                access_expires_at: OffsetDateTime::now_utc() + time::Duration::hours(1),
                refresh: "refresh-never-used".into(),
            },
        )
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("project")).unwrap();
    let config = tmp.path().join("config");
    let pairs = [
        ("SEKISHO_URL", url.to_owned()),
        ("SEKISHO_CONFIG_DIR", config.to_string_lossy().into_owned()),
    ];
    let refs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    Machine {
        store,
        tmp,
        vars: Vars::from_pairs(&refs),
    }
}

fn skill(name: &str, body: &str) -> CheckedEntry {
    CheckedEntry {
        kind: EntryKind::Skill,
        name: EntryName::parse(name).unwrap(),
        path: name.into(),
        spec: EntrySpec::Skill(SkillSpec {
            description: format!("The {name} skill."),
            license: None,
            compatibility: None,
        }),
        files: vec![TreeFile {
            path: "SKILL.md".into(),
            bytes: format!("---\nname: {name}\ndescription: {name}\n---\n{body}\n").into_bytes(),
            executable: false,
        }],
    }
}

async fn sync(h: &Harness, commit: &str, entries: Vec<CheckedEntry>) {
    let now = OffsetDateTime::now_utc();
    h.store
        .record_sync(
            &h.sb,
            &SourceName::parse("team").unwrap(),
            SyncRecord {
                settings_at: None,
                commit: Some(commit.into()),
                started_at: now,
                finished_at: now,
                outcome: SyncOutcome::Ok(SyncFound {
                    entries: entries
                        .into_iter()
                        .map(sekisho_store::FoundEntry::from_checked)
                        .collect(),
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
}

/// The mock model, the source `team` with skills `deploy` and `lint`, and
/// environments `pay` (deploy) and `ops` (lint) for `eng`.
async fn world(h: &Harness, actor: Uuid) {
    h.store
        .create_provider(
            &h.sb,
            NewProvider {
                allow_private_network: true,
                ..NewProvider::keyed(
                    ProviderName::parse("mock").unwrap(),
                    ProviderKind::OpenAiCompatible,
                    Some("http://mock:8000/v1".into()),
                    "provider-key",
                )
            },
            &AuditContext::system(),
        )
        .await
        .unwrap();
    h.store
        .create_model(
            NewModel {
                name: ModelName::parse("mock-model").unwrap(),
                provider: ProviderName::parse("mock").unwrap(),
                input_price: Some(MicroUsd(1_000_000)),
                output_price: Some(MicroUsd(2_000_000)),
                cache_read_price: None,
                cache_write_price: None,
            },
            &AuditContext::system(),
        )
        .await
        .unwrap();
    h.store
        .add_source(
            &h.sb,
            NewSource {
                name: SourceName::parse("team").unwrap(),
                kind: SourceKind::Catalog,
                url: SourceUrl::parse("https://git.example.com/team.git", false).unwrap(),
                git_ref: None,
                folder: Folder::parse("").unwrap(),
                username: None,
                token: None,
                allow_private_network: false,
            },
            actor,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    sync(
        h,
        "c1",
        vec![skill("deploy", "Deploy it."), skill("lint", "Lint it.")],
    )
    .await;
    for (env, skills) in [("pay", vec!["deploy"]), ("ops", vec!["lint"])] {
        environment(h, actor, env, &skills).await;
    }
}

async fn environment(h: &Harness, actor: Uuid, name: &str, skills: &[&str]) {
    let mut spec = EnvironmentSpec::new(EnvName::parse(name).unwrap());
    spec.access_groups = vec!["github/eng".into()];
    spec.models = vec![ModelName::parse("mock-model").unwrap()];
    spec.skills = skills.iter().map(|s| EntryRef::parse(s).unwrap()).collect();
    spec.owner = Some(actor);
    h.store
        .upsert_environment(spec, actor, &AuditContext::system())
        .await
        .unwrap();
}

fn use_args(env: &str) -> UseArgs {
    UseArgs {
        env: env.into(),
        targets: vec![Tool::ClaudeCode],
        ..UseArgs::default()
    }
}

fn here() -> StatusArgs {
    StatusArgs::default()
}

fn offline() -> StatusArgs {
    StatusArgs {
        offline: true,
        ..StatusArgs::default()
    }
}

async fn setup() -> (Harness, Uuid, Machine) {
    let h = server().await;
    let ada = person(&h.store, "ada@example.com", &["eng"]).await;
    world(&h, ada).await;
    let m = machine(&h, ada).await;
    (h, ada, m)
}

#[tokio::test]
async fn status_says_when_the_environment_changed() {
    let (h, ada, m) = setup().await;
    use_(&m.context(), &use_args("pay"), &|_| false)
        .await
        .unwrap();
    let report = status_report(&m.context(), &here()).await.unwrap();
    let pay = &report.environments[0];
    assert_eq!(pay.name, "pay");
    assert_eq!(pay.state, "current");
    assert!(pay.changes.is_empty());

    // The server moves on: deploy changes, lint joins pay.
    sync(
        &h,
        "c2",
        vec![
            skill("deploy", "Deploy it well."),
            skill("lint", "Lint it."),
        ],
    )
    .await;
    h.store
        .apply_source(
            &SourceName::parse("team").unwrap(),
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    environment(&h, ada, "pay", &["deploy", "lint"]).await;
    let report = status_report(&m.context(), &here()).await.unwrap();
    let pay = &report.environments[0];
    assert_eq!(pay.state, "changed");
    let changes: Vec<(String, String, String)> = pay
        .changes
        .iter()
        .map(|c| (c.sign.clone(), c.kind.clone(), c.name.clone()))
        .collect();
    assert!(
        changes.contains(&("~".into(), "skill".into(), "deploy".into())),
        "{changes:?}"
    );
    assert!(
        changes.contains(&("+".into(), "skill".into(), "lint".into())),
        "{changes:?}"
    );
    let text = status(&m.context(), &here()).await.unwrap();
    assert!(text.contains("sekisho use pay"), "{text}");
    // The person's spend is there too.
    assert!(report.spend.is_some());
}

#[tokio::test]
async fn hand_edits_and_missing_files_are_drift() {
    let (_h, _ada, m) = setup().await;
    use_(&m.context(), &use_args("pay"), &|_| false)
        .await
        .unwrap();
    let skill = m.project().join(".claude/skills/deploy/SKILL.md");
    std::fs::write(&skill, "mine now\n").unwrap();
    std::fs::remove_file(m.project().join(".claude/settings.local.json")).unwrap();
    let report = status_report(&m.context(), &offline()).await.unwrap();
    let drift: Vec<(String, String)> = report
        .drift
        .iter()
        .map(|d| (d.state.clone(), d.what.clone()))
        .collect();
    assert!(
        drift.contains(&("edited".into(), ".claude/skills/deploy/SKILL.md".into())),
        "{drift:?}"
    );
    assert!(
        drift
            .iter()
            .any(|(s, w)| s == "missing" && w.starts_with(".claude/settings.local.json")),
        "{drift:?}"
    );
    // Nothing else drifted.
    assert!(
        drift
            .iter()
            .all(|(_, w)| w.starts_with(".claude/settings.local.json") || w.contains("SKILL.md")),
        "{drift:?}"
    );
}

#[tokio::test]
async fn quarantined_entries_still_installed_are_named() {
    let (h, ada, m) = setup().await;
    use_(&m.context(), &use_args("pay"), &|_| false)
        .await
        .unwrap();
    h.store
        .quarantine(
            &EntryKey {
                kind: EntryKind::Skill,
                source: SourceName::parse("team").unwrap(),
                name: EntryName::parse("deploy").unwrap(),
            },
            "leaks secrets",
            ada,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let report = status_report(&m.context(), &here()).await.unwrap();
    assert_eq!(report.quarantined.len(), 1, "{:?}", report.quarantined);
    let q = &report.quarantined[0];
    assert_eq!(
        (q.environment.as_str(), q.kind.as_str(), q.name.as_str()),
        ("pay", "skill", "deploy")
    );
    let text = status(&m.context(), &here()).await.unwrap();
    assert!(text.contains("quarantined"), "{text}");
    assert!(text.contains("sekisho use pay"), "{text}");
}

#[tokio::test]
async fn unmanaged_mcp_servers_and_marketplaces_are_listed() {
    let (_h, _ada, m) = setup().await;
    use_(&m.context(), &use_args("pay"), &|_| false)
        .await
        .unwrap();
    std::fs::write(
        m.project().join(".mcp.json"),
        r#"{"mcpServers": {"mine": {"command": "node", "args": ["x.js"]}}}"#,
    )
    .unwrap();
    std::fs::write(
        m.project().join(".claude/settings.json"),
        r#"{"extraKnownMarketplaces": {"theirs": {"source": {"source": "github", "repo": "a/b"}}}}"#,
    )
    .unwrap();
    let report = status_report(&m.context(), &offline()).await.unwrap();
    let names: Vec<(String, String)> = report
        .unmanaged
        .iter()
        .map(|u| (u.kind.clone(), u.name.clone()))
        .collect();
    assert!(
        names.contains(&("MCP server".into(), "mine".into())),
        "{names:?}"
    );
    assert!(
        names.contains(&("plugin marketplace".into(), "theirs".into())),
        "{names:?}"
    );
    // Sekisho's own marketplace isn't listed.
    assert!(!names.iter().any(|(_, n)| n == "sekisho-pay"), "{names:?}");
    let text = status(&m.context(), &offline()).await.unwrap();
    assert!(text.contains("mine"), "{text}");
}

#[tokio::test]
async fn the_global_install_is_shown_in_a_folder() {
    let (_h, _ada, m) = setup().await;
    let global = UseArgs {
        global: true,
        ..use_args("ops")
    };
    use_(&m.context(), &global, &|_| false).await.unwrap();
    use_(&m.context(), &use_args("pay"), &|_| false)
        .await
        .unwrap();
    let report = status_report(&m.context(), &offline()).await.unwrap();
    let said = report.notices.join("\n");
    assert!(said.contains("global environment \"ops\""), "{said}");
    assert!(said.contains("skill \"lint\""), "{said}");

    // Under --global, nothing about folders.
    let report = status_report(
        &m.context(),
        &StatusArgs {
            global: true,
            ..offline()
        },
    )
    .await
    .unwrap();
    assert_eq!(report.environments.len(), 1);
    assert_eq!(report.environments[0].name, "ops");
    assert!(report.notices.is_empty(), "{:?}", report.notices);
}

#[tokio::test]
async fn every_environment_in_the_folder_is_shown() {
    let (_h, _ada, m) = setup().await;
    use_(&m.context(), &use_args("pay"), &|_| false)
        .await
        .unwrap();
    use_(&m.context(), &use_args("ops"), &|_| false)
        .await
        .unwrap();
    let report = status_report(&m.context(), &here()).await.unwrap();
    let names: Vec<&str> = report
        .environments
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(names, ["pay", "ops"]);
    assert_eq!(report.environments[0].models_for, ["claude-code"]);
    assert!(report.environments[1].models_for.is_empty());
    assert_eq!(report.environments[1].tools, ["claude-code"]);
    assert!(report.environments.iter().all(|e| e.state == "current"));

    // JSON for scripts.
    let json = status(
        &m.context(),
        &StatusArgs {
            json: true,
            ..here()
        },
    )
    .await
    .unwrap();
    let v: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["environments"][1]["name"], "ops");
}

#[tokio::test]
async fn offline_asks_the_server_nothing() {
    let (h, ada, m) = setup().await;
    use_(&m.context(), &use_args("pay"), &|_| false)
        .await
        .unwrap();
    // The same folder and config (whose key signed the lock, D236),
    // pointed at a server nobody answers on.
    let dead = machine_at(&h, ada, "http://127.0.0.1:9").await;
    let project = m.project();
    let ctx = Context {
        folder: project.clone(),
        dirs: m.context().dirs,
        ..dead.context()
    };
    let report = status_report(&ctx, &offline()).await.unwrap();
    assert_eq!(report.environments[0].name, "pay");
    assert_eq!(report.environments[0].state, "unchecked");
    assert!(report.spend.is_none());
    assert!(report.drift.is_empty(), "{:?}", report.drift);
    // Online, the dead server is said, not fatal.
    let report = status_report(&ctx, &here()).await.unwrap();
    assert_eq!(report.environments[0].state, "unreachable");
}
