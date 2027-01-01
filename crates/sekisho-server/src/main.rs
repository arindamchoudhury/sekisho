//! The `sekisho` binary.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::Context;
use axum::serve::ListenerExt;
use clap::{Parser, Subcommand};
use sekisho_auth::dex::{DexClient, DexConfig};
use sekisho_cli::commands::{self, KeyAction, run_here};
use sekisho_core::keys::hash_secret;
use sekisho_gateway::agent::{AgentConfig, Url, run_agent};
use sekisho_hooks::a2a::CallerSigner;
use sekisho_hooks::authz::{self, A2aAuthz, HooksState, McpAuthz};
use sekisho_hooks::cache::AuthCache;
use sekisho_hooks::drain::Drain;
use sekisho_hooks::extproc::StreamGuard;
use sekisho_hooks::mcp_guard::McpGuard;
use sekisho_hooks::ratelimit::{Charger, TALLY_WAIT};
use sekisho_hooks::tally::Tallies;
use sekisho_outbound::install_crypto;
use sekisho_proto::ext_proc::external_processor_server::ExternalProcessorServer;
use sekisho_proto::ratelimit::rate_limit_service_server::RateLimitServiceServer;
use sekisho_server::app::{
    AppState, IDP_SWEEP_EVERY, KEY_ROTATION_CHECK, KEY_USES_EVERY, LOG_LEVEL_EVERY,
    LOST_ACCESS_EVERY, MCP_UPKEEP_EVERY, PARTITION_UPKEEP_EVERY, RETENTION_EVERY,
    SESSION_END_EVERY, WEBHOOKS_EVERY, register_with_dex, service, start_key_uses, start_log_level,
    start_lost_access, start_mcp_upkeep, start_partition_upkeep, start_publisher, start_retention,
    start_session_ends, start_sign_in_upkeep, start_tool_probes, start_webhook_delivery,
};
use sekisho_server::catalog::sync::start_scheduler;
use sekisho_server::config::ServerConfig;
use sekisho_server::log::{self, LogHandle};
use sekisho_store::audit::{AuditWriter, QUEUE_CAPACITY};
use sekisho_store::{Store, StoreOptions};
use time::OffsetDateTime;
use tokio::net::TcpStream;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::TcpListenerStream;

