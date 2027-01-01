//! `sekisho connections` (D272), and what `use` and `status` say about
//! servers still to connect and how the tools sign in (D280), against
//! Sekisho's real server on a loopback port.

mod common;

use std::path::PathBuf;
use std::sync::Mutex;

use common::{Harness, server};
use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{
    CheckedEntry, ConfigField, ConfigTarget, EntrySpec, McpRuntime, McpServerSpec, SignIn,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_cli::adapters::Tool;
use sekisho_cli::commands::{
    ConnectionsAction, Context, StatusArgs, UseArgs, connections, keys_create, status,
    status_report, use_,
};
use sekisho_cli::config::{Dirs, ServerUrl, Vars};
use sekisho_cli::credentials::{MemoryStore, Store, Tokens};
use sekisho_cli::output::Exit;
use sekisho_core::audit::AuditContext;
use sekisho_core::names::EnvName;
use sekisho_core::secret::Secret;
use sekisho_store::{
    ConnectionKey, EnvironmentSpec, NewConnection, NewSource, SyncFound, SyncOutcome, SyncRecord,
};
use sekisho_testkit::people::{person, session_token};
use serde_json::{Value, json};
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
            folder: self.tmp.path().join("project"),
            home: self.tmp.path().join("home"),
            sekisho: "sekisho".into(),
            now: OffsetDateTime::now_utc(),
        }
    }
}

async fn machine(h: &Harness, user: Uuid) -> Machine {
    let (access, _) = session_token(&h.store, &h.sb, &h.base, user).await;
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
    std::fs::create_dir_all(tmp.path().join("project")).unwrap();
    let config = tmp.path().join("config");
    let pairs = [
        ("SEKISHO_URL", h.base.clone()),
        ("SEKISHO_CONFIG_DIR", config.to_string_lossy().into_owned()),
    ];
    let refs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    Machine {
        store,
        tmp,
        vars: Vars::from_pairs(&refs),
    }
}

fn remote(name: &str, sign_in: SignIn, config: Vec<ConfigField>) -> CheckedEntry {
    CheckedEntry {
        kind: EntryKind::McpServer,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::McpServer(McpServerSpec {
            description: format!("The {name} server."),
            runtime: McpRuntime::Remote {
                url: format!("https://{name}.example.com/mcp"),
            },
            config,
            tool_preview: Vec::new(),
            unsupported_tools: Vec::new(),
            static_oauth: false,
            oauth_scopes: None,
            sign_in,
            instructions: Default::default(),
        }),
        files: Vec::new(),
    }
}

/// `dev`, for `eng`, with `oauth` (OAuth) and `keyed` (a personal header).
async fn world(h: &Harness, actor: Uuid) {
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
            actor,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let key = ConfigField {
        key: "X-API-KEY".into(),
        name: "API key".into(),
        description: "Your key.".into(),
        required: true,
        sensitive: true,
        value: None,
        target: ConfigTarget::Header,
        prefix: None,
    };
    let entries = vec![
        remote("oauth", SignIn::Oauth, Vec::new()),
        remote("keyed", SignIn::Auto, vec![key]),
    ];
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
    let mut spec = EnvironmentSpec::new(EnvName::parse("dev").unwrap());
    spec.access_groups = vec!["github/eng".into()];
    spec.mcp_servers = ["oauth", "keyed"]
        .map(|name| McpServerUse {
            server: EntryRef::parse(name).unwrap(),
            tools: None,
            scopes: None,
        })
        .into();
    spec.owner = Some(actor);
    h.store
        .upsert_environment(spec, actor, &AuditContext::system())
        .await
        .unwrap();
}

/// Connects `keyed` for `user` as Sekisho's own form would.
async fn connect_keyed(h: &Harness, user: Uuid) {
    let env = h
        .store
        .get_environment(&EnvName::parse("dev").unwrap())
        .await
        .unwrap();
    let server = h
        .store
        .env_servers(&[env.id])
        .await
        .unwrap()
        .remove(&env.id)
        .unwrap()
        .unwrap()
        .into_iter()
        .find(|s| s.target == "keyed")
        .unwrap();
    let k = ConnectionKey {
        user,
        entry: server.entry_id,
        url: server.url,
        cap: server.cap,
    };
    let generation = h.store.connection_generation(&k).await.unwrap();
    h.store
        .save_connection(
            &h.sb,
            &k,
            NewConnection {
                access: Secret::new("a-personal-value-0123"),
                refresh: None,
                expires_at: None,
                scopes: Vec::new(),
                issued_by: None,
            },
            generation,
            &AuditContext::system(),
        )
        .await
        .unwrap();
}

async fn setup() -> (Harness, Uuid, Machine) {
    let h = server().await;
    let ada = person(&h.store, "ada@example.com", &["eng"]).await;
    world(&h, ada).await;
    let m = machine(&h, ada).await;
    (h, ada, m)
}

fn list(env: Option<&str>, json: bool) -> ConnectionsAction {
    ConnectionsAction::List {
        env: env.map(str::to_owned),
        json,
    }
}

