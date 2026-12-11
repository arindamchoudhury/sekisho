//! The environment's MCP endpoint in each tool's config (plan 5, Task 16;
//! D216, D273, D280): `sekisho-<env>`, through the install engine with the
//! real adapters, in both scopes and both ways of signing in. With `tool`,
//! a remote entry with the tool's client ID and `x-sekisho-tool` where its
//! config takes them; with `cli`, a local server running `sekisho mcp`,
//! the bridge's variables passed by name. A project's `.mcp.json`, which
//! Claude Code and GitHub Copilot CLI both read, gets one value both can
//! use.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use sekisho_catalog::delivery::{Defaults, DeliveredEntry, Delivery, McpEndpoint, Registries};
use sekisho_catalog::model::{EntrySpec, McpRuntime, McpServerSpec, sha256_hex};
use sekisho_catalog::names::{EntryKind, EntryName, SourceName};
use sekisho_cli::adapters::{
    Adapter, ClaudeCode, Codex, CopilotCli, GeminiCli, KiloCli, OpenCode, Pi, QwenCode, Tool,
};
use sekisho_cli::install::{self, Options, Report, Scope, Sign, ToolHomes};
use sekisho_cli::mcp_sign_in::{McpChoice, McpSignIn, Why, bridge_vars};
use sekisho_core::names::EnvName;
use serde_json::{Value, json};
use tempfile::TempDir;
use time::OffsetDateTime;

const TOOLS: [Tool; 8] = [
    Tool::ClaudeCode,
    Tool::Codex,
    Tool::GeminiCli,
    Tool::QwenCode,
    Tool::OpenCode,
    Tool::KiloCli,
    Tool::CopilotCli,
    Tool::Pi,
];

fn adapter(tool: Tool) -> &'static dyn Adapter {
    match tool {
        Tool::ClaudeCode => &ClaudeCode,
        Tool::Codex => &Codex,
        Tool::GeminiCli => &GeminiCli,
        Tool::QwenCode => &QwenCode,
        Tool::OpenCode => &OpenCode,
        Tool::KiloCli => &KiloCli,
        Tool::CopilotCli => &CopilotCli,
        Tool::Pi => &Pi,
    }
}

struct World {
    _tmp: TempDir,
    project: PathBuf,
    config: PathBuf,
    home: PathBuf,
}