#[derive(Parser)]
#[command(name = "sekisho", version, about = "Control plane for coding agents")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the admin API and agentgateway's hooks, and publish its configuration.
    Serve,
    /// Apply database migrations (needs SEKISHO_DATABASE_URL).
    Migrate,
    /// Print a one-time setup link that makes a local admin, for an operator
    /// who has lost every admin (needs SEKISHO_DATABASE_URL and
    /// SEKISHO_PUBLIC_URL; asks nothing of Dex).
    AdminLink {
        /// The local account's email; the account is made if there is none.
        #[arg(long)]
        email: String,
    },
    /// Run next to agentgateway and keep its config file current (needs
    /// SEKISHO_GATEWAY_TOKEN).
    GatewayAgent {
        /// Sekisho's admin listener, such as http://sekisho:8080/.
        #[arg(long)]
        server: Url,
        /// The file agentgateway reads its config from.
        #[arg(long)]
        config_path: PathBuf,
    },
    /// Sign in to a Sekisho server from this machine; the tokens go to the
    /// OS keyring.
    Login {
        /// Sekisho's URL, such as https://sekisho.example.com (default: the
        /// server already set, or SEKISHO_URL).
        server: Option<String>,
        /// Sign in with a code typed into a browser anywhere, for a machine
        /// without one.
        #[arg(long)]
        device: bool,
        /// Print the sign-in link without opening a browser.
        #[arg(long, conflicts_with = "device")]
        no_browser: bool,
    },
    /// End this machine's session and forget its tokens.
    Logout,
    /// Print a fresh token on stdout, for coding tools' credential helpers.
    /// With `--as`, print a token for working as an agent instead: for the
    /// agents you hold Run on, for up to an hour, never past your session.
    Token {
        /// The agent to act as.
        #[arg(long = "as", value_name = "AGENT")]
        as_agent: Option<String>,
        /// The environment (default: the one installed here).
        #[arg(long, requires = "as_agent")]
        env: Option<String>,
    },
    /// Run the local bridge to an environment's MCP endpoint, which coding
    /// tools start as an MCP server over SSH and in CI (MCP on stdin and
    /// stdout; logs on stderr, more with SEKISHO_MCP_LOG=debug).
    Mcp {
        /// The environment.
        env: String,
        /// The coding tool that starts it, named to the gateway.
        #[arg(long, value_parser = parse_tool)]
        tool: Option<sekisho_cli::adapters::Tool>,
    },
    /// The environments you may use.
    Env {
        #[command(subcommand)]
        command: EnvCommand,
    },
    /// Your environment keys, for CI and machines that can't sign in.
    Keys {
        #[command(subcommand)]
        command: KeysCommand,
    },
    /// The agents you hold a level on, and the keys of those you Run.
    Agents {
        #[command(subcommand)]
        command: AgentsCommand,
    },
    /// The audit records: all of them for an admin or an auditor, and for
    /// anyone else their own.
    Audit {
        #[command(subcommand)]
        command: AuditCommand,
    },
    /// Requests for tools of servers and A2A agents that agents may not call
    /// until the entry's owner (or an admin) approves them.
    Grants {
        #[command(subcommand)]
        command: GrantsCommand,
    },
    /// Your accounts at environments' remote MCP servers: list them,
    /// connect one in your browser, or disconnect one.
    Connections {
        #[command(subcommand)]
        command: Option<ConnectionsCommand>,
    },
    /// Install an environment into this folder's coding tools (or, with
    /// --global, your own), beside any already there.
    Use {
        /// The environment.
        env: String,
        #[command(flatten)]
        place: Place,
        /// Make it the one these tools take their models from.
        #[arg(long)]
        models: bool,
        /// How the tools sign in to the environment's MCP endpoint: auto
        /// (the bridge over SSH or with SEKISHO_KEY, else each tool's own
        /// sign-in), tool or cli. The choice is kept for later installs.
        #[arg(long, value_name = "auto|tool|cli", value_parser = parse_mcp_sign_in)]
        mcp_sign_in: Option<sekisho_cli::mcp_sign_in::McpSignInFlag>,
    },
    /// Remove environments from this folder (or, with --global, your own);
    /// every one when none is named.
    Uninstall {
        /// The environments.
        envs: Vec<String>,
        #[command(flatten)]
        place: Place,
    },
    /// Check a catalog source or Git mode's environment files as a sync
    /// would, offline; exits 3 when anything is refused.
    Check {
        /// The repository, or the source's folder (default: this folder).
        #[arg(default_value = ".")]
        path: PathBuf,
        /// What it holds: catalog, skills, plugins, prompts, instructions or
        /// environments.
        #[arg(long, default_value = "catalog", value_parser = parse_kind)]
        kind: sekisho_catalog::names::SourceKind,
        /// The source's folder inside the repository.
        #[arg(long)]
        folder: Option<String>,
        /// Also ask the server whether each reference names one entry.
        #[arg(long)]
        server: bool,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// What is installed here (or, with --global, in your own config), and
    /// how it stands against the server and the files on disk.
    Status {
        /// Your own config, for every folder, instead of this folder's.
        #[arg(long)]
        global: bool,
        /// The project folder (default: the current one).
        #[arg(long, conflicts_with = "global")]
        dir: Option<PathBuf>,
        /// Ask the server nothing: only what is on this machine.
        #[arg(long)]
        offline: bool,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Start a coding tool that takes its key from Sekisho through a proxy
    /// on this computer, such as gemini-cli or qwen-code.
    Run {
        /// Work as this agent (you need Run on it), named before the tool: its token, never printed,
        /// stands in for yours, and its rules apply.
        #[arg(long = "as", value_name = "AGENT")]
        as_agent: Option<String>,
        /// With `--as`: the environment (default: the tool's model environment).
        #[arg(long, requires = "as_agent")]
        env: Option<String>,
        /// The tool.
        #[arg(value_parser = parse_tool)]
        tool: sekisho_cli::adapters::Tool,
        /// Passed to the tool; put them after `--`.
        #[arg(last = true)]
        args: Vec<String>,
    },
}

/// Where `use` and `uninstall` act, and how.
#[derive(clap::Args)]
struct Place {
    /// The tools, such as claude-code (default: those found here).
    #[arg(long = "target", value_delimiter = ',', value_parser = parse_tool)]
    targets: Vec<sekisho_cli::adapters::Tool>,
    /// Your own config, for every folder, instead of this folder's.
    #[arg(long)]
    global: bool,
    /// The project folder (default: the current one).
    #[arg(long, conflicts_with = "global")]
    dir: Option<PathBuf>,
    /// Show the changes, and each update's diff, without writing.
    #[arg(long)]
    dry_run: bool,
    /// Overwrite your own files and settings in the way without asking.
    #[arg(long)]
    yes: bool,
    /// Replace or remove files and settings edited since Sekisho wrote them.
    #[arg(long)]
    force: bool,
}

fn parse_mcp_sign_in(s: &str) -> Result<sekisho_cli::mcp_sign_in::McpSignInFlag, String> {
    sekisho_cli::mcp_sign_in::McpSignInFlag::parse(s)
        .ok_or_else(|| "use auto, tool or cli".to_owned())
}

fn parse_kind(s: &str) -> Result<sekisho_catalog::names::SourceKind, String> {
    sekisho_catalog::names::SourceKind::ALL
        .into_iter()
        .find(|k| k.as_str() == s)
        .ok_or_else(|| {
            let kinds: Vec<&str> = sekisho_catalog::names::SourceKind::ALL
                .iter()
                .map(|k| k.as_str())
                .collect();
            format!("takes {}", kinds.join(", "))
        })
}

fn parse_tool(s: &str) -> Result<sekisho_cli::adapters::Tool, String> {
    sekisho_cli::adapters::Tool::parse(s).ok_or_else(|| {
        let all: Vec<&str> = sekisho_cli::adapters::Tool::ALL
            .iter()
            .map(|t| t.as_str())
            .collect();
        format!("{s} isn't a coding tool Sekisho knows: {}", all.join(", "))
    })
}

/// Asks on the terminal whether to overwrite the person's own files; never
/// without one, which `use` reports as refused (exit 3).
fn ask_terminal(items: &[String]) -> bool {
    let mut shown = "These are yours, and would be overwritten:\n".to_owned();
    for item in items {
        shown.push_str(&format!("  {item}\n"));
    }
    yes_on_terminal(&shown, "Overwrite them?")
}

/// Shows `shown` on the terminal and asks `question`; no without a terminal.
fn yes_on_terminal(shown: &str, question: &str) -> bool {
    use std::io::{BufRead, IsTerminal, Write};
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return false;
    }
    let mut err = std::io::stderr().lock();
    let _ = write!(err, "{shown}{question} [y/N] ");
    let _ = err.flush();
    let mut answer = String::new();
    if std::io::stdin().lock().read_line(&mut answer).is_err() {
        return false;
    }
    matches!(answer.trim(), "y" | "Y" | "yes" | "Yes")
}