fn never(_: &str) -> bool {
    panic!("no browser here")
}

#[tokio::test]
async fn list_connect_and_disconnect() {
    let (h, ada, m) = setup().await;
    let ctx = m.context();

    let rows: Value =
        serde_json::from_str(&connections(&ctx, &list(None, true), &never).await.unwrap()).unwrap();
    assert_eq!(
        rows,
        json!([
            {"environment": "dev", "server": "keyed", "source": "tools",
             "url": "https://keyed.example.com/mcp", "state": "not_connected", "scopes": []},
            {"environment": "dev", "server": "oauth", "source": "tools",
             "url": "https://oauth.example.com/mcp", "state": "not_connected", "scopes": []},
        ])
    );
    let text = connections(&ctx, &list(Some("dev"), false), &never)
        .await
        .unwrap();
    assert!(
        text.contains("Connect oauth in dev: `sekisho connections connect dev oauth`"),
        "{text}"
    );

    // Without a browser, the link alone; with one, it is opened too.
    let connect = |no_browser| ConnectionsAction::Connect {
        env: "dev".into(),
        server: "oauth".into(),
        no_browser,
    };
    let link = connections(&ctx, &connect(true), &never).await.unwrap();
    assert!(
        link.trim().starts_with(&format!("{}/connect/", h.base)),
        "{link}"
    );
    let opened = Mutex::new(Vec::new());
    let open = |url: &str| {
        opened.lock().unwrap().push(url.to_owned());
        true
    };
    let link = connections(&ctx, &connect(false), &open).await.unwrap();
    assert_eq!(*opened.lock().unwrap(), vec![link.trim().to_owned()]);

    // A server it doesn't have, and an environment the person can't use.
    let unknown = connections(
        &ctx,
        &ConnectionsAction::Connect {
            env: "dev".into(),
            server: "nope".into(),
            no_browser: true,
        },
        &never,
    )
    .await
    .unwrap_err();
    assert_eq!(unknown.exit, Exit::Refused);
    assert!(unknown.message.contains("\"nope\""), "{}", unknown.message);
    let elsewhere = connections(&ctx, &list(Some("other"), false), &never)
        .await
        .unwrap_err();
    assert!(elsewhere.message.contains("other"), "{}", elsewhere.message);

    // Connected, then disconnected; nothing of the value reaches the CLI.
    connect_keyed(&h, ada).await;
    let rows = connections(&ctx, &list(Some("dev"), true), &never)
        .await
        .unwrap();
    assert!(!rows.contains("a-personal-value"), "{rows}");
    let rows: Value = serde_json::from_str(&rows).unwrap();
    assert_eq!(rows[0]["state"], "connected");
    let disconnect = ConnectionsAction::Disconnect {
        env: "dev".into(),
        server: "keyed".into(),
    };
    let done = connections(&ctx, &disconnect, &never).await.unwrap();
    assert!(done.starts_with("Disconnected \"keyed\" in dev."), "{done}");
    let again = connections(&ctx, &disconnect, &never).await.unwrap_err();
    assert!(
        again.message.contains("isn't connected"),
        "{}",
        again.message
    );
}

#[tokio::test]
async fn use_and_status_name_the_servers_to_connect() {
    let (h, ada, m) = setup().await;
    connect_keyed(&h, ada).await;
    let ctx = m.context();
    let args = UseArgs {
        env: "dev".into(),
        targets: vec![Tool::ClaudeCode],
        ..UseArgs::default()
    };
    let out = use_(&ctx, &args, &|_| false).await.unwrap();
    assert!(
        out.contains(
            "Tools sign in to dev's MCP endpoint with their own browser sign-in, \
             since this isn't an SSH session."
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "MCP server \"oauth\" in dev isn't connected: run \
             `sekisho connections connect dev oauth`."
        ),
        "{out}"
    );
    assert!(!out.contains("\"keyed\""), "{out}");

    let report = status_report(&ctx, &StatusArgs::default()).await.unwrap();
    let env = &report.environments[0];
    assert_eq!(env.unconnected.len(), 1);
    assert_eq!(env.unconnected[0].server, "oauth");
    let text = status(&ctx, &StatusArgs::default()).await.unwrap();
    assert!(
        text.contains("MCP server \"oauth\" in dev isn't connected"),
        "{text}"
    );
    assert!(text.contains("Tools sign in to its MCP endpoint"), "{text}");
}

/// The project folder's Claude Code entry for the endpoint.
fn endpoint_entry(m: &Machine) -> Value {
    let path: PathBuf = m.tmp.path().join("project").join(".mcp.json");
    let doc: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    doc["mcpServers"]["sekisho-dev"].clone()
}

