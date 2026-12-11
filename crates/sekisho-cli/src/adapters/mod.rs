//! What each coding tool gets from an environment (D192–D216): one adapter
//! per tool turns a delivery document into whole files and keys in shared
//! config files, and the install engine ([`crate::install`]) checks and
//! writes them. Adapters do no I/O.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use sekisho_catalog::delivery::{Delivery, EntryAddress};
use sekisho_catalog::names::EntryKind;
use serde::{Deserialize, Serialize};

use crate::install::Scope;

mod claude_code;
mod codex;
mod copilot_cli;
mod gemini_cli;
mod kilo_cli;
mod opencode;
mod pi;
mod qwen_code;
mod test_adapter;
mod translate;

pub use claude_code::ClaudeCode;
pub use codex::Codex;
pub use copilot_cli::CopilotCli;
pub use gemini_cli::GeminiCli;
pub use kilo_cli::KiloCli;
pub use opencode::OpenCode;
pub use pi::Pi;
pub use qwen_code::QwenCode;
pub use test_adapter::TestAdapter;

/// Every tool `use` can install for, as each adapter task adds its own.
pub fn all() -> Vec<&'static dyn Adapter> {
    vec![
        &ClaudeCode,
        &Codex,
        &GeminiCli,
        &OpenCode,
        &CopilotCli,
        &Pi,
        &QwenCode,
        &KiloCli,
    ]
}

/// The eight coding tools of release 1 (D19).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tool {
    ClaudeCode,
    Codex,
    GeminiCli,
    OpenCode,
    CopilotCli,
    Pi,
    QwenCode,
    KiloCli,
}

impl Tool {
    pub const ALL: [Tool; 8] = [
        Tool::ClaudeCode,
        Tool::Codex,
        Tool::GeminiCli,
        Tool::OpenCode,
        Tool::CopilotCli,
        Tool::Pi,
        Tool::QwenCode,
        Tool::KiloCli,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Tool::ClaudeCode => "claude-code",
            Tool::Codex => "codex",
            Tool::GeminiCli => "gemini-cli",
            Tool::OpenCode => "opencode",
            Tool::CopilotCli => "copilot-cli",
            Tool::Pi => "pi",
            Tool::QwenCode => "qwen-code",
            Tool::KiloCli => "kilo-cli",
        }
    }

    pub fn parse(s: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.as_str() == s)
    }

    /// The tool's name, as people write it.
    pub fn title(self) -> &'static str {
        match self {
            Tool::ClaudeCode => "Claude Code",
            Tool::Codex => "Codex",
            Tool::GeminiCli => "Gemini CLI",
            Tool::OpenCode => "OpenCode",
            Tool::CopilotCli => "GitHub Copilot CLI",
            Tool::Pi => "Pi",
            Tool::QwenCode => "Qwen Code",
            Tool::KiloCli => "Kilo CLI",
        }
    }
}

/// `program` is on `PATH` (with Windows' `PATHEXT` extensions).
pub fn on_path(program: &str) -> bool {
    find_on_path(program).is_some()
}

/// Where `program` is on `PATH`: the first folder holding it, trying
/// Windows' `PATHEXT` extensions in order there (npm installs the coding
/// tools as `.cmd` files, which Windows' process start doesn't search for).
pub fn find_on_path(program: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    find_in(program, &path, std::env::var("PATHEXT").ok().as_deref())
}

/// [`find_on_path`] with `PATH` and `PATHEXT` given.
pub fn find_in(
    program: &str,
    path: &std::ffi::OsStr,
    pathext: Option<&str>,
) -> Option<std::path::PathBuf> {
    let extensions: Vec<String> = if cfg!(windows) {
        pathext
            .unwrap_or(".COM;.EXE;.BAT;.CMD")
            .split(';')
            .filter(|e| !e.is_empty())
            .map(str::to_owned)
            .chain(std::iter::once(String::new()))
            .collect()
    } else {
        vec![String::new()]
    };
    std::env::split_paths(path).find_map(|dir| {
        extensions
            .iter()
            .map(|ext| dir.join(format!("{program}{ext}")))
            .find(|p| p.is_file())
    })
}

