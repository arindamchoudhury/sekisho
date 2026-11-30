//! The `sekisho` binary's own environment: what `use` reads from the real
//! process variables, which the CLI's other tests give it directly. A
//! loopback server answers with one delivery document.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;

use axum::Router;
use axum::extract::Path as UrlPath;
use axum::routing::get;
use sekisho_catalog::delivery::{
    Defaults, DeliveredEntry, DeliveredFile, DeliveredModel, Delivery, Registries,
};
use sekisho_catalog::model::{EntrySpec, InstructionSpec, PluginSpec, sha256_hex};
use sekisho_catalog::names::{EntryKind, EntryName, SourceName};
use sekisho_cli::install::{Scope, ToolHomes};
use sekisho_core::formats::ClientApi;
use sekisho_core::names::{EnvName, ModelName};
use tempfile::TempDir;
use time::OffsetDateTime;

const INSTRUCTION: &str = "Run `make check`.\n";
const MANIFEST: &str = r#"{"name": "fmt"}"#;

fn entry(
    kind: EntryKind,
    name: &str,
    spec: EntrySpec,
    path: &str,
    content: &str,
) -> DeliveredEntry {
    DeliveredEntry {
        kind,
        source: SourceName::parse("team").unwrap(),
        name: EntryName::parse(name).unwrap(),
        commit: "c".repeat(40),
        digest: sha256_hex(content.as_bytes()),
        applied_at: OffsetDateTime::UNIX_EPOCH,
        tools: None,
        spec,
        files: vec![DeliveredFile {
            path: path.into(),
            sha256: sha256_hex(content.as_bytes()),
            size: content.len() as u64,
            executable: false,
        }],
    }
}

fn instruction() -> DeliveredEntry {
    let spec = EntrySpec::Instruction(InstructionSpec {
        description: String::new(),
    });
    entry(
        EntryKind::Instruction,
        "checks",
        spec,
        "checks.md",
        INSTRUCTION,
    )
}

fn plugin() -> DeliveredEntry {
    let spec = EntrySpec::Plugin(PluginSpec {
        description: String::new(),
        version: None,
        mcp_servers: Vec::new(),
        apm_checked: false,
    });
    let path = ".claude-plugin/plugin.json";
    entry(EntryKind::Plugin, "fmt", spec, path, MANIFEST)
}

/// A machine of its own: a home folder, a project, Sekisho's config folder
/// and a server whose environment `pay` delivers `entries`.
struct Machine {
    tmp: TempDir,
    server: String,
}