impl World {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let project = tmp.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        Self {
            project,
            config: tmp.path().join("config"),
            home: tmp.path().join("home"),
            _tmp: tmp,
        }
    }

    fn homes(&self) -> ToolHomes {
        ToolHomes::from_env(&|_| None, &self.home)
    }

    fn scope(&self, project: bool) -> Scope {
        if project {
            Scope::project(&self.project, &self.config, self.homes())
        } else {
            Scope::global(&self.config, self.homes())
        }
    }

    /// The file a tool keeps its MCP servers in, and their key.
    fn servers(&self, tool: Tool, project: bool) -> (PathBuf, &'static str) {
        let (p, h) = (&self.project, &self.home);
        match (tool, project) {
            (Tool::ClaudeCode | Tool::CopilotCli, true) => (p.join(".mcp.json"), "mcpServers"),
            (Tool::ClaudeCode, false) => (h.join(".claude.json"), "mcpServers"),
            (Tool::CopilotCli, false) => (h.join(".copilot/mcp-config.json"), "mcpServers"),
            (Tool::Codex, true) => (p.join(".codex/config.toml"), "mcp_servers"),
            (Tool::Codex, false) => (h.join(".codex/config.toml"), "mcp_servers"),
            (Tool::GeminiCli, true) => (p.join(".gemini/settings.json"), "mcpServers"),
            (Tool::GeminiCli, false) => (h.join(".gemini/settings.json"), "mcpServers"),
            (Tool::QwenCode, true) => (p.join(".qwen/settings.json"), "mcpServers"),
            (Tool::QwenCode, false) => (h.join(".qwen/settings.json"), "mcpServers"),
            (Tool::OpenCode, true) => (p.join(".opencode/opencode.json"), "mcp"),
            (Tool::OpenCode, false) => (h.join(".config/opencode/opencode.json"), "mcp"),
            (Tool::KiloCli, true) => (p.join(".kilo/kilo.json"), "mcp"),
            (Tool::KiloCli, false) => (h.join(".config/kilo/kilo.json"), "mcp"),
            (Tool::Pi, true) => (p.join(".pi/mcp.json"), "mcpServers"),
            (Tool::Pi, false) => (h.join(".pi/agent/mcp.json"), "mcpServers"),
        }
    }

    /// The tool's servers as JSON, `{}` when there are none.
    fn servers_of(&self, tool: Tool, project: bool) -> Value {
        let (path, key) = self.servers(tool, project);
        doc(&path)[key].clone()
    }

    fn entry(&self, tool: Tool, project: bool, env: &str) -> Value {
        self.servers_of(tool, project)[format!("sekisho-{env}")].clone()
    }

    fn install(&self, tools: &[Tool], project: bool, d: &Delivery, options: &Options) -> Report {
        let adapters: Vec<&dyn Adapter> = tools.iter().map(|t| adapter(*t)).collect();
        let fetch = |_: &str| -> Result<Vec<u8>, install::InstallError> { unreachable!() };
        install::install(d, &adapters, &self.scope(project), options, &fetch)
            .unwrap_or_else(|e| panic!("{tools:?}: {e:?}"))
    }

    /// Every file under the world, as text.
    fn every_file(&self) -> String {
        fn walk(dir: &Path, out: &mut String) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for e in entries.flatten() {
                let path = e.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if let Ok(text) = std::fs::read_to_string(&path) {
                    out.push_str(&text);
                }
            }
        }
        let mut out = String::new();
        walk(self._tmp.path(), &mut out);
        out
    }
}

/// A file as JSON (a TOML file as its JSON), `{}` when missing.
fn doc(path: &Path) -> Value {
    let Ok(text) = std::fs::read_to_string(path) else {
        return json!({});
    };
    if path.extension().is_some_and(|e| e == "toml") {
        let parsed: toml_edit::DocumentMut = text.parse().unwrap();
        toml_json(parsed.as_item())
    } else {
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }
}

fn toml_json(item: &toml_edit::Item) -> Value {
    use toml_edit::{Item, Value as V};
    fn value(v: &V) -> Value {
        match v {
            V::String(s) => json!(s.value()),
            V::Integer(i) => json!(i.value()),
            V::Float(f) => json!(f.value()),
            V::Boolean(b) => json!(b.value()),
            V::Datetime(d) => json!(d.value().to_string()),
            V::Array(a) => Value::Array(a.iter().map(value).collect()),
            V::InlineTable(t) => {
                Value::Object(t.iter().map(|(k, v)| (k.to_owned(), value(v))).collect())
            }
        }
    }
    match item {
        Item::None => Value::Null,
        Item::Value(v) => value(v),
        Item::Table(t) => Value::Object(
            t.iter()
                .map(|(k, v)| (k.to_owned(), toml_json(v)))
                .collect(),
        ),
        Item::ArrayOfTables(a) => Value::Array(
            a.iter()
                .map(|t| {
                    Value::Object(
                        t.iter()
                            .map(|(k, v)| (k.to_owned(), toml_json(v)))
                            .collect(),
                    )
                })
                .collect(),
        ),
    }
}

