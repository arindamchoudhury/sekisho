//! `sekisho check` (plan 4, Task 11; D141, D212): the rules a sync applies
//! to a catalog source, and the checks an environment's YAML gets on save,
//! run on a folder without a server; `--server` adds whether each
//! reference names one entry.

mod common;

use std::path::{Path, PathBuf};

use common::{Harness, server};
use sekisho_catalog::model::{CheckedEntry, EntrySpec, SkillSpec};
use sekisho_catalog::names::{EntryKind, EntryName, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_catalog::tree::TreeFile;
use sekisho_cli::commands::{CheckArgs, Context, check};
use sekisho_cli::config::{Dirs, ServerUrl, Vars};
use sekisho_cli::credentials::{MemoryStore, Store, Tokens};
use sekisho_core::audit::AuditContext;
use sekisho_store::{NewSource, SyncFound, SyncOutcome, SyncRecord};
use sekisho_testkit::people::{person, session_token};
use serde_json::Value;
use time::OffsetDateTime;

fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../sekisho-catalog/tests/fixtures")
        .join(rel)
}

fn write(dir: &Path, rel: &str, text: &str) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A machine with no server it can reach, for the offline checks.
fn offline_context<'a>(store: &'a MemoryStore, tmp: &Path) -> Context<'a> {
    Context {
        vars: Vars::from_pairs(&[("SEKISHO_URL", "http://127.0.0.1:9")]),
        dirs: Dirs::at(tmp.join("config")),
        store,
        folder: tmp.to_path_buf(),
        home: tmp.join("home"),
        sekisho: "sekisho".into(),
        now: OffsetDateTime::now_utc(),
    }
}

fn args(path: &Path, kind: SourceKind) -> CheckArgs {
    CheckArgs {
        path: path.to_path_buf(),
        kind,
        ..CheckArgs::default()
    }
}

#[tokio::test]
async fn a_clean_source_passes() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "src/pdf/SKILL.md",
        "---\nname: pdf\ndescription: Reads PDFs.\n---\nRead them.\n",
    );
    write(
        tmp.path(),
        "src/review/SKILL.md",
        "---\nname: review\ndescription: Reviews.\n---\nLook.\n",
    );
    let store = MemoryStore::default();
    let ctx = offline_context(&store, tmp.path());
    let out = check(&ctx, &args(&tmp.path().join("src"), SourceKind::Skills))
        .await
        .unwrap();
    assert!(!out.failed, "{}", out.text);
    assert!(out.text.contains("2 entries"), "{}", out.text);
    assert!(out.text.contains("skill pdf"), "{}", out.text);

    // `--folder` names the source's folder inside the repository.
    let out = check(
        &ctx,
        &CheckArgs {
            folder: Some("src".into()),
            ..args(tmp.path(), SourceKind::Skills)
        },
    )
    .await
    .unwrap();
    assert!(!out.failed, "{}", out.text);
    assert!(out.text.contains("2 entries"), "{}", out.text);
}

#[tokio::test]
async fn refusals_exit_3_with_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let store = MemoryStore::default();
    let ctx = offline_context(&store, tmp.path());
    let out = check(
        &ctx,
        &args(&fixture("catalog/refused"), SourceKind::Catalog),
    )
    .await
    .unwrap();
    assert!(out.failed, "{}", out.text);
    assert!(out.text.contains("refused"), "{}", out.text);
    assert!(out.text.contains("items.yaml"), "{}", out.text);

    // JSON for scripts: every refusal with its path.
    let out = check(
        &ctx,
        &CheckArgs {
            json: true,
            ..args(&fixture("catalog/refused"), SourceKind::Catalog)
        },
    )
    .await
    .unwrap();
    let v: Value = serde_json::from_str(&out.text).unwrap();
    let refused = v["refused"].as_array().unwrap();
    assert!(!refused.is_empty());
    assert!(
        refused
            .iter()
            .all(|r| r["path"].is_string() && r["reason"].is_string())
    );

    // A folder that isn't there is a usage error, not a refusal.
    let err = check(&ctx, &args(&tmp.path().join("nope"), SourceKind::Skills))
        .await
        .unwrap_err();
    assert!(
        err.message.contains("nope") || err.message.contains("doesn't exist"),
        "{}",
        err.message
    );
}