impl fmt::Display for Tool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a tool loads, as `use` and `status` group it (D214).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentKind {
    Models,
    McpServers,
    Skills,
    Prompts,
    Plugins,
    /// Text every session loads (D220).
    Instructions,
}

impl ContentKind {
    /// What a catalog entry of `kind` is to a tool; A2A agents reach tools
    /// as MCP tools (D100), and toolkits are never delivered themselves.
    pub fn of(kind: EntryKind) -> ContentKind {
        match kind {
            EntryKind::McpServer | EntryKind::A2aAgent => ContentKind::McpServers,
            EntryKind::Skill | EntryKind::Toolkit => ContentKind::Skills,
            EntryKind::Plugin => ContentKind::Plugins,
            EntryKind::Prompt => ContentKind::Prompts,
            EntryKind::Instruction => ContentKind::Instructions,
        }
    }

    /// One of them, in words.
    pub fn word(self) -> &'static str {
        match self {
            ContentKind::Models => "model setting",
            ContentKind::McpServers => "MCP server",
            ContentKind::Skills => "skill",
            ContentKind::Prompts => "prompt",
            ContentKind::Plugins => "plugin",
            ContentKind::Instructions => "instruction",
        }
    }
}

/// A project install or the user's global one (D214).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeKind {
    Project,
    Global,
}

/// How a tool combines one kind of content from a project and a global
/// install.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layer {
    /// The tool loads both scopes' content of this kind.
    pub both_load: bool,
    /// Which scope's wins a name both define; `None` when names don't meet
    /// (plugins in separately named marketplaces, say).
    pub same_name_wins: Option<ScopeKind>,
}

/// A tool's [`Layer`] for each kind of content, from its docs or source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layering {
    pub models: Layer,
    pub mcp_servers: Layer,
    pub skills: Layer,
    pub prompts: Layer,
    pub plugins: Layer,
    pub instructions: Layer,
}

impl Layering {
    pub fn get(&self, kind: ContentKind) -> Layer {
        match kind {
            ContentKind::Models => self.models,
            ContentKind::McpServers => self.mcp_servers,
            ContentKind::Skills => self.skills,
            ContentKind::Prompts => self.prompts,
            ContentKind::Plugins => self.plugins,
            ContentKind::Instructions => self.instructions,
        }
    }
}

/// Where a path is relative to: the project folder, a tool's own home, the
/// user's home folder, or Sekisho's folder in the scope (`.sekisho/` in a
/// project, the config folder globally).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Root {
    Project,
    ToolHome(Tool),
    UserHome,
    SekishoConfig,
}

/// A relative, `/`-separated path that can't leave its root (D207).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RelPath(String);

/// Why a path was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathError(pub String);

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PathError {}

/// Windows' device names, which no file may take, with any extension.
#[cfg(windows)]
const RESERVED: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

impl RelPath {
    /// Refuses an empty or absolute path, `.` and `..` segments, empty
    /// segments, backslashes and NUL, and on Windows `:`, device names and
    /// segments ending in a dot or a space.
    pub fn parse(s: &str) -> Result<RelPath, PathError> {
        let bad = |why: &str| Err(PathError(format!("the path {s:?} {why}")));
        if s.is_empty() {
            return bad("is empty");
        }
        if s.starts_with('/') {
            return bad("is absolute");
        }
        if s.contains('\\') {
            return bad("has a backslash");
        }
        if s.contains('\0') {
            return bad("has a NUL character");
        }
        for segment in s.split('/') {
            if segment.is_empty() {
                return bad("has an empty segment");
            }
            if segment == "." || segment == ".." {
                return bad("has a . or .. segment");
            }
            #[cfg(windows)]
            {
                if segment.contains(':') {
                    return bad("has a colon");
                }
                if segment.ends_with('.') || segment.ends_with(' ') {
                    return bad("has a segment ending in a dot or a space");
                }
                let stem = segment.split('.').next().unwrap_or("").to_ascii_lowercase();
                if RESERVED.contains(&stem.trim_end()) {
                    return bad("names a Windows device");
                }
            }
        }
        Ok(RelPath(s.to_owned()))
    }

