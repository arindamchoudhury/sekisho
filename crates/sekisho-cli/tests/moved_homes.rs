//! A tool's home that moves between two commands (D244, D245), because a
//! variable such as `CODEX_HOME` changed: `use` and `run` stop and explain,
//! and `uninstall` and `status` follow the home that was installed in.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sekisho_catalog::delivery::{Defaults, DeliveredModel, Delivery, Registries};
use sekisho_cli::adapters::{Adapter, ClaudeCode, Codex, Tool};
use sekisho_cli::commands::{Context, StatusArgs, status_report};
use sekisho_cli::config::{Dirs, Vars};
use sekisho_cli::credentials::MemoryStore;
use sekisho_cli::install::lock::Lock;
use sekisho_cli::install::{self, InstallError, Options, Report, Scope, ToolHomes, status};
use sekisho_cli::run;
use sekisho_core::formats::ClientApi;
use sekisho_core::names::{EnvName, ModelName};
use tempfile::TempDir;
use time::OffsetDateTime;

const PROFILE: &str = "sekisho-pay.config.toml";

struct World {
    tmp: TempDir,
}

impl World {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        for folder in ["home", "app", "api"] {
            std::fs::create_dir(tmp.path().join(folder)).unwrap();
        }
        Self { tmp }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.tmp.path().join(rel)
    }

    fn homes(&self, vars: &[(&str, &Path)]) -> ToolHomes {
        let vars: HashMap<&str, String> = vars
            .iter()
            .map(|(k, v)| (*k, v.to_str().unwrap().to_owned()))
            .collect();
        ToolHomes::from_env(&|k| vars.get(k).cloned(), &self.path("home"))
    }

    /// The global scope, with Codex's home at `codex_home`, else the default.
    fn global(&self, codex_home: Option<&str>) -> Scope {
        Scope::global(&self.path("config"), self.codex(codex_home))
    }

    fn project(&self, folder: &str, codex_home: Option<&str>) -> Scope {
        Scope::project(
            &self.path(folder),
            &self.path("config"),
            self.codex(codex_home),
        )
    }

    fn codex(&self, home: Option<&str>) -> ToolHomes {
        let home = home.map(|h| self.path(h));
        let vars: Vec<(&str, &Path)> = home.iter().map(|h| ("CODEX_HOME", h.as_path())).collect();
        self.homes(&vars)
    }

    /// Every file under the folder and what is in it.
    fn files(&self, rel: &str) -> Vec<(PathBuf, Vec<u8>)> {
        let mut found = Vec::new();
        let mut folders = vec![self.path(rel)];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let bytes = std::fs::read(&path).unwrap();
                    found.push((path, bytes));
                }
            }
        }
        found.sort();
        found
    }
}

fn pay() -> Delivery {
    let model = ModelName::parse("any").unwrap();
    Delivery {
        environment: EnvName::parse("pay").unwrap(),
        notice: String::new(),
        revision: String::new(),
        gateway_url: "https://gw.example.com/env/pay".into(),
        models: vec![DeliveredModel {
            name: model.clone(),
            apis: vec![ClientApi::Messages, ClientApi::Responses],
        }],
        defaults: Defaults {
            anthropic: Some(model.clone()),
            openai: Some(model),
            gemini: None,
            small: None,
        },
        mcp: None,
        entries: Vec::new(),
        quarantined: Vec::new(),
        registries: Registries::default(),
    }
    .seal()
}

fn use_pay(scope: &Scope, adapters: &[&dyn Adapter]) -> Result<Report, InstallError> {
    let none = |sha: &str| panic!("nothing to fetch: {sha}");
    install::install(&pay(), adapters, scope, &Options::default(), &none)
}

fn uninstall(scope: &Scope) -> Report {
    install::uninstall(scope, None, None, &Options::default()).unwrap()
}

/// Makes the scope's lock one from before locks said where homes were.
fn forget_homes(scope: &Scope) {
    let path = scope.lock_path();
    let mut lock: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    lock.as_object_mut().unwrap().remove("homes");
    let lock = Lock {
        mac: None,
        ..serde_json::from_value(lock).unwrap()
    };
    std::fs::write(&path, lock.signed_bytes(&scope.lock_key().unwrap())).unwrap();
    assert!(scope.read_lock().is_ok());
}

