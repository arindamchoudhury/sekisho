//! Where an install goes: a project folder, or the user's global config
//! (D214). Each tool's home honours the tool's own variable; the defaults
//! here are each adapter task's to confirm against the tool (plan 4, Tasks
//! 6–9).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::lock::Lock;
use crate::adapters::{RelPath, Root, ScopeKind, Tool};
use crate::output::CliError;

/// Each tool's own config folder, and the user's home folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolHomes {
    homes: BTreeMap<Tool, PathBuf>,
    home: PathBuf,
    /// `CLAUDE_CONFIG_DIR` is set, which moves `.claude.json` into it.
    claude_config_dir: bool,
}

impl ToolHomes {
    /// Every tool must be given.
    pub fn new(homes: BTreeMap<Tool, PathBuf>, home: PathBuf) -> Self {
        assert!(
            Tool::ALL.iter().all(|t| homes.contains_key(t)),
            "every tool needs a home"
        );
        Self {
            homes,
            home,
            claude_config_dir: false,
        }
    }

    /// The variable that moves `tool`'s home. [`crate::config::Vars`]
    /// captures exactly these, so one named only elsewhere is never set.
    pub fn variable(tool: Tool) -> &'static str {
        match tool {
            Tool::ClaudeCode => "CLAUDE_CONFIG_DIR",
            Tool::Codex => "CODEX_HOME",
            Tool::GeminiCli => "GEMINI_CLI_HOME",
            Tool::QwenCode => "QWEN_HOME",
            Tool::CopilotCli => "COPILOT_HOME",
            Tool::Pi => "PI_CODING_AGENT_DIR",
            Tool::OpenCode | Tool::KiloCli => "XDG_CONFIG_HOME",
        }
    }

    /// From the tools' variables, else their default folders under `home`.
    /// A relative folder is ignored: the tool takes it from wherever it
    /// starts, which isn't where `sekisho` runs (D245).
    pub fn from_env(var: &dyn Fn(&str) -> Option<String>, home: &Path) -> Self {
        let set = |tool: Tool| {
            var(Self::variable(tool))
                .map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
        };
        let homes = Tool::ALL
            .into_iter()
            .map(|tool| {
                let or = |default: &str| set(tool).unwrap_or_else(|| home.join(default));
                let dir = match tool {
                    Tool::ClaudeCode => or(".claude"),
                    Tool::Codex => or(".codex"),
                    // GEMINI_CLI_HOME stands in for the home folder.
                    Tool::GeminiCli => set(tool)
                        .unwrap_or_else(|| home.to_path_buf())
                        .join(".gemini"),
                    // QWEN_HOME is the `.qwen` folder itself.
                    Tool::QwenCode => or(".qwen"),
                    Tool::OpenCode => or(".config").join("opencode"),
                    Tool::KiloCli => or(".config").join("kilo"),
                    Tool::CopilotCli => or(".copilot"),
                    Tool::Pi => set(tool).unwrap_or_else(|| home.join(".pi").join("agent")),
                };
                (tool, dir)
            })
            .collect();
        Self {
            homes,
            home: home.to_path_buf(),
            claude_config_dir: set(Tool::ClaudeCode).is_some(),
        }
    }

    pub fn get(&self, tool: Tool) -> &Path {
        &self.homes[&tool]
    }

    /// The user's home folder.
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// Where Claude Code keeps `.claude.json` (its user-scope MCP servers):
    /// in `CLAUDE_CONFIG_DIR` when that is set, else in the home folder,
    /// beside `~/.claude`.
    pub fn claude_json(&self) -> (Root, RelPath) {
        let root = if self.claude_config_dir {
            Root::ToolHome(Tool::ClaudeCode)
        } else {
            Root::UserHome
        };
        (
            root,
            RelPath::parse(".claude.json").expect("a plain file name"),
        )
    }
}

/// A project folder's install, or the global one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    kind: ScopeKind,
    /// The project folder; `None` globally.
    project: Option<PathBuf>,
    /// Sekisho's config folder (`SEKISHO_CONFIG_DIR` or the platform's).
    config: PathBuf,
    homes: ToolHomes,
}

impl Scope {
    pub fn project(folder: &Path, config: &Path, homes: ToolHomes) -> Self {
        Self {
            kind: ScopeKind::Project,
            project: Some(folder.to_path_buf()),
            config: config.to_path_buf(),
            homes,
        }
    }