    /// `self/rest`, checked like [`RelPath::parse`].
    pub fn join(&self, rest: &str) -> Result<RelPath, PathError> {
        RelPath::parse(&format!("{}/{rest}", self.0))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The path's segments.
    pub fn segments(&self) -> impl Iterator<Item = &str> {
        self.0.split('/')
    }
}

impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for RelPath {
    type Error = PathError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        RelPath::parse(&s)
    }
}

impl From<RelPath> for String {
    fn from(p: RelPath) -> String {
        p.0
    }
}

/// A shared config file's format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Json,
    /// JSON with comments and trailing commas, which are kept.
    Jsonc,
    Toml,
    /// Markdown with one block Sekisho manages, its lines each a key whose
    /// value is `true` (Gemini CLI's `GEMINI.md` imports, D222). The rest of
    /// the file is the person's and is never changed.
    MarkdownBlock,
    /// A Markdown file of marked sections, each a key whose value is its
    /// text (Pi's `APPEND_SYSTEM.md`, one section per environment, D222);
    /// the person's own text outside them is never changed.
    MarkdownSections,
}

/// What a write is for: a catalog entry, the environment itself (its MCP
/// endpoint, say), or the tool's model settings, which only the tool's
/// model environment writes (D216). The engine tells a clash from the same
/// entry at another digest (D219) by it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Origin {
    Entry(EntryAddress),
    Environment,
    Models,
}

impl Origin {
    pub fn of(entry: &sekisho_catalog::delivery::DeliveredEntry) -> Origin {
        Origin::Entry(EntryAddress {
            kind: entry.kind,
            source: entry.source.clone(),
            name: entry.name.clone(),
        })
    }

    /// The kind of content and its name, for reports; `None` for the
    /// environment's own settings.
    pub fn named(&self) -> Option<(ContentKind, String)> {
        match self {
            Origin::Entry(a) => Some((ContentKind::of(a.kind), a.name.to_string())),
            Origin::Models => Some((ContentKind::Models, "models".to_owned())),
            Origin::Environment => None,
        }
    }
}

/// A whole file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileWrite {
    pub root: Root,
    pub path: RelPath,
    pub content: Vec<u8>,
    pub executable: bool,
    pub origin: Origin,
}

/// One key in a shared config file, the rest of which is the user's.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyWrite {
    pub root: Root,
    pub file: RelPath,
    pub format: Format,
    /// From the document's top: `["mcpServers", "db"]`.
    pub key: Vec<String>,
    pub value: serde_json::Value,
    pub origin: Origin,
}

/// Content a tool can't use (D205), listed once at the end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub what: String,
    pub why: String,
}

/// How `sekisho run` starts a tool (D191, D194).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSpec {
    pub program: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// The run's proxy sets [`sekisho_core::TOOL_HEADER`] on every request
    /// it forwards, replacing any copy: for a tool whose own config can't
    /// carry it (D227).
    #[serde(default, skip_serializing_if = "is_false")]
    pub tool_header: bool,
}

fn is_false(b: &bool) -> bool {
    !b
}

/// What an adapter makes of one environment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rendered {
    pub files: Vec<FileWrite>,
    pub keys: Vec<KeyWrite>,
    pub skipped: Vec<Skipped>,
    /// Anything else the person should know, listed with the skipped.
    pub warnings: Vec<String>,
    pub run: Option<RunSpec>,
    /// Bytes of instructions every session of the tool loads from this
    /// environment (D221), for `use`'s warning over all of a scope's.
    pub always_loaded: u64,
}