#[tokio::test]
async fn environment_files_are_checked_offline() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "envs/pay.yaml",
        "api_version: sekisho/v1alpha1\nkind: Environment\nname: pay\nskills: [deploy]\n",
    );
    write(
        tmp.path(),
        "envs/bad.yaml",
        "api_version: sekisho/v1alpha1\nkind: Environment\nname: Bad Name\nskils: [deploy]\n",
    );
    // YAML of another kind is left alone.
    write(tmp.path(), "envs/ci.yaml", "on: push\n");
    let store = MemoryStore::default();
    let ctx = offline_context(&store, tmp.path());
    let out = check(
        &ctx,
        &args(&tmp.path().join("envs"), SourceKind::Environments),
    )
    .await
    .unwrap();
    assert!(out.failed, "{}", out.text);
    assert!(out.text.contains("bad.yaml"), "{}", out.text);
    assert!(out.text.contains("environment pay"), "{}", out.text);
    assert!(!out.text.contains("ci.yaml"), "{}", out.text);
}

async fn sync_team(h: &Harness, actor: uuid::Uuid) {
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
    let now = OffsetDateTime::now_utc();
    let deploy = CheckedEntry {
        kind: EntryKind::Skill,
        name: EntryName::parse("deploy").unwrap(),
        path: "deploy".into(),
        spec: EntrySpec::Skill(SkillSpec {
            description: "Deploys.".into(),
            license: None,
            compatibility: None,
        }),
        files: vec![TreeFile {
            path: "SKILL.md".into(),
            bytes: b"---\nname: deploy\ndescription: Deploys.\n---\nDeploy.\n".to_vec(),
            executable: false,
        }],
    };
    h.store
        .record_sync(
            &h.sb,
            &SourceName::parse("team").unwrap(),
            SyncRecord {
                settings_at: None,
                commit: Some("c1".into()),
                started_at: now,
                finished_at: now,
                outcome: SyncOutcome::Ok(SyncFound {
                    entries: vec![sekisho_store::FoundEntry::from_checked(deploy)],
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

#[tokio::test]
async fn server_checks_references() {
    let h = server().await;
    let ada = person(&h.store, "ada@example.com", &["eng"]).await;
    sync_team(&h, ada).await;
    let (access, _) = session_token(&h.store, &h.sb, &h.base, ada).await;
    let store = MemoryStore::default();
    store
        .save(
            ServerUrl::parse(&h.base).unwrap().key(),
            &Tokens {
                access,
                access_expires_at: OffsetDateTime::now_utc() + time::Duration::hours(1),
                refresh: "refresh-never-used".into(),
            },
        )
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "envs/pay.yaml",
        "api_version: sekisho/v1alpha1\nkind: Environment\nname: pay\nskills: [deploy, missing]\n",
    );
    let config = tmp.path().join("config");
    let ctx = Context {
        vars: Vars::from_pairs(&[
            ("SEKISHO_URL", h.base.as_str()),
            ("SEKISHO_CONFIG_DIR", &config.to_string_lossy()),
        ]),
        dirs: Dirs::at(config.clone()),
        store: &store,
        folder: tmp.path().to_path_buf(),
        home: tmp.path().join("home"),
        sekisho: "sekisho".into(),
        now: OffsetDateTime::now_utc(),
    };
    let envs = tmp.path().join("envs");

    // Offline, a reference can't be checked: the file passes.
    let out = check(&ctx, &args(&envs, SourceKind::Environments))
        .await
        .unwrap();
    assert!(!out.failed, "{}", out.text);

    let out = check(
        &ctx,
        &CheckArgs {
            server: true,
            ..args(&envs, SourceKind::Environments)
        },
    )
    .await
    .unwrap();
    assert!(out.failed, "{}", out.text);
    assert!(out.text.contains("missing"), "{}", out.text);
    assert!(out.text.contains("pay.yaml"), "{}", out.text);
    assert!(!out.text.contains("skill deploy:"), "{}", out.text);

    // A toolkit's member found in the same folder needs no server.
    let tmp = tempfile::tempdir().unwrap();
    let out = check(
        &Context {
            folder: tmp.path().to_path_buf(),
            ..ctx
        },
        &CheckArgs {
            server: true,
            ..args(&fixture("catalog/toolkits"), SourceKind::Catalog)
        },
    )
    .await
    .unwrap();
    // Members in the same folder are found there; the others are asked.
    let asked = out.text.split("References:").nth(1).unwrap_or_default();
    assert!(!asked.contains("aws-cost-explorer"), "{}", out.text);
    assert!(!asked.contains("cost-analyst"), "{}", out.text);
    assert!(asked.contains("focus-export"), "{}", out.text);
    assert!(out.failed, "{}", out.text);
}