/// Over SSH `use` picks the bridge and keeps it at the desk, until
/// `--mcp-sign-in` changes it.
#[tokio::test]
async fn the_choice_is_kept_until_the_flag_changes_it() {
    let (_h, _ada, mut m) = setup().await;
    let args = UseArgs {
        env: "dev".into(),
        targets: vec![Tool::ClaudeCode],
        ..UseArgs::default()
    };
    let desk = m.vars.clone();
    let mut pairs: Vec<(String, String)> = Vec::new();
    for name in ["SEKISHO_URL", "SEKISHO_CONFIG_DIR"] {
        pairs.push((name.into(), desk.get(name).unwrap().into()));
    }
    pairs.push(("SSH_CONNECTION".into(), "10.0.0.2 50000 10.0.0.1 22".into()));
    let refs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    m.vars = Vars::from_pairs(&refs);

    let out = use_(&m.context(), &args, &|_| false).await.unwrap();
    assert!(
        out.contains("through `sekisho mcp`, since this is an SSH session"),
        "{out}"
    );
    // `.mcp.json` is Copilot CLI's too: no `--tool`, and the variables set
    // now, by name.
    assert_eq!(
        endpoint_entry(&m),
        json!({
            "command": "sekisho",
            "args": ["mcp", "dev"],
            "env": {
                "SEKISHO_URL": "${SEKISHO_URL}",
                "SEKISHO_CONFIG_DIR": "${SEKISHO_CONFIG_DIR}",
            },
        })
    );

    m.vars = desk;
    let out = use_(&m.context(), &args, &|_| false).await.unwrap();
    assert!(out.contains("since this is an SSH session"), "kept: {out}");
    assert_eq!(endpoint_entry(&m)["command"], "sekisho");

    let tool = UseArgs {
        mcp_sign_in: Some(sekisho_cli::mcp_sign_in::McpSignInFlag::Tool),
        ..args.clone()
    };
    let out = use_(&m.context(), &tool, &|_| false).await.unwrap();
    assert!(out.contains("as --mcp-sign-in chose"), "{out}");
    let entry = endpoint_entry(&m);
    assert_eq!(entry["type"], "http");
    assert!(entry.get("command").is_none(), "{entry}");
}

/// Every file under `dir`, as text.
fn every_file(dir: &std::path::Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(read) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in read {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(every_file(&path));
        } else {
            out.push((
                path.display().to_string(),
                String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned(),
            ));
        }
    }
    out
}

/// In CI, with `SEKISHO_KEY`: every tool gets the bridge in both scopes,
/// nothing is said about connections, the choice isn't kept, and no
/// file, lock or output holds the key (D276, D280).
#[tokio::test]
async fn with_a_key_every_tool_gets_the_bridge_and_nothing_holds_the_key() {
    let (h, _ada, m) = setup().await;
    let key = keys_create(&m.context(), "dev", "ci", Some("30d"), false)
        .await
        .unwrap()
        .trim_end()
        .to_owned();
    let mut ci = machine(&h, _ada).await;
    let desk = ci.vars.clone();
    let mut pairs: Vec<(String, String)> = ["SEKISHO_URL", "SEKISHO_CONFIG_DIR"]
        .into_iter()
        .map(|n| (n.to_owned(), ci.vars.get(n).unwrap().to_owned()))
        .collect();
    pairs.push(("SEKISHO_KEY".into(), key.clone()));
    let refs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    ci.vars = Vars::from_pairs(&refs);
    let every = vec![
        Tool::ClaudeCode,
        Tool::Codex,
        Tool::GeminiCli,
        Tool::QwenCode,
        Tool::OpenCode,
        Tool::KiloCli,
        Tool::CopilotCli,
        Tool::Pi,
    ];
    let mut printed = String::new();
    for global in [false, true] {
        let args = UseArgs {
            env: "dev".into(),
            targets: every.clone(),
            global,
            ..UseArgs::default()
        };
        let out = use_(&ci.context(), &args, &|_| false).await.unwrap();
        assert!(
            out.contains("through `sekisho mcp`, since SEKISHO_KEY is set"),
            "{out}"
        );
        assert!(!out.contains("isn't connected"), "{out}");
        printed.push_str(&out);
    }
    assert!(!printed.contains(&key), "the output holds the key");
    let files = every_file(ci.tmp.path());
    assert!(files.len() > 8, "{files:?}");
    for (path, text) in &files {
        assert!(!text.contains(&key), "{path} holds the environment key");
    }
    // Copilot CLI's entry names SEKISHO_KEY, by name only.
    let copilot: Value = serde_json::from_slice(
        &std::fs::read(ci.tmp.path().join("home/.copilot/mcp-config.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        copilot["mcpServers"]["sekisho-dev"]["env"]["SEKISHO_KEY"],
        "${SEKISHO_KEY}"
    );
    // A key's choice isn't kept: at the desk, `auto` decides again.
    ci.vars = desk;
    let args = UseArgs {
        env: "dev".into(),
        targets: vec![Tool::ClaudeCode],
        ..UseArgs::default()
    };
    let out = use_(&ci.context(), &args, &|_| false).await.unwrap();
    assert!(out.contains("since this isn't an SSH session"), "{out}");
}