impl Machine {
    async fn new(entries: Vec<DeliveredEntry>) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let model = ModelName::parse("sonnet").unwrap();
        let document = Arc::new(
            Delivery {
                environment: EnvName::parse("pay").unwrap(),
                notice: String::new(),
                revision: String::new(),
                gateway_url: "https://gateway.example.com/env/pay".into(),
                models: vec![DeliveredModel {
                    name: model.clone(),
                    apis: vec![
                        ClientApi::Messages,
                        ClientApi::Responses,
                        ClientApi::ChatCompletions,
                        ClientApi::Gemini,
                    ],
                }],
                defaults: Defaults {
                    anthropic: Some(model.clone()),
                    openai: Some(model.clone()),
                    gemini: Some(model),
                    small: None,
                },
                mcp: None,
                entries,
                quarantined: Vec::new(),
                registries: Registries::default(),
            }
            .seal(),
        );
        let app = Router::new()
            .route(
                "/api/v1/me/environments/pay/delivery",
                get(move || async move { axum::Json((*document).clone()) }),
            )
            .route(
                "/api/v1/me/environments/pay/blobs/{sha256}",
                get(|UrlPath(sha256): UrlPath<String>| async move {
                    [INSTRUCTION, MANIFEST]
                        .into_iter()
                        .find(|text| sha256_hex(text.as_bytes()) == sha256)
                        .ok_or(axum::http::StatusCode::NOT_FOUND)
                }),
            );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let tmp = TempDir::new().unwrap();
        for folder in ["home", "project"] {
            std::fs::create_dir(tmp.path().join(folder)).unwrap();
        }
        Self { tmp, server }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.tmp.path().join(rel)
    }

    /// Runs the binary in the project, with only this machine's variables
    /// and `vars`: none of the person's own, so none of their tools.
    async fn sekisho(&self, args: &[&str], vars: &[(&str, &Path)]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sekisho"));
        command
            .args(args)
            .current_dir(self.path("project"))
            .env_clear()
            .env("HOME", self.path("home"))
            .env("USERPROFILE", self.path("home"))
            .env("SEKISHO_CONFIG_DIR", self.path("sekisho"))
            .env("SEKISHO_URL", &self.server)
            .env("SEKISHO_KEY", "sek_test_key");
        // Windows can't open a socket without it.
        if let Some(root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", root);
        }
        for (name, value) in vars {
            command.env(name, value);
        }
        tokio::task::spawn_blocking(move || command.output().unwrap())
            .await
            .unwrap()
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn has_files(folder: &Path) -> bool {
    std::fs::read_dir(folder).is_ok_and(|entries| {
        entries
            .map(|e| e.unwrap().path())
            .any(|p| if p.is_dir() { has_files(&p) } else { true })
    })
}

#[tokio::test]
async fn a_global_install_goes_to_the_folders_the_tools_variables_name() {
    // The tool, its folder where its variable moves it, and by default.
    let tools = [
        ("claude-code", "moved/claude", ".claude"),
        ("codex", "moved/codex", ".codex"),
        ("gemini-cli", "moved/gemini/.gemini", ".gemini"),
        ("qwen-code", "moved/qwen", ".qwen"),
        ("copilot-cli", "moved/copilot", ".copilot"),
        ("pi", "moved/pi", ".pi/agent"),
        ("opencode", "moved/xdg/opencode", ".config/opencode"),
        ("kilo-cli", "moved/xdg/kilo", ".config/kilo"),
    ];
    let m = Machine::new(vec![instruction()]).await;
    let names: Vec<&str> = tools.iter().map(|(tool, _, _)| *tool).collect();
    let used = m
        .sekisho(
            &["use", "pay", "--global", "--target", &names.join(",")],
            &[
                ("CLAUDE_CONFIG_DIR", &m.path("moved/claude")),
                ("CODEX_HOME", &m.path("moved/codex")),
                ("GEMINI_CLI_HOME", &m.path("moved/gemini")),
                ("QWEN_HOME", &m.path("moved/qwen")),
                ("COPILOT_HOME", &m.path("moved/copilot")),
                ("PI_CODING_AGENT_DIR", &m.path("moved/pi")),
                ("XDG_CONFIG_HOME", &m.path("moved/xdg")),
            ],
        )
        .await;
    assert!(used.status.success(), "{}", text(&used));
    let wrong: Vec<&str> = tools
        .iter()
        .filter(|(_, moved, default)| {
            !has_files(&m.path(moved)) || has_files(&m.path("home").join(default))
        })
        .map(|(tool, _, _)| *tool)
        .collect();
    assert!(wrong.is_empty(), "not moved: {wrong:?}\n{}", text(&used));
}

/// Windows names the variable `Path`, and compares names without case.
const PATH: &str = if cfg!(windows) { "Path" } else { "PATH" };

impl Machine {
    /// Puts a `claude` in `bin` that notes its `CLAUDE_CONFIG_DIR`.
    fn add_claude(&self) {
        std::fs::create_dir(self.path("bin")).unwrap();
        if cfg!(windows) {
            let script = "@echo [%CLAUDE_CONFIG_DIR%]>>\"%~dp0seen.txt\"\r\n";
            std::fs::write(self.path("bin/claude.cmd"), script).unwrap();
        } else {
            let script = "#!/bin/sh\necho \"[$CLAUDE_CONFIG_DIR]\" >> \"${0%/*}/seen.txt\"\n";
            std::fs::write(self.path("bin/claude"), script).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let executable = std::fs::Permissions::from_mode(0o755);
                std::fs::set_permissions(self.path("bin/claude"), executable).unwrap();
            }
        }
    }

    /// Runs the binary with that `claude`, and `CLAUDE_CONFIG_DIR` at
    /// `home` or unset: each `CLAUDE_CONFIG_DIR` that `claude` noted.
    async fn with_claude(&self, args: &[&str], home: Option<&str>) -> Vec<String> {
        let seen = self.path("bin/seen.txt");
        let _ = std::fs::remove_file(&seen);
        let (bin, home) = (self.path("bin"), home.map(|h| self.path(h)));
        let mut vars = vec![
            (PATH, bin.as_path()),
            ("PATHEXT", Path::new(".COM;.EXE;.CMD")),
        ];
        vars.extend(home.iter().map(|h| ("CLAUDE_CONFIG_DIR", h.as_path())));
        let ran = self.sekisho(args, &vars).await;
        assert!(ran.status.success(), "{}", text(&ran));
        std::fs::read_to_string(&seen)
            .unwrap_or_else(|_| panic!("claude never ran: {}", text(&ran)))
            .lines()
            .map(|line| line.trim().trim_matches(['[', ']']).to_owned())
            .collect()
    }
}