/// A remote server the endpoint carries: never written on its own.
fn remote_server(name: &str) -> DeliveredEntry {
    DeliveredEntry {
        kind: EntryKind::McpServer,
        source: SourceName::parse("team").unwrap(),
        name: EntryName::parse(name).unwrap(),
        commit: "c1".into(),
        digest: sha256_hex(name.as_bytes()),
        applied_at: OffsetDateTime::UNIX_EPOCH,
        tools: None,
        spec: EntrySpec::McpServer(McpServerSpec {
            description: String::new(),
            runtime: McpRuntime::Remote {
                url: format!("https://{name}.example.com/mcp"),
            },
            config: Vec::new(),
            tool_preview: Vec::new(),
            unsupported_tools: Vec::new(),
            static_oauth: false,
            oauth_scopes: None,
            sign_in: Default::default(),
            instructions: Default::default(),
        }),
        files: Vec::new(),
    }
}

fn url(env: &str) -> String {
    format!("https://gw.example.com/env/{env}/mcp")
}

fn client_ids() -> BTreeMap<String, String> {
    [
        "claude-code",
        "gemini-cli",
        "opencode",
        "copilot-cli",
        "pi",
        "qwen-code",
        "kilo-cli",
    ]
    .into_iter()
    .map(|t| (t.to_owned(), format!("sekisho-{t}")))
    .collect()
}

fn delivery(env: &str, mcp: Option<McpEndpoint>) -> Delivery {
    Delivery {
        environment: EnvName::parse(env).unwrap(),
        notice: String::new(),
        revision: String::new(),
        gateway_url: format!("https://gw.example.com/env/{env}"),
        models: Vec::new(),
        defaults: Defaults::default(),
        mcp,
        entries: vec![remote_server("issues")],
        quarantined: Vec::new(),
        registries: Registries::default(),
    }
    .seal()
}

fn served(env: &str) -> Delivery {
    delivery(
        env,
        Some(McpEndpoint {
            url: url(env),
            client_ids: client_ids(),
            client_id: None,
        }),
    )
}

fn options(sign_in: McpSignIn, set: &[&str]) -> Options {
    Options {
        mcp: Some(McpChoice {
            sign_in,
            why: Why::Flag,
        }),
        set_vars: set.iter().map(|s| (*s).to_owned()).collect::<BTreeSet<_>>(),
        ..Options::default()
    }
}

fn header(tool: &str) -> Value {
    json!({"x-sekisho-tool": tool})
}

/// The endpoint each tool gets with its own sign-in.
fn expected_tool(tool: Tool, project: bool, env: &str) -> Value {
    let u = url(env);
    let name = tool.as_str();
    let client = format!("sekisho-{name}");
    match (tool, project) {
        // `.mcp.json` is read by both: neither one's client nor header.
        (Tool::ClaudeCode | Tool::CopilotCli, true) => json!({"type": "http", "url": u}),
        (Tool::ClaudeCode, false) => json!({
            "type": "http", "url": u, "headers": header(name),
            "oauth": {"clientId": client},
        }),
        (Tool::CopilotCli, false) => json!({
            "type": "http", "url": u, "headers": header(name),
            "oauthClientId": client, "oauthPublicClient": true,
        }),
        // Sekisho has no client for Codex: it registers itself.
        (Tool::Codex, _) => json!({"url": u, "http_headers": header(name)}),
        (Tool::GeminiCli, _) => json!({
            "url": u, "type": "http", "headers": header(name),
            "oauth": {"enabled": true, "clientId": client},
        }),
        (Tool::QwenCode, _) => json!({
            "httpUrl": u, "headers": header(name),
            "oauth": {"enabled": true, "clientId": client},
        }),
        (Tool::OpenCode | Tool::KiloCli, _) => json!({
            "type": "remote", "url": u, "enabled": true, "headers": header(name),
            "oauth": {"clientId": client},
        }),
        (Tool::Pi, _) => json!({
            "url": u, "type": "http", "headers": header(name),
            "oauth": {"clientId": client},
        }),
    }
}