/// What an adapter renders with, besides the delivery document.
pub struct RenderContext<'a> {
    pub scope: &'a Scope,
    /// Every delivered file's bytes by SHA-256, already checked.
    pub blobs: &'a BTreeMap<String, Vec<u8>>,
    /// Each delivered plugin's installed name (D204).
    pub plugin_names: &'a HashMap<EntryAddress, String>,
    /// The environment's local MCP servers, as each is started (Task 5).
    pub local_servers: &'a [crate::install::launch::LocalServer],
    /// This environment is the tool's model environment: only then does
    /// the adapter render model settings and a [`RunSpec`] (D216).
    pub models: bool,
    /// `sekisho` as the user would type it: `sekisho` on `PATH`, else its
    /// absolute path.
    pub sekisho: &'a str,
    /// A file of the scope as it is now, if it is UTF-8 text: for a
    /// setting of the person's the adapter must respect (D223).
    pub read: &'a dyn Fn(Root, &RelPath) -> Option<String>,
    /// How the tools sign in to the environment's MCP endpoint (D280).
    pub mcp_sign_in: crate::mcp_sign_in::McpSignIn,
    /// The bridge's variables that are set as `use` runs.
    pub set_vars: &'a std::collections::BTreeSet<String>,
}

/// Why an adapter couldn't render.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterError(pub String);

impl fmt::Display for AdapterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AdapterError {}

impl From<PathError> for AdapterError {
    fn from(e: PathError) -> Self {
        AdapterError(e.0)
    }
}

/// One list of named things in a tool's config file, MCP servers or
/// plugin marketplaces, which `sekisho status` reads for names Sekisho
/// didn't write (D211).
pub(crate) struct ConfigList {
    pub root: Root,
    pub file: String,
    pub format: Format,
    pub at: &'static [&'static str],
    pub kind: ContentKind,
}

impl ConfigList {
    pub(crate) fn new(
        root: Root,
        file: &str,
        format: Format,
        at: &'static [&'static str],
        kind: ContentKind,
    ) -> Self {
        Self {
            root,
            file: file.to_owned(),
            format,
            at,
            kind,
        }
    }
}

/// The names in `lists` that no lock in `locks` holds, each with its file.
/// A list whose file is missing, unreadable or of another shape adds none.
pub(crate) fn unmanaged_in(
    tool: Tool,
    scope: &Scope,
    locks: &[&crate::install::lock::Lock],
    lists: &[ConfigList],
) -> Vec<UnmanagedItem> {
    let mut out = Vec::new();
    for list in lists {
        let (Some(dir), Ok(file)) = (scope.root(list.root), RelPath::parse(&list.file)) else {
            continue;
        };
        let mut path = dir;
        path.extend(file.as_str().split('/'));
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let at: Vec<String> = list.at.iter().map(|s| (*s).to_owned()).collect();
        let Ok(Some(serde_json::Value::Object(map))) =
            crate::install::merge::get(list.format, &text, &at)
        else {
            continue;
        };
        for name in map.keys() {
            let held = locks.iter().any(|lock| {
                lock.keys.iter().any(|k| {
                    k.root == list.root
                        && k.file == file
                        && k.key.len() > at.len()
                        && k.key[..at.len()] == at[..]
                        && k.key[at.len()] == *name
                })
            });
            if !held {
                out.push(UnmanagedItem {
                    tool,
                    kind: list.kind,
                    name: name.clone(),
                    file: crate::install::what_file(scope, list.root, &file),
                });
            }
        }
    }
    out
}

/// A server or marketplace in a tool's config that Sekisho didn't write
/// (D211).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnmanagedItem {
    pub tool: Tool,
    pub kind: ContentKind,
    pub name: String,
    pub file: String,
}

/// A command of a tool's own that makes it load what an install wrote
/// (D235), such as `claude plugin install`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCommand {
    pub program: String,
    pub args: Vec<String>,
    /// The folder it runs in, where the tool applies it: a project
    /// install's (Claude Code's `--scope local`); `None` for anywhere.
    pub dir: Option<std::path::PathBuf>,
}

/// `arg` as the person's shell takes it, to paste: POSIX shells, or
/// PowerShell on Windows, each in single quotes unless it holds only
/// plain characters.
pub fn shell_quote(arg: &str, windows: bool) -> String {
    let plain =
        |c: char| c.is_ascii_alphanumeric() || "-_./:@=+,%".contains(c) || (windows && c == '\\');
    if !arg.is_empty() && arg.chars().all(plain) {
        return arg.to_owned();
    }
    if windows {
        format!("'{}'", arg.replace('\'', "''"))
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

impl fmt::Display for ToolCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&shell_quote(&self.program, cfg!(windows)))?;
        for a in &self.args {
            write!(f, " {}", shell_quote(a, cfg!(windows)))?;
        }
        Ok(())
    }
}