fn same(text: &str) -> String {
    text.replace('\\', "/")
}

#[test]
fn use_stops_when_a_tools_home_moved() {
    for (from, to) in [
        (None, Some("new")),
        (Some("old"), None),
        (Some("old"), Some("new")),
    ] {
        let w = World::new();
        use_pay(&w.global(from), &[&Codex]).unwrap();
        let before = w.files("");

        let stopped = use_pay(&w.global(to), &[&Codex]).unwrap_err();

        assert!(
            matches!(stopped, InstallError::Refused(_)),
            "{from:?} to {to:?}: {stopped:?}"
        );
        let says = same(&stopped.to_string());
        for part in [
            &same(w.path(from.unwrap_or("home/.codex")).to_str().unwrap()),
            &same(w.path(to.unwrap_or("home/.codex")).to_str().unwrap()),
            "CODEX_HOME",
            "`sekisho uninstall --global --target codex`",
        ] {
            assert!(says.contains(part), "{part} isn't in: {says}");
        }
        assert_eq!(w.files(""), before, "{from:?} to {to:?} changed files");
    }
}

#[test]
fn use_for_another_tool_goes_on_and_keeps_where_the_moved_one_is() {
    let w = World::new();
    use_pay(&w.global(Some("old")), &[&Codex]).unwrap();

    use_pay(&w.global(Some("new")), &[&ClaudeCode]).unwrap();

    assert!(w.path("home/.claude/settings.json").is_file());
    assert!(use_pay(&w.global(Some("new")), &[&Codex]).is_err());
    uninstall(&w.global(Some("new")));
    assert_eq!(w.files("old"), []);
    assert_eq!(w.files("home"), []);
}

#[test]
fn another_spelling_of_the_same_home_is_not_a_move() {
    let w = World::new();
    use_pay(&w.global(None), &[&Codex]).unwrap();
    let again = use_pay(&w.global(Some("home/../home/.codex")), &[&Codex]).unwrap();
    assert_eq!(again.items, []);
}

#[test]
fn uninstall_cleans_up_the_home_that_was_installed_in() {
    let w = World::new();
    use_pay(&w.global(Some("old")), &[&Codex]).unwrap();
    // The person's own files, where Sekisho never wrote.
    std::fs::create_dir(w.path("new")).unwrap();
    std::fs::copy(w.path("old").join(PROFILE), w.path("new").join(PROFILE)).unwrap();
    std::fs::copy(w.path("old/config.toml"), w.path("new/config.toml")).unwrap();
    let theirs = w.files("new");

    uninstall(&w.global(Some("new")));

    assert_eq!(w.files("old"), []);
    assert_eq!(w.files("new"), theirs);
    // Nothing is in the way of the new home any more.
    std::fs::remove_dir_all(w.path("new")).unwrap();
    use_pay(&w.global(Some("new")), &[&Codex]).unwrap();
    assert!(w.path("new").join(PROFILE).is_file());
}

/// Until homes followed their variables, every install went to the
/// default one, whatever the variables said.
#[test]
fn a_lock_without_homes_was_installed_in_the_default_ones() {
    let w = World::new();
    use_pay(&w.global(None), &[&Codex]).unwrap();
    forget_homes(&w.global(None));
    assert!(use_pay(&w.global(Some("new")), &[&Codex]).is_err());
    assert_eq!(status::drift(&w.global(Some("new"))).unwrap(), []);

    // Another tool's install keeps that so.
    use_pay(&w.global(Some("new")), &[&ClaudeCode]).unwrap();
    assert!(use_pay(&w.global(Some("new")), &[&Codex]).is_err());

    uninstall(&w.global(Some("new")));
    assert_eq!(w.files("home"), []);
    assert_eq!(w.files("new"), []);
}

/// `.claude.json` is in the person's home, or in `CLAUDE_CONFIG_DIR`; both
/// installs below hold settings in Claude Code's own home too.
#[test]
fn claude_codes_home_moves_too() {
    let w = World::new();
    let at = |dir: &Path| Scope::global(&w.path("config"), w.homes(&[("CLAUDE_CONFIG_DIR", dir)]));
    use_pay(&at(&w.path("work")), &[&ClaudeCode]).unwrap();
    let says = use_pay(&at(&w.path("play")), &[&ClaudeCode])
        .unwrap_err()
        .to_string();
    assert!(says.contains("CLAUDE_CONFIG_DIR"), "{says}");
    uninstall(&at(&w.path("play")));
    assert_eq!(w.files("work"), []);
}