/// The bridge each tool gets, with `SEKISHO_URL` set as `use` runs.
fn expected_cli(tool: Tool, project: bool, env: &str) -> Value {
    let name = tool.as_str();
    let args = json!(["mcp", env, "--tool", name]);
    let names: Vec<&str> = bridge_vars();
    match (tool, project) {
        // One value for both readers of `.mcp.json`: no `--tool`, and the
        // variables Copilot CLI must be handed, by name.
        (Tool::ClaudeCode | Tool::CopilotCli, true) => json!({
            "command": "sekisho", "args": ["mcp", env],
            "env": {"SEKISHO_URL": "${SEKISHO_URL}"},
        }),
        (Tool::CopilotCli, false) => json!({
            "command": "sekisho", "args": args,
            "env": {"SEKISHO_URL": "${SEKISHO_URL}"},
        }),
        (Tool::Codex, _) => json!({"command": "sekisho", "args": args, "env_vars": names}),
        (Tool::OpenCode | Tool::KiloCli, _) => json!({
            "type": "local", "command": ["sekisho", "mcp", env, "--tool", name], "enabled": true,
        }),
        _ => json!({"command": "sekisho", "args": args}),
    }
}

/// Gemini CLI's list of variables its servers may see.
fn gemini_allowed(w: &World, project: bool) -> Value {
    let (path, _) = w.servers(Tool::GeminiCli, project);
    doc(&path)["security"]["environmentVariableRedaction"]["allowed"].clone()
}

#[test]
fn each_tool_gets_the_endpoint_with_its_own_sign_in() {
    for project in [true, false] {
        for tool in TOOLS {
            let w = World::new();
            w.install(
                &[tool],
                project,
                &served("dev"),
                &options(McpSignIn::Tool, &[]),
            );
            let servers = w.servers_of(tool, project);
            assert_eq!(
                servers["sekisho-dev"],
                expected_tool(tool, project, "dev"),
                "{tool:?} project={project}"
            );
            // The remote server comes through the endpoint only.
            assert!(servers.get("issues").is_none(), "{tool:?}: {servers}");
            assert!(!w.every_file().contains("issues.example.com"), "{tool:?}");
        }
    }
}

#[test]
fn each_tool_gets_the_bridge_with_cli() {
    for project in [true, false] {
        for tool in TOOLS {
            let w = World::new();
            let report = w.install(
                &[tool],
                project,
                &served("dev"),
                &options(McpSignIn::Cli, &["SEKISHO_URL"]),
            );
            assert_eq!(
                w.entry(tool, project, "dev"),
                expected_cli(tool, project, "dev"),
                "{tool:?} project={project}"
            );
            // Gemini CLI hides `*KEY*` variables from its servers (and all
            // in GitHub Actions) unless they are allowed by name.
            let allowed = gemini_allowed(&w, project);
            if tool == Tool::GeminiCli {
                assert_eq!(allowed, json!(bridge_vars()));
            } else {
                assert!(allowed.is_null());
            }
            assert!(
                report.warnings.iter().all(|w| !w.contains("sekisho mcp")),
                "{tool:?}: {:?}",
                report.warnings
            );
            assert!(!w.every_file().contains(&url("dev")), "{tool:?}");
        }
    }
}

#[test]
fn switching_either_way_leaves_nothing_of_the_other() {
    for project in [true, false] {
        for tool in TOOLS {
            let w = World::new();
            let d = served("dev");
            w.install(
                &[tool],
                project,
                &d,
                &options(McpSignIn::Cli, &["SEKISHO_URL"]),
            );
            w.install(&[tool], project, &d, &options(McpSignIn::Tool, &[]));
            assert_eq!(
                w.entry(tool, project, "dev"),
                expected_tool(tool, project, "dev")
            );
            assert!(gemini_allowed(&w, project).is_null(), "{tool:?}");
            let report = w.install(
                &[tool],
                project,
                &d,
                &options(McpSignIn::Cli, &["SEKISHO_URL"]),
            );
            assert_eq!(
                w.entry(tool, project, "dev"),
                expected_cli(tool, project, "dev")
            );
            assert!(
                report.items.iter().all(|i| i.sign != Sign::Kept),
                "{tool:?}: {:?}",
                report.items
            );
        }
    }
}