/// What an install has declared that the tool must also register itself
/// (D235): Claude Code's plugin marketplaces of Sekisho's, by name with
/// their folder, and their plugins as `<plugin>@<marketplace>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Registered {
    pub marketplaces: BTreeMap<String, String>,
    pub plugins: std::collections::BTreeSet<String>,
}

/// One coding tool.
pub trait Adapter {
    fn tool(&self) -> Tool;

    /// The tool is there: its folder exists, or its program is on `PATH`.
    fn detect(&self, scope: &Scope) -> bool;

    /// The tool's files and keys for one environment. No I/O.
    fn render(&self, d: &Delivery, ctx: &RenderContext<'_>) -> Result<Rendered, AdapterError>;

    /// What the tool's config holds that no install wrote (D211); `locks`
    /// are both scopes', so the other scope's install is never listed.
    fn unmanaged(&self, scope: &Scope, locks: &[&crate::install::lock::Lock])
    -> Vec<UnmanagedItem>;

    /// How the tool combines a project and a global install (D214).
    fn layering(&self) -> Layering;

    /// How `sekisho run` starts the tool with `d` as its model environment;
    /// `None` when the tool takes its key without `sekisho run`, or `d` has
    /// no model it can use. `sekisho run` asks this of a delivery document
    /// it fetched, never of the lock, which a repository could carry.
    fn run_spec(&self, _d: &Delivery) -> Option<RunSpec> {
        None
    }

    /// How `use` tells the person to start the tool with `d`'s models:
    /// through `sekisho run` when the tool needs it.
    fn start_hint(&self, d: &Delivery) -> Option<String> {
        self.run_spec(d).map(|_| {
            let tool = self.tool();
            format!(
                "Start {} with `sekisho run {tool}`: it takes its key from the run.",
                tool.title()
            )
        })
    }

    /// What `use` tells the person about this tool in `scope`, such as a
    /// step the tool needs before it reads the install.
    fn note(&self, _scope: &Scope) -> Option<String> {
        None
    }

    /// What the install in `scope` declares that the tool registers only
    /// through its own commands (D235); read before and after an install.
    fn registered(&self, _scope: &Scope) -> Registered {
        Registered::default()
    }

    /// The tool's own commands that bring its registry from `before` to
    /// what `scope` declares now: `use` and `uninstall` run them (D235).
    fn registrations(&self, _scope: &Scope, _before: &Registered) -> Vec<ToolCommand> {
        Vec::new()
    }
}

#[cfg(test)]
mod quoting_tests {
    use super::*;

    /// A printed command can be pasted into the person's shell: POSIX
    /// shells, or PowerShell on Windows. Anything but plain characters is
    /// quoted, so `$`, `;`, `&`, `|`, `*` and backticks can't run anything.
    #[test]
    fn arguments_are_quoted_for_the_platforms_shell() {
        for (arg, posix, windows) in [
            ("fmt@sekisho-pay", "fmt@sekisho-pay", "fmt@sekisho-pay"),
            ("/work/my app", "'/work/my app'", "'/work/my app'"),
            ("it's", r"'it'\''s'", "'it''s'"),
            ("a$b;c&d|e*f`g", "'a$b;c&d|e*f`g'", "'a$b;c&d|e*f`g'"),
            ("", "''", "''"),
            (r"C:\work\app", r"'C:\work\app'", r"C:\work\app"),
        ] {
            assert_eq!(shell_quote(arg, false), posix, "{arg}");
            assert_eq!(shell_quote(arg, true), windows, "{arg}");
        }
        let c = ToolCommand {
            program: "claude".into(),
            args: vec!["plugin".into(), "add".into(), "/my dir".into()],
            dir: None,
        };
        assert_eq!(c.to_string(), "claude plugin add '/my dir'");
    }
}