#[tokio::test]
async fn use_runs_a_tools_own_program_from_the_path() {
    let m = Machine::new(vec![plugin()]).await;
    m.add_claude();
    m.with_claude(&["use", "pay", "--target", "claude-code"], None)
        .await;
}

const USE: &[&str] = &["use", "pay", "--global", "--target", "claude-code"];

/// Claude Code keeps its plugins in its home, so they are taken out of the
/// one they were installed in.
#[tokio::test]
async fn uninstall_takes_plugins_out_of_the_home_they_were_installed_in() {
    for (installed, now) in [
        (Some("work"), Some("play")),
        (Some("work"), None),
        (None, Some("play")),
    ] {
        let m = Machine::new(vec![plugin()]).await;
        m.add_claude();
        m.with_claude(USE, installed).await;

        let seen = m.with_claude(&["uninstall", "--global"], now).await;

        let home = installed.map_or(String::new(), |h| m.path(h).display().to_string());
        assert!(
            seen.iter().all(|s| *s == home),
            "{installed:?} then {now:?}: {seen:?}"
        );
    }
}

/// Before locks said where the homes were, files went to the default one,
/// but `claude` followed the variable.
#[tokio::test]
async fn an_older_installs_plugins_are_where_the_variable_says() {
    let m = Machine::new(vec![plugin()]).await;
    m.add_claude();
    m.with_claude(USE, None).await;
    let homes = ToolHomes::from_env(&|_| None, &m.path("home"));
    let scope = Scope::global(&m.path("sekisho"), homes);
    let mut lock = scope.read_lock().unwrap();
    lock.homes.clear();
    let signed = lock.signed_bytes(&scope.lock_key().unwrap());
    std::fs::write(scope.lock_path(), signed).unwrap();

    let seen = m
        .with_claude(&["uninstall", "--global"], Some("play"))
        .await;

    let play = m.path("play").display().to_string();
    assert!(seen.iter().all(|s| *s == play), "{seen:?}");
    assert!(!has_files(&m.path("home")), "its files were in the default");
}

#[tokio::test]
async fn a_moved_home_is_refused_until_the_old_one_is_cleaned_up() {
    let m = Machine::new(vec![instruction()]).await;
    let new = m.path("new");
    let use_codex = ["use", "pay", "--target", "codex"];
    let first = m.sekisho(&use_codex, &[]).await;
    assert!(first.status.success(), "{}", text(&first));
    let profile = "sekisho-pay.config.toml";
    assert!(m.path("home/.codex").join(profile).is_file());

    let refused = m.sekisho(&use_codex, &[("CODEX_HOME", &new)]).await;
    assert_eq!(refused.status.code(), Some(3), "{}", text(&refused));
    assert!(text(&refused).contains("Nothing was changed"));
    assert!(text(&refused).contains("`sekisho uninstall --target codex`"));
    assert!(!new.exists());

    let vars: &[(&str, &Path)] = &[("CODEX_HOME", &new)];
    let cleaned = m.sekisho(&["uninstall", "--target", "codex"], vars).await;
    assert!(cleaned.status.success(), "{}", text(&cleaned));
    assert!(!has_files(&m.path("home/.codex")));

    let again = m.sekisho(&use_codex, vars).await;
    assert!(again.status.success(), "{}", text(&again));
    assert!(new.join(profile).is_file());
}