#[test]
fn two_environments_two_endpoints_and_uninstalling_one_keeps_the_other() {
    for project in [true, false] {
        for tool in TOOLS {
            let w = World::new();
            let o = options(McpSignIn::Tool, &[]);
            w.install(&[tool], project, &served("dev"), &o);
            w.install(&[tool], project, &served("ops"), &o);
            assert_eq!(
                w.entry(tool, project, "dev"),
                expected_tool(tool, project, "dev")
            );
            assert_eq!(
                w.entry(tool, project, "ops"),
                expected_tool(tool, project, "ops")
            );
            install::uninstall(
                &w.scope(project),
                Some(&[EnvName::parse("dev").unwrap()]),
                Some(&[tool]),
                &Options::default(),
            )
            .unwrap();
            assert!(w.entry(tool, project, "dev").is_null(), "{tool:?}");
            assert_eq!(
                w.entry(tool, project, "ops"),
                expected_tool(tool, project, "ops")
            );
        }
    }
}

#[test]
fn nothing_to_serve_writes_no_endpoint_and_removes_an_old_one() {
    for tool in TOOLS {
        let w = World::new();
        let o = options(McpSignIn::Tool, &[]);
        w.install(&[tool], true, &delivery("dev", None), &o);
        assert!(w.entry(tool, true, "dev").is_null(), "{tool:?}");
        w.install(&[tool], true, &served("dev"), &o);
        assert!(!w.entry(tool, true, "dev").is_null(), "{tool:?}");
        // The last server went: the next install removes the endpoint.
        w.install(&[tool], true, &delivery("dev", None), &o);
        assert!(w.entry(tool, true, "dev").is_null(), "{tool:?}");
    }
}

/// A document from a server before Task 16 names one client for all.
#[test]
fn an_old_document_names_one_client() {
    let w = World::new();
    let d = delivery(
        "dev",
        Some(McpEndpoint {
            url: url("dev"),
            client_ids: BTreeMap::new(),
            client_id: Some("sekisho-old".into()),
        }),
    );
    w.install(&[Tool::GeminiCli], true, &d, &options(McpSignIn::Tool, &[]));
    assert_eq!(
        w.entry(Tool::GeminiCli, true, "dev")["oauth"]["clientId"],
        "sekisho-old"
    );
}

/// Claude Code and Copilot CLI in one project share `.mcp.json`: both
/// installs agree on its endpoint, so neither keeps the other's.
#[test]
fn claude_code_and_copilot_share_one_endpoint() {
    for sign_in in [McpSignIn::Tool, McpSignIn::Cli] {
        let w = World::new();
        let o = options(sign_in, &["SEKISHO_URL"]);
        let report = w.install(
            &[Tool::ClaudeCode, Tool::CopilotCli],
            true,
            &served("dev"),
            &o,
        );
        assert!(
            report.items.iter().all(|i| i.sign != Sign::Kept),
            "{:?}",
            report.items
        );
        let report = w.install(&[Tool::CopilotCli], true, &served("dev"), &o);
        assert!(
            report.items.iter().all(|i| i.sign != Sign::Kept),
            "{:?}",
            report.items
        );
        let expected = match sign_in {
            McpSignIn::Tool => expected_tool(Tool::ClaudeCode, true, "dev"),
            McpSignIn::Cli => expected_cli(Tool::ClaudeCode, true, "dev"),
        };
        assert_eq!(w.entry(Tool::ClaudeCode, true, "dev"), expected);
        // Claude Code still turns its own entry on.
        let settings = doc(&w.project.join(".claude/settings.local.json"));
        let on = settings["enabledMcpjsonServers"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let shared = doc(&w.project.join(".claude/settings.json"));
        let on_shared = shared["enabledMcpjsonServers"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert!(
            on.contains(&json!("sekisho-dev")) || on_shared.contains(&json!("sekisho-dev")),
            "{settings} {shared}"
        );
    }
}