#[derive(Subcommand)]
enum EnvCommand {
    /// List them; `*` marks those installed in this folder.
    List {
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum ConnectionsCommand {
    /// Each server that signs you in, in every environment you may use or
    /// in one, and whether you are connected (the default).
    List {
        /// Only this environment's.
        env: Option<String>,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Get a one-time link that connects your account at a server, and open
    /// it in your browser.
    Connect {
        /// The environment.
        env: String,
        /// The server's name on the environment's MCP endpoint.
        server: String,
        /// Print the link without opening a browser.
        #[arg(long)]
        no_browser: bool,
    },
    /// Remove your connection to a server and ask it to revoke access.
    Disconnect {
        /// The environment.
        env: String,
        /// The server's name on the environment's MCP endpoint.
        server: String,
    },
}

/// What a new key may reach beyond its environment: left out, nothing is
/// limited.
#[derive(clap::Args, Clone, Default)]
struct LimitArgs {
    /// Only these of the environment's models, by name, comma-separated;
    /// `none` alone for no model.
    #[arg(long, value_delimiter = ',')]
    models: Option<Vec<String>>,
    /// Only these MCP servers and A2A agents, as `mcp-servers/<source>/<name>`
    /// or `a2a-agents/<source>/<name>`, comma-separated; `none` alone for no
    /// server or agent.
    #[arg(long, value_delimiter = ',')]
    servers: Option<Vec<String>>,
    /// Only these tools of one MCP server: `mcp-servers/<source>/<name>=read,list`.
    /// Repeat the flag for another server.
    #[arg(long = "tools")]
    tools: Vec<String>,
}

impl From<LimitArgs> for commands::LimitFlags {
    fn from(a: LimitArgs) -> Self {
        commands::LimitFlags {
            models: a.models,
            servers: a.servers,
            tools: a.tools,
        }
    }
}

#[derive(Subcommand)]
enum AuditCommand {
    /// Save the records of a time as a file, whole or not at all, and print
    /// its path, size and SHA-256.
    Export {
        /// What happened, or the calls of models, MCP servers and agents.
        #[arg(value_name = "RECORDS", value_parser = ["events", "calls"])]
        records: String,
        /// The first time, as RFC 3339: 2026-12-01T00:00:00Z. Records are
        /// taken by when they were written.
        #[arg(long)]
        from: String,
        /// The time after the last, at most 31 days later.
        #[arg(long)]
        to: String,
        #[arg(long, default_value = "ndjson", value_parser = ["ndjson", "csv"])]
        format: String,
        /// The file; one that is there is replaced once the export is whole.
        #[arg(short, long = "output", value_name = "FILE")]
        out: PathBuf,
    },
}

#[derive(Subcommand)]
enum KeysCommand {
    /// List your keys (never their tokens).
    List {
        /// Only this environment's.
        #[arg(long)]
        env: Option<String>,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Make a key and print its token, this once.
    Create {
        /// The environment it is for.
        env: String,
        /// Its name, unique among your keys in the environment.
        #[arg(long)]
        name: String,
        /// When it stops working: days (30d), a date (2027-03-01) or an RFC
        /// 3339 time. Needed unless an admin lets keys last for ever.
        #[arg(long)]
        expires: Option<String>,
        /// Let the key use the accounts you connected. Anyone holding it
        /// then acts as you on those servers. Can't be changed later.
        #[arg(long)]
        personal_connections: bool,
        #[command(flatten)]
        limits: LimitArgs,
    },
    /// Pause a key until you resume it.
    Suspend(KeyTarget),
    /// Let a suspended key work again.
    Resume(KeyTarget),
    /// End a key for good.
    Revoke(KeyTarget),
}

#[derive(clap::Args)]
struct KeyTarget {
    /// The key's name or ID.
    key: String,
    /// The environment, when keys in several share the name.
    #[arg(long)]
    env: Option<String>,
}

#[derive(Subcommand)]
enum AgentsCommand {
    /// The agents you hold a level on, with your levels.
    List {
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// An agent's keys: for those who Run it.
    Keys {
        #[command(subcommand)]
        command: AgentKeysCommand,
    },
    /// The tools an agent may call beyond the read-only ones: for those who
    /// Manage it.
    Grants {
        #[command(subcommand)]
        command: AgentGrantsCommand,
    },
}

#[derive(Subcommand)]
enum AgentGrantsCommand {
    /// Ask for tools of one server for an agent (for an A2A agent, `*`).
    /// The entry's owner or an admin decides with `sekisho grants approve`.
    Request {
        /// The agent.
        agent: String,
        /// The entry: mcp-servers/<source>/<name> or a2a-agents/<source>/<name>.
        entry: String,
        /// The tools, as the server names them.
        #[arg(required = true)]
        tools: Vec<String>,
    },
    /// An agent's grants, in every state.
    List {
        /// The agent.
        agent: String,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Take a grant away, in any state. Those who Manage the agent, the
    /// entry's owner and admins may.
    Revoke {
        /// The agent.
        agent: String,
        /// The entry.
        entry: String,
        /// The tool (`*` for an A2A agent).
        tool: String,
    },
}

#[derive(Subcommand)]
enum GrantsCommand {
    /// The requests waiting for you, and the approvals that ended because the
    /// tool changed: on entries you own (all, for an admin).
    Pending {
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Let an agent call a tool. Shows the start of its description and
    /// asks; the approval covers its whole definition, title and schemas
    /// too. Without a terminal, give --digest. Nothing is approved
    /// if the tool has changed since, and if it changes later, it waits to
    /// be approved again. You can't approve a request you made, unless you
    /// are an admin.
    Approve {
        #[command(flatten)]
        target: GrantTarget,
        /// The DIGEST `grants pending` showed for the definition you
        /// read; approves it without asking.
        #[arg(long)]
        digest: Option<String>,
    },
    /// Refuse a request, or stop an approved grant working.
    Refuse(GrantTarget),
}

#[derive(clap::Args)]
struct GrantTarget {
    /// The agent.
    agent: String,
    /// The entry: mcp-servers/<source>/<name> or a2a-agents/<source>/<name>.
    entry: String,
    /// The tool (`*` for an A2A agent).
    tool: String,
}

#[derive(Subcommand)]
enum AgentKeysCommand {
    /// List an agent's keys (never their tokens).
    List {
        /// The agent.
        agent: String,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Make a key for an agent and print its token, this once. It works
    /// only while you may still Run the agent and use the environment.
    Create {
        /// The agent.
        agent: String,
        /// The environment it is for.
        env: String,
        /// Its name, unique among the environment's keys.
        #[arg(long)]
        name: String,
        /// When it stops working, within 90 days (the default): days (30d),
        /// a date (2027-03-01) or an RFC 3339 time.
        #[arg(long)]
        expires: Option<String>,
        #[command(flatten)]
        limits: LimitArgs,
    },
    /// Make a new key in the place of one, print its token this once, and
    /// let the old one work for up to 24 more hours.
    Rotate {
        /// The agent.
        agent: String,
        /// The key's name or ID.
        key: String,
        /// The new key's name.
        #[arg(long)]
        name: String,
        /// The environment, when its keys in several share the name.
        #[arg(long)]
        env: Option<String>,
        /// When the new key stops working, within 90 days (the default).
        #[arg(long)]
        expires: Option<String>,
    },
    /// Pause a key until you resume it.
    Suspend(AgentKeyTarget),
    /// Let a suspended key work again.
    Resume(AgentKeyTarget),
    /// End a key for good.
    Revoke(AgentKeyTarget),
}

#[derive(clap::Args)]
struct AgentKeyTarget {
    /// The agent.
    agent: String,
    /// The key's name or ID.
    key: String,
    /// The environment, when keys in several share the name.
    #[arg(long)]
    env: Option<String>,
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    // The developer commands: no log lines, since stdout carries only
    // results (`sekisho token` prints the token alone).
    let result = match cli.command {
        Command::Login {
            server,
            device,
            no_browser,
        } => sekisho_cli::commands::login(server, device, no_browser).await,
        Command::Logout => sekisho_cli::commands::logout().await,
        Command::Token {
            as_agent: None,
            env: _,
        } => sekisho_cli::commands::token().await,
        Command::Token {
            as_agent: Some(agent),
            env,
        } => {
            let act = commands::ActAs { agent, env };
            run_here(async |ctx| commands::token_as(ctx, &act).await).await
        }
        // Exits at once: stdin may still be read on a thread of its own.
        Command::Mcp { env, tool } => {
            let result = commands::mcp(&env, tool).await;
            let code = result.as_ref().err().map_or(0, |e| e.exit.code());
            let _ = sekisho_cli::output::finish(result);
            std::process::exit(i32::from(code));
        }
        Command::Env {
            command: EnvCommand::List { json },
        } => run_here(async |ctx| commands::env_list(ctx, json).await).await,
        Command::Keys { command } => keys(command).await,
        Command::Audit {
            command:
                AuditCommand::Export {
                    records,
                    from,
                    to,
                    format,
                    out,
                },
        } => {
            let args = commands::AuditExportArgs {
                records,
                from,
                to,
                format,
                out,
            };
            run_here(async |ctx| commands::audit_export(ctx, &args).await).await
        }
        Command::Agents { command } => agents(command).await,
        Command::Grants { command } => grants(command).await,
        Command::Connections { command } => {
            let action = match command.unwrap_or(ConnectionsCommand::List {
                env: None,
                json: false,
            }) {
                ConnectionsCommand::List { env, json } => {
                    commands::ConnectionsAction::List { env, json }
                }
                ConnectionsCommand::Connect {
                    env,
                    server,
                    no_browser,
                } => commands::ConnectionsAction::Connect {
                    env,
                    server,
                    no_browser,
                },
                ConnectionsCommand::Disconnect { env, server } => {
                    commands::ConnectionsAction::Disconnect { env, server }
                }
            };
            run_here(async |ctx| {
                commands::connections(ctx, &action, &commands::open_in_browser).await
            })
            .await
        }
        Command::Use {
            env,
            place,
            models,
            mcp_sign_in,
        } => {
            let args = commands::UseArgs {
                env,
                targets: place.targets,
                models,
                mcp_sign_in,
                global: place.global,
                dir: place.dir,
                dry_run: place.dry_run,
                yes: place.yes,
                force: place.force,
            };
            run_here(async |ctx| commands::use_(ctx, &args, &ask_terminal).await).await
        }
        Command::Uninstall { envs, place } => {
            let args = commands::UninstallArgs {
                envs,
                targets: place.targets,
                global: place.global,
                dir: place.dir,
                dry_run: place.dry_run,
                yes: place.yes,
                force: place.force,
            };
            run_here(async |ctx| commands::uninstall(ctx, &args).await).await
        }
        Command::Check {
            path,
            kind,
            folder,
            server,
            json,
        } => {
            let args = commands::CheckArgs {
                path,
                kind,
                folder,
                server,
                json,
            };
            run_here(async |ctx| {
                let out = commands::check(ctx, &args).await?;
                if !out.failed {
                    return Ok(out.text);
                }
                // The report goes to stdout, then exit 3.
                print!("{}", out.text);
                Err(sekisho_cli::output::CliError::new(
                    sekisho_cli::output::Exit::Refused,
                    "the check refused something; see above",
                ))
            })
            .await
        }
        Command::Status {
            global,
            dir,
            offline,
            json,
        } => {
            let args = commands::StatusArgs {
                global,
                dir,
                offline,
                json,
            };
            run_here(async |ctx| commands::status(ctx, &args).await).await
        }
        // The tool's own exit code, which can be any i32 on Windows.
        Command::Run {
            as_agent,
            env,
            tool,
            args,
        } => {
            let act = as_agent.map(|agent| commands::ActAs { agent, env });
            match commands::run_tool(tool, &args, act.as_ref()).await {
                Ok(code) => std::process::exit(code),
                Err(e) => Err(e),
            }
        }
        service => return run_service(service).await,
    };
    sekisho_cli::output::finish(result)
}

async fn keys(command: KeysCommand) -> Result<(), sekisho_cli::output::CliError> {
    let act = |action: KeyAction, target: KeyTarget| {
        run_here(async move |ctx| {
            commands::keys_act(ctx, action, &target.key, target.env.as_deref()).await
        })
    };
    match command {
        KeysCommand::List { env, json } => {
            run_here(async |ctx| commands::keys_list(ctx, env.as_deref(), json).await).await
        }
        KeysCommand::Create {
            env,
            name,
            expires,
            personal_connections,
            limits,
        } => {
            let limits = limits.into();
            run_here(async |ctx| {
                let expires = expires.as_deref();
                commands::keys_create_with(ctx, &env, &name, expires, personal_connections, &limits)
                    .await
            })
            .await
        }
        KeysCommand::Suspend(target) => act(KeyAction::Suspend, target).await,
        KeysCommand::Resume(target) => act(KeyAction::Resume, target).await,
        KeysCommand::Revoke(target) => act(KeyAction::Revoke, target).await,
    }
}

async fn grants(command: GrantsCommand) -> Result<(), sekisho_cli::output::CliError> {
    match command {
        GrantsCommand::Pending { json } => {
            run_here(async |ctx| commands::grants_pending(ctx, json).await).await
        }
        GrantsCommand::Approve { target, digest } => {
            run_here(async |ctx| {
                commands::grants_approve(
                    ctx,
                    &target.agent,
                    &target.entry,
                    &target.tool,
                    digest.as_deref(),
                    async |shown: &str| yes_on_terminal(shown, "ABOUT is the start of its description. This covers its whole definition, title and schemas too.\nApprove it?"),
                )
                .await
            })
            .await
        }
        GrantsCommand::Refuse(target) => {
            run_here(async |ctx| {
                commands::grants_refuse(ctx, &target.agent, &target.entry, &target.tool).await
            })
            .await
        }
    }
}

async fn agents(command: AgentsCommand) -> Result<(), sekisho_cli::output::CliError> {
    let act = |action: KeyAction, target: AgentKeyTarget| {
        run_here(async move |ctx| {
            commands::agent_keys_act(
                ctx,
                action,
                &target.agent,
                &target.key,
                target.env.as_deref(),
            )
            .await
        })
    };
    match command {
        AgentsCommand::List { json } => {
            run_here(async |ctx| commands::agents_list(ctx, json).await).await
        }
        AgentsCommand::Grants { command } => match command {
            AgentGrantsCommand::Request {
                agent,
                entry,
                tools,
            } => {
                run_here(async |ctx| {
                    commands::agent_grants_request(ctx, &agent, &entry, &tools).await
                })
                .await
            }
            AgentGrantsCommand::List { agent, json } => {
                run_here(async |ctx| commands::agent_grants_list(ctx, &agent, json).await).await
            }
            AgentGrantsCommand::Revoke { agent, entry, tool } => {
                run_here(async |ctx| {
                    commands::agent_grants_revoke(ctx, &agent, &entry, &tool).await
                })
                .await
            }
        },
        AgentsCommand::Keys { command } => match command {
            AgentKeysCommand::List { agent, json } => {
                run_here(async |ctx| commands::agent_keys_list(ctx, &agent, json).await).await
            }
            AgentKeysCommand::Create {
                agent,
                env,
                name,
                expires,
                limits,
            } => {
                let limits = limits.into();
                run_here(async |ctx| {
                    commands::agent_keys_create_with(
                        ctx,
                        &agent,
                        &env,
                        &name,
                        expires.as_deref(),
                        &limits,
                    )
                    .await
                })
                .await
            }
            AgentKeysCommand::Rotate {
                agent,
                key,
                name,
                env,
                expires,
            } => {
                run_here(async |ctx| {
                    commands::agent_keys_rotate(
                        ctx,
                        &agent,
                        &key,
                        &name,
                        env.as_deref(),
                        expires.as_deref(),
                    )
                    .await
                })
                .await
            }
            AgentKeysCommand::Suspend(target) => act(KeyAction::Suspend, target).await,
            AgentKeysCommand::Resume(target) => act(KeyAction::Resume, target).await,
            AgentKeysCommand::Revoke(target) => act(KeyAction::Revoke, target).await,
        },
    }
}

async fn run_service(command: Command) -> ExitCode {
    let level = std::env::var_os("SEKISHO_LOG").map(|value| value.to_string_lossy().into_owned());
    let log = match log::init(level.as_deref()) {
        Ok(log) => log,
        Err(error) => {
            // There is no log yet.
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    // rustls' crypto for what Sekisho fetches itself: ring, not aws-lc-rs
    // (D178).
    install_crypto();
    let result = match command {
        Command::Serve => serve(log).await,
        Command::Migrate => migrate().await,
        Command::AdminLink { email } => admin_link(&email).await,
        Command::GatewayAgent {
            server,
            config_path,
        } => gateway_agent(server, config_path).await,
        Command::Login { .. }
        | Command::Logout
        | Command::Token { .. }
        | Command::Mcp { .. }
        | Command::Env { .. }
        | Command::Keys { .. }
        | Command::Audit { .. }
        | Command::Agents { .. }
        | Command::Grants { .. }
        | Command::Connections { .. }
        | Command::Use { .. }
        | Command::Uninstall { .. }
        | Command::Status { .. }
        | Command::Check { .. }
        | Command::Run { .. } => unreachable!("run above"),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn serve(log: LogHandle) -> anyhow::Result<()> {
    let mut config = ServerConfig::from_env()?;
    let store = Store::connect(
        &config.database_url,
        StoreOptions {
            max_connections: config.database_max_connections,
        },
    )
    .await
    .context("connecting to SEKISHO_DATABASE_URL")?;
    start_log_level(store.clone(), log, LOG_LEVEL_EVERY);
    // An A2A agent at Sekisho's own address has no interface (D265).
    let store = store.with_own_addresses(sekisho_server::app::own_addresses(&config.settings));

    // The audit tables take no record without this month's partition: refuse
    // to start with the database's error rather than lose records later.
    store
        .ensure_partitions(OffsetDateTime::now_utc())
        .await
        .context("making the audit partitions")?;
    // Quarantines and liftings from before the audit recorded them, once per
    // install (D378).
    store
        .backfill_quarantines()
        .await
        .context("recording earlier quarantines in the audit")?;
    start_partition_upkeep(store.clone(), PARTITION_UPKEEP_EVERY);
    start_retention(store.clone(), RETENTION_EVERY);
    let (audit, audit_task) = AuditWriter::start(store.clone(), QUEUE_CAPACITY);

    // A key signs from the start, before any replica answers a sign-in.
    store
        .rotate_signing_key(
            &config.secret_box,
            OffsetDateTime::now_utc(),
            false,
            &sekisho_core::audit::AuditContext::system(),
        )
        .await
        .context("making the first signing key")?;
    // Session tokens name SEKISHO_PUBLIC_URL, without a trailing slash.
    let issuer = config
        .settings
        .public_url
        .as_str()
        .trim_end_matches('/')
        .to_owned();
    let gateway_secrets = store
        .gateway_secrets(&config.secret_box)
        .await
        .context("reading the gateway's secrets")?;
    config.settings.hooks.exchange_secret = gateway_secrets.exchange_secret.clone();
    let gateway_url = config.settings.gateway_url.as_str().trim_end_matches('/');
    let cache = AuthCache::load_with_admin_groups(
        &store,
        issuer.clone(),
        gateway_url.to_owned(),
        config.settings.admin_groups.clone(),
    )
    .await
    .context("loading keys for the hooks")?;
    cache.spawn_refresh(store.clone());
    let clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync> = Arc::new(OffsetDateTime::now_utc);
    let hooks = HooksState {
        cache: Arc::clone(&cache),
        store: store.clone(),
        clock: Arc::clone(&clock),
        mcp: McpAuthz {
            subject_key: gateway_secrets.subject_key.clone(),
            gateway_url: gateway_url.to_owned(),
        },
        a2a: A2aAuthz {
            signer: CallerSigner::new(config.secret_box.clone()),
        },
        audit: audit.clone(),
        trusted_proxies: config.settings.trusted_proxies.clone().into(),
    };
    // What each stream relayed, for the estimate when one ends early: the
    // stream hook tallies, the rate-limit service reads.
    let tallies = Tallies::new();
    // For telling other Sekishos that this one runs.
    let (replicas, replica) = (store.clone(), tallies.replica().to_owned());
    // Running streams and charges, which a stop waits for (D189).
    let drain = Drain::new();
    let charger = Charger::new(
        Arc::clone(&cache),
        store.clone(),
        Arc::clone(&clock),
        hash_secret(&config.settings.hooks.charge_secret),
        tallies,
        drain.clone(),
    );
    if config.settings.render.bare_route {
        tracing::warn!(
            "SEKISHO_E2E_BARE_ROUTE is on: /bare/openai serves a provider with no key or \
             budget checks; never use this outside the end-to-end tests"
        );
    }
    // Sekisho's client at Dex: its secret is made once and kept sealed, so
    // Dex's config file holds none.
    let dex = DexClient::new(DexConfig {
        issuer: config.dex.issuer.clone(),
        http_url: config.dex.http_url.clone(),
        grpc: config.dex.grpc.clone(),
        client_id: "sekisho".to_owned(),
        client_secret: store
            .dex_client_secret(&config.secret_box)
            .await
            .context("reading Sekisho's client secret at Dex")?,
        redirect_uri: Url::parse(&format!("{issuer}/oauth/callback"))
            .context("SEKISHO_PUBLIC_URL with /oauth/callback is not a URL")?,
    });
    let state = AppState::new(
        store.clone(),
        config.secret_box,
        config.settings,
        Arc::clone(&cache),
        Arc::new(dex),
        audit.clone(),
    );
    let used = Arc::clone(&cache);
    let guard = StreamGuard {
        cache,
        store,
        clock,
        charger: charger.clone(),
        mcp: McpGuard {
            subject_key: gateway_secrets.subject_key.clone(),
            refusals: Arc::new(state.auth().connections.clone()),
        },
        drain: drain.clone(),
        audit: audit.clone(),
    };
    start_publisher(&state)
        .await
        .context("starting the gateway config publisher")?;
    // Sign-ins answer 503 until Sekisho is registered at Dex.
    register_with_dex(&state, Duration::from_secs(5));
    start_sign_in_upkeep(&state, KEY_ROTATION_CHECK, IDP_SWEEP_EVERY);
    start_session_ends(state.store().clone(), SESSION_END_EVERY);
    start_key_uses(&state, KEY_USES_EVERY);
    start_lost_access(&state, LOST_ACCESS_EVERY);
    start_mcp_upkeep(&state, MCP_UPKEEP_EVERY);
    // The tick also decides when tool probes can run: short only when an
    // end-to-end build asks for probes sooner than every 30 s.
    start_tool_probes(
        &state,
        MCP_UPKEEP_EVERY.min(state.catalog().tool_probe_every),
    );
    start_webhook_delivery(&state, WEBHOOKS_EVERY);
    if state.catalog().allow_plain_http {
        tracing::warn!(
            "SEKISHO_E2E_PLAIN_HTTP is on: catalog sources, registries, agents and webhooks may \
             be reached over plain HTTP"
        );
    }
    start_scheduler(state.clone(), state.catalog().sync_every);

    let admin_listener = tokio::net::TcpListener::bind(config.listen)
        .await
        .with_context(|| format!("binding SEKISHO_LISTEN {}", config.listen))?;
    let hooks_listener = tokio::net::TcpListener::bind(config.hooks_http_listen)
        .await
        .with_context(|| {
            format!(
                "binding SEKISHO_HOOKS_HTTP_LISTEN {}",
                config.hooks_http_listen
            )
        })?;
    let grpc_listener = tokio::net::TcpListener::bind(config.hooks_grpc_listen)
        .await
        .with_context(|| {
            format!(
                "binding SEKISHO_HOOKS_GRPC_LISTEN {}",
                config.hooks_grpc_listen
            )
        })?;
    let services_listener = tokio::net::TcpListener::bind(config.services_listen)
        .await
        .with_context(|| format!("binding SEKISHO_SERVICES_LISTEN {}", config.services_listen))?;
    tracing::info!(
        admin = %config.listen,
        hooks_http = %config.hooks_http_listen,
        hooks_grpc = %config.hooks_grpc_listen,
        services = %config.services_listen,
        "listening"
    );

    audit.submit(
        sekisho_core::audit::AuditEvent::new(
            "audit.started",
            sekisho_core::audit::Outcome::Success,
            sekisho_core::audit::Actor::system(),
            OffsetDateTime::now_utc(),
        )
        .with_details(serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "replica_id": uuid::Uuid::new_v4().to_string(),
        })),
    );

    // One signal stops every server, and ends waiting long polls.
    let stopping = state.clone();
    tokio::spawn(async move {
        shutdown().await;
        stopping.stop();
    });
    let stopped = state.clone();
    // The agents' tools end a call that waits on an agent when the server
    // stops, as they do at the time limit: the task goes on.
    let (stop_tools, tools_stopped) = tokio::sync::watch::channel(false);
    let stopping_tools = state.clone();
    tokio::spawn(async move {
        stopping_tools.stopped().await;
        let _ = stop_tools.send(true);
    });
    let tools = sekisho_mcp::tools::Tools::new(
        state.auth().connections.clone(),
        hooks.clone(),
        Default::default(),
        tools_stopped,
    );
    let services = sekisho_mcp::services::router(
        state.auth().connections.clone(),
        Arc::new(gateway_secrets),
        tools,
    );
    // TCP_NODELAY on every connection: with Nagle's algorithm, a small answer
    // written in two parts waits for agentgateway's delayed ACK, about 40 ms
    // per hook call.
    let admin = axum::serve(admin_listener.tap_io(|tcp| no_delay(tcp)), service(state))
        .with_graceful_shutdown(stopped.stopped());
    let hooks = axum::serve(
        hooks_listener.tap_io(|tcp| no_delay(tcp)),
        authz::router(hooks),
    )
    .with_graceful_shutdown(stopped.stopped());
    let grpc_incoming = TcpListenerStream::new(grpc_listener).map(|conn| {
        if let Ok(tcp) = &conn {
            no_delay(tcp);
        }
        conn
    });
    let services = axum::serve(services_listener.tap_io(|tcp| no_delay(tcp)), services)
        .with_graceful_shutdown(stopped.stopped());
    // The gRPC hooks keep serving through the drain: running streams relay
    // their answers, and those that finish report their usage here. Only
    // then do they stop.
    let grace = config.shutdown_grace;
    // Streams, their charges and the audit records they leave all fit in this
    // one budget, so a stop is no longer than before the audit log.
    let budget = grace + DRAIN_ENDING + CHARGE_WAIT;
    let audit_at_stop = audit.clone();
    let exports_ended = stopped.exports_ended();
    let admin = serve_until_stopped(admin.into_future(), stopped.stopped(), budget);
    // Other Sekishos leave the requests this one relays to it while it says
    // it runs (D364).
    let running = tokio::spawn({
        let (replicas, replica) = (replicas.clone(), replica.clone());
        say_running(move || {
            let (replicas, replica) = (replicas.clone(), replica.clone());
            async move { replicas.renew_replica(&replica).await }
        })
    });
    let stop_ends = Arc::new(OnceLock::new());
    let ends = Arc::clone(&stop_ends);
    let drained = async move {
        stopped.stopped().await;
        let budget_ends = tokio::time::Instant::now() + budget;
        let _ = ends.set(budget_ends);
        tracing::info!(?grace, "waiting for running streams");
        let left = drain.run(grace, CHARGE_WAIT).await;
        // This one charges nothing more. Without the word, others find out a
        // minute later.
        running.abort();
        let leaves = tokio::time::timeout(STOP_WAIT, replicas.remove_replica(&replica));
        // The keys first used today since they were last saved.
        let saved = tokio::time::timeout(STOP_WAIT, used.key_uses().save(&replicas));
        // The stop ended the running exports of the audit; what each says of
        // itself is flushed with the rest.
        let exports = tokio::time::timeout(STOP_WAIT, exports_ended);
        let (_, saved, _) = tokio::join!(leaves, saved, exports);
        if !matches!(saved, Ok(Ok(()))) {
            tracing::warn!("the day some keys were used wasn't saved");
        }
        // Whatever the drain left of the budget, at most AUDIT_FLUSH_MAX, goes
        // to the audit records still queued: a database that is away must not
        // hold the stop.
        let flush_for = budget_ends
            .saturating_duration_since(tokio::time::Instant::now())
            .min(AUDIT_FLUSH_MAX);
        if tokio::time::timeout(flush_for, audit_at_stop.flush())
            .await
            .is_err()
        {
            tracing::warn!(
                pending = audit_at_stop.pending(),
                lost = audit_at_stop.lost(),
                "audit records were still queued when the stop ran out of time"
            );
        }
        if left.streams_ended > 0 {
            tracing::warn!(
                streams = left.streams_ended,
                "ended streams still running after SEKISHO_SHUTDOWN_GRACE"
            );
        }
        if left.charges_left > 0 {
            tracing::warn!(
                charges = left.charges_left,
                "stopped with spend still being recorded"
            );
        }
    };
    let grpc = tonic::transport::Server::builder()
        .add_service(RateLimitServiceServer::new(charger))
        .add_service(ExternalProcessorServer::new(guard))
        .serve_with_incoming_shutdown(grpc_incoming, drained);
    tokio::try_join!(
        async { admin.await.context("admin API") },
        async { hooks.await.context("extAuthz hook") },
        async { services.await.context("services listener") },
        async { grpc.await.context("rate-limit and ext_proc hooks") },
    )?;
    // The admin listener may have answered reads of the audit after the
    // drain's flush; what is left of the budget is theirs.
    if audit.pending() > 0
        && let Some(ends) = stop_ends.get()
    {
        let _ = tokio::time::timeout_at(*ends, audit.flush()).await;
    }
    // The drain flushed the audit records; this is only what came after it.
    // Count what the end of the task discards, so the log says so.
    let discarded = audit.pending();
    audit_task.abort();
    if discarded > 0 {
        tracing::warn!(
            discarded,
            lost = audit.lost(),
            "audit records were discarded at the stop"
        );
    }
    Ok(())
}

/// How long a stop waits, after the streams, for spend still being
/// recorded: a stream ended at the grace's end is charged after
/// [`TALLY_WAIT`]. A report kept for another Sekisho waits no longer.
const CHARGE_WAIT: Duration = TALLY_WAIT.saturating_add(Duration::from_secs(2));

/// What the drain allows ended streams to answer before they are cut
/// (`sekisho_hooks::drain`'s own constant, 1 s): part of the stop's budget.
const DRAIN_ENDING: Duration = Duration::from_secs(1);

/// How often a running Sekisho tells the others that it runs. They take one
/// that hasn't for `sekisho_hooks::ratelimit::REPLICA_GONE` for gone.
const SAY_RUNNING: Duration = Duration::from_secs(10);

/// The most one attempt at saying so may take. A connection that went dead
/// without a word never answers, and the next attempt gets another: five fit
/// in the time after which the others take this Sekisho for gone.
const SAY_RUNNING_WAIT: Duration = Duration::from_secs(5);

/// The most a stop adds to its budget, for three things at once: telling the
/// others that this Sekisho is gone, saving which keys were used, and letting
/// the running exports of the audit end.
const STOP_WAIT: Duration = Duration::from_secs(1);

/// The admin listener, until it ended by itself after `stopped`, or `budget`
/// is over: its graceful end waits for every open answer, and a client that
/// reads nothing would hold the stop for good.
async fn serve_until_stopped(
    serving: impl Future<Output = std::io::Result<()>>,
    stopped: impl Future<Output = ()>,
    budget: Duration,
) -> std::io::Result<()> {
    let given_up = async {
        stopped.await;
        tokio::time::sleep(budget).await;
    };
    tokio::select! {
        ended = serving => ended,
        () = given_up => {
            tracing::warn!("answers were still being read when the stop ran out of time");
            Ok(())
        }
    }
}

/// Tells the other Sekishos on this database with `renew`, for as long as it
/// runs, that this one does.
async fn say_running<F>(renew: impl Fn() -> F)
where
    F: Future<Output = Result<(), sekisho_store::StoreError>>,
{
    let mut timer = tokio::time::interval(SAY_RUNNING);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        timer.tick().await;
        match tokio::time::timeout(SAY_RUNNING_WAIT, renew()).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::warn!(%error, "telling other replicas that this one runs failed");
            }
            Err(_) => tracing::warn!(
                "telling other replicas that this one runs took over {SAY_RUNNING_WAIT:?}: trying again"
            ),
        }
    }
}

/// The most a stop gives the audit records still queued, if the drain left
/// that much of its budget.
const AUDIT_FLUSH_MAX: Duration = Duration::from_secs(10);

fn no_delay(tcp: &TcpStream) {
    if let Err(error) = tcp.set_nodelay(true) {
        tracing::warn!(%error, "could not set TCP_NODELAY");
    }
}

async fn gateway_agent(server_url: Url, config_path: PathBuf) -> anyhow::Result<()> {
    let gateway_token = std::env::var("SEKISHO_GATEWAY_TOKEN")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .context("SEKISHO_GATEWAY_TOKEN is not set")?;
    let config = AgentConfig {
        server_url,
        gateway_token,
        config_path,
        retry: Duration::from_secs(1),
    };
    tokio::select! {
        result = run_agent(config) => result?,
        () = shutdown() => {}
    }
    Ok(())
}

/// A variable that must be set.
fn required_env(name: &str) -> anyhow::Result<String> {
    std::env::var(name)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .with_context(|| format!("{name} is not set"))
}

async fn admin_link(email: &str) -> anyhow::Result<()> {
    let public_url = required_env("SEKISHO_PUBLIC_URL")?;
    let public_url = Url::parse(&public_url)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .context("SEKISHO_PUBLIC_URL is not an http or https URL")?;
    let store = Store::connect(
        &required_env("SEKISHO_DATABASE_URL")?,
        StoreOptions::default(),
    )
    .await
    .context("connecting to SEKISHO_DATABASE_URL")?;
    let link =
        sekisho_auth::local::admin_link(&store, &public_url, email, OffsetDateTime::now_utc())
            .await
            .context("making the setup link")?;
    let expires = link
        .expires_at
        .replace_nanosecond(0)
        .unwrap_or(link.expires_at)
        .format(&time::format_description::well_known::Rfc3339)
        .context("formatting the link's expiry")?;
    // For the operator's eyes only: printed, never logged.
    println!(
        "A one-time setup link for {}, which also makes it an admin. It works once, until \
         {expires}:\n{}",
        email.trim().to_lowercase(),
        link.url
    );
    Ok(())
}

async fn migrate() -> anyhow::Result<()> {
    let url = required_env("SEKISHO_DATABASE_URL")?;
    let store = Store::connect(&url, StoreOptions::default())
        .await
        .context("connecting to SEKISHO_DATABASE_URL")?;
    store.migrate().await?;
    tracing::info!("migrations applied");
    Ok(())
}

/// Ctrl-C everywhere, and SIGTERM (what Docker and Kubernetes send) on Unix.
async fn shutdown() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
    tracing::info!("shutting down");
}

#[cfg(test)]
mod tests {
    use clap::error::ErrorKind;

    use super::*;

    fn run(args: &[&str]) -> Result<(Option<String>, Vec<String>), clap::Error> {
        let mut argv = vec!["sekisho", "run"];
        argv.extend_from_slice(args);
        match Cli::try_parse_from(argv)?.command {
            Command::Run { as_agent, args, .. } => Ok((as_agent, args)),
            _ => unreachable!("parsed `run`"),
        }
    }

    /// A connection that went dead without a word answers nothing, so a wait
    /// for it would be for good: the others would take this Sekisho for gone.
    #[tokio::test(start_paused = true)]
    async fn a_renewal_that_hangs_is_tried_again_in_time() {
        let started = tokio::time::Instant::now();
        let renewed = std::cell::RefCell::new(Vec::new());
        let tries = std::cell::Cell::new(0);
        let renew = || {
            tries.set(tries.get() + 1);
            // Three connections in a row are dead.
            let dead = (2..5).contains(&tries.get());
            let renewed = &renewed;
            async move {
                if dead {
                    std::future::pending::<()>().await;
                }
                renewed.borrow_mut().push(started.elapsed());
                Ok(())
            }
        };
        let running = tokio::time::timeout(Duration::from_secs(120), say_running(renew));
        assert!(running.await.is_err(), "it never ends by itself");
        let renewed = renewed.into_inner();
        assert!(renewed.len() > 5, "{renewed:?}");
        for pair in renewed.windows(2) {
            let apart = pair[1] - pair[0];
            assert!(
                apart < sekisho_hooks::ratelimit::REPLICA_GONE,
                "{renewed:?}"
            );
        }
    }

    /// Nobody can hold a stop by asking for much and reading none of it.
    #[tokio::test]
    async fn a_client_that_reads_nothing_does_not_hold_the_stop() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let large = axum::routing::get(async || vec![b'x'; 64 * 1024 * 1024]);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (stop, stopping) = tokio::sync::watch::channel(false);
        let stopped = || {
            let mut stopping = stopping.clone();
            async move {
                let _ = stopping.wait_for(|stop| *stop).await;
            }
        };
        let serving = axum::serve(listener, axum::Router::new().route("/", large))
            .with_graceful_shutdown(stopped());
        let budget = Duration::from_millis(300);
        let served = tokio::spawn(serve_until_stopped(
            serving.into_future(),
            stopped(),
            budget,
        ));
        let mut client = TcpStream::connect(address).await.unwrap();
        let request = b"GET / HTTP/1.1\r\nhost: a\r\n\r\n";
        client.write_all(request).await.unwrap();
        client.read_u8().await.unwrap();
        assert!(!served.is_finished());
        stop.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(5), served)
            .await
            .expect("the budget ends the wait")
            .unwrap()
            .unwrap();
    }

    #[test]
    fn an_export_needs_its_times_and_its_file() {
        let parse = |args: &str| {
            let all = ["sekisho", "audit", "export"].into_iter();
            match Cli::try_parse_from(all.chain(args.split_whitespace())) {
                Ok(cli) => match cli.command {
                    Command::Audit {
                        command: AuditCommand::Export { format, out, .. },
                    } => Ok((format, out)),
                    _ => panic!("another command"),
                },
                Err(error) => Err(error.kind()),
            }
        };
        let times = "--from 2026-12-01T00:00:00Z --to 2027-01-01T00:00:00Z";
        let (format, out) = parse(&format!("events {times} -o a.ndjson")).unwrap();
        assert_eq!(
            (format.as_str(), out),
            ("ndjson", PathBuf::from("a.ndjson"))
        );
        let (format, _) = parse(&format!("calls {times} --format csv -o a.csv")).unwrap();
        assert_eq!(format, "csv");
        for (args, kind) in [
            (
                format!("events {times}"),
                ErrorKind::MissingRequiredArgument,
            ),
            (format!("{times} -o a"), ErrorKind::MissingRequiredArgument),
            (
                "events --to 2027-01-01T00:00:00Z -o a".to_owned(),
                ErrorKind::MissingRequiredArgument,
            ),
            (
                "events --from 2026-12-01T00:00:00Z -o a".to_owned(),
                ErrorKind::MissingRequiredArgument,
            ),
            (format!("people {times} -o a"), ErrorKind::InvalidValue),
            (
                format!("events {times} --format json -o a"),
                ErrorKind::InvalidValue,
            ),
        ] {
            assert_eq!(parse(&args).unwrap_err(), kind, "{args}");
        }
    }

    #[test]
    fn as_goes_before_the_tool_and_works_as_the_agent() {
        let (agent, args) = run(&["--as", "report-bot", "gemini-cli", "--", "-p", "hi"]).unwrap();
        assert_eq!(agent.as_deref(), Some("report-bot"));
        assert_eq!(args, ["-p", "hi"]);
    }

    #[test]
    fn as_after_the_tool_still_works_as_the_agent_not_as_the_person() {
        // Without `last`, `--as` after the tool went to the tool as its own
        // argument, and the tool started as the person: the opposite of what
        // was asked.
        let (agent, args) = run(&["gemini-cli", "--as", "report-bot"]).unwrap();
        assert_eq!(agent.as_deref(), Some("report-bot"));
        assert!(args.is_empty(), "{args:?}");
        let (agent, args) = run(&["gemini-cli", "--as", "report-bot", "--env", "pay"]).unwrap();
        assert_eq!((agent.as_deref(), args.len()), (Some("report-bot"), 0));
    }

    #[test]
    fn the_tools_own_arguments_need_the_separator() {
        // A tool argument with no `--` is refused, not guessed at.
        let error = run(&["gemini-cli", "-p", "hi"]).expect_err("must be refused");
        assert_eq!(error.exit_code(), 2);
        let (_, args) = run(&["gemini-cli", "--", "-p", "hi"]).unwrap();
        assert_eq!(args, ["-p", "hi"]);
    }

    #[test]
    fn after_the_separator_everything_is_the_tools() {
        let (agent, args) = run(&["gemini-cli", "--", "--as", "x", "--env", "y"]).unwrap();
        assert_eq!(agent, None);
        assert_eq!(args, ["--as", "x", "--env", "y"]);
    }
}