/// Two projects share a Codex profile, in a home that isn't the current
/// one: removing it for one of them would take it from the other.
#[test]
fn a_file_another_project_still_holds_stays_after_a_move() {
    let w = World::new();
    use_pay(&w.project("app", Some("old")), &[&Codex]).unwrap();
    use_pay(&w.project("api", Some("old")), &[&Codex]).unwrap();
    let profile = w.path("old").join(PROFILE);

    uninstall(&w.project("app", Some("new")));
    assert!(profile.is_file(), "api still needs it");

    uninstall(&w.project("api", Some("new")));
    assert!(!profile.exists());
}

/// The same path in the current home is another file: an install there
/// doesn't keep the old home's copy from being removed.
#[test]
fn a_project_in_another_home_holds_only_its_own_file() {
    let w = World::new();
    use_pay(&w.project("app", Some("old")), &[&Codex]).unwrap();
    use_pay(&w.project("api", Some("new")), &[&Codex]).unwrap();

    uninstall(&w.project("app", Some("new")));

    assert!(!w.path("old").join(PROFILE).exists());
    assert!(w.path("new").join(PROFILE).is_file());
}

#[tokio::test]
async fn status_follows_the_installed_home_and_says_it_moved() {
    let w = World::new();
    use_pay(&w.global(Some("old")), &[&Codex]).unwrap();
    let store = MemoryStore::default();
    let new = w.path("new");
    let context = |vars: &[(&str, &str)]| Context {
        vars: Vars::from_pairs(vars),
        dirs: Dirs::at(w.path("config")),
        store: &store,
        folder: w.path("app"),
        home: w.path("home"),
        sekisho: "sekisho".into(),
        now: OffsetDateTime::now_utc(),
    };
    let args = StatusArgs {
        global: true,
        offline: true,
        ..StatusArgs::default()
    };

    let moved = context(&[("CODEX_HOME", new.to_str().unwrap())]);
    let report = status_report(&moved, &args).await.unwrap();
    assert!(report.drift.is_empty(), "nothing was edited");
    let notices = same(&report.notices.join("\n"));
    for part in [
        &same(w.path("old").to_str().unwrap()),
        &same(new.to_str().unwrap()),
        "CODEX_HOME",
        "`sekisho uninstall --global --target codex`",
    ] {
        assert!(notices.contains(part), "{part} isn't in: {notices}");
    }

    std::fs::remove_file(w.path("old").join(PROFILE)).unwrap();
    let report = status_report(&moved, &args).await.unwrap();
    assert_eq!(report.drift.len(), 1, "the installed profile is gone");

    let old = w.path("old");
    let back = context(&[("CODEX_HOME", old.to_str().unwrap())]);
    let report = status_report(&back, &args).await.unwrap();
    assert!(report.notices.is_empty(), "{:?}", report.notices);
}

/// Codex doesn't stop for a missing profile: it calls its own default
/// provider, past the gateway.
#[test]
fn run_refuses_a_tool_whose_home_moved() {
    let w = World::new();
    use_pay(&w.project("app", Some("old")), &[&Codex]).unwrap();
    assert!(run::plan(Tool::Codex, &w.project("app", Some("old"))).is_ok());

    let refused = run::plan(Tool::Codex, &w.project("app", Some("new"))).unwrap_err();

    assert!(refused.message.contains("CODEX_HOME"), "{refused:?}");
    assert!(
        refused
            .message
            .contains("`sekisho uninstall --target codex`"),
        "{refused:?}"
    );
}

/// The tool takes a relative folder from wherever it starts, which isn't
/// where Sekisho runs.
#[test]
fn a_relative_home_is_ignored() {
    let w = World::new();
    for variable in Tool::ALL.map(ToolHomes::variable) {
        assert_eq!(
            w.homes(&[(variable, Path::new("some/folder"))]),
            w.homes(&[]),
            "{variable}"
        );
    }
}