    pub fn global(config: &Path, homes: ToolHomes) -> Self {
        Self {
            kind: ScopeKind::Global,
            project: None,
            config: config.to_path_buf(),
            homes,
        }
    }

    pub fn kind(&self) -> ScopeKind {
        self.kind
    }

    /// The project folder, in a project scope.
    pub fn project_folder(&self) -> Option<&Path> {
        self.project.as_deref()
    }

    /// The folder a root names; `None` for the project in the global scope.
    pub fn root(&self, root: Root) -> Option<PathBuf> {
        match root {
            Root::Project => self.project.clone(),
            Root::ToolHome(tool) => Some(self.homes.get(tool).to_path_buf()),
            Root::UserHome => Some(self.homes.home().to_path_buf()),
            Root::SekishoConfig => Some(match &self.project {
                Some(p) => p.join(".sekisho"),
                None => self.config.clone(),
            }),
        }
    }

    /// This machine's key for signing locks (D236), in Sekisho's config
    /// folder.
    pub fn lock_key(&self) -> Result<super::lock::LockKey, CliError> {
        super::lock::LockKey::load_or_create(&self.config)
    }

    /// The scope's lock, refused when this machine didn't write it (D236).
    pub fn read_lock(&self) -> Result<super::lock::Lock, CliError> {
        super::lock::Lock::read(&self.lock_path(), &self.lock_key()?)
    }

    /// The scope's lock, or an empty one and `true` when this machine
    /// didn't write it, for `use` to start afresh (D236).
    pub fn read_lock_or_fresh(&self) -> Result<(super::lock::Lock, bool), CliError> {
        super::lock::Lock::read_or_fresh(&self.lock_path(), &self.lock_key()?)
    }

    /// The scope's lock file (D201).
    pub fn lock_path(&self) -> PathBuf {
        match &self.project {
            Some(p) => super::lock::project_lock(p),
            None => self.config.join("global").join("lock.json"),
        }
    }

    /// The other scope a session in this one also loads: the global one
    /// for a project; none for the global one (D214).
    pub fn other(&self) -> Option<Scope> {
        self.project
            .as_ref()
            .map(|_| Scope::global(&self.config, self.homes.clone()))
    }

    /// Where `tool`'s home was when `lock` was written.
    fn installed_home(&self, lock: &Lock, tool: Tool) -> PathBuf {
        lock.homes.get(&tool).cloned().unwrap_or_else(|| {
            ToolHomes::from_env(&|_| None, self.homes.home())
                .get(tool)
                .to_path_buf()
        })
    }

    /// This scope with the homes that `lock`, its own, was installed in:
    /// where its paths are, wherever the variables put the homes now
    /// (D245).
    pub fn as_installed(&self, lock: &Lock) -> Scope {
        let mut scope = self.clone();
        for tool in Tool::ALL.into_iter().filter(|t| lock.uses_home(*t)) {
            let home = self.installed_home(lock, tool);
            scope.homes.homes.insert(tool, home);
        }
        scope
    }

    /// When `tool`'s home isn't the one that `lock`, this scope's, was
    /// installed in: both homes, and what to do (D244).
    pub fn moved(&self, lock: &Lock, tool: Tool) -> Option<String> {
        if !lock.uses_home(tool) {
            return None;
        }
        let (old, new) = (self.installed_home(lock, tool), self.homes.get(tool));
        // Another spelling of it, or a link to it, is the same home.
        let real = |dir: &Path| std::fs::canonicalize(dir).ok();
        if old == new || real(&old).is_some_and(|old| real(new) == Some(old)) {
            return None;
        }
        let (flag, place) = match &self.project {
            Some(project) => ("", format!(" in {}", project.display())),
            None => (" --global", String::new()),
        };
        Some(format!(
            "Sekisho installed {title}'s files in {old}, but {title}'s folder is now {new} \
             ({variable} sets it). To use the new folder, run \
             `sekisho uninstall{flag} --target {tool}`{place}, which cleans up the old one, \
             then `sekisho use` again",
            title = tool.title(),
            old = old.display(),
            new = new.display(),
            variable = ToolHomes::variable(tool),
        ))
    }

    /// Sekisho's config folder, where the lock key and the registry of
    /// scopes are (D236, D237).
    pub fn config_dir(&self) -> &Path {
        &self.config
    }

    pub fn homes(&self) -> &ToolHomes {
        &self.homes
    }
}
