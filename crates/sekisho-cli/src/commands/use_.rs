//! `sekisho use <env>` and `sekisho uninstall [<env>…]`: an environment's
//! models, MCP servers, skills, plugins and prompts written into each
//! coding tool's config, for one project folder or globally (D190–D216),
//! and taken out again.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use sekisho_catalog::delivery::Delivery;
use sekisho_core::names::EnvName;

use super::Context;
use crate::adapters::{self, Adapter, ScopeKind, Tool};
use crate::install::lock::Lock;
use crate::install::{self, InstallError, Options, Report, Scope, Sign, ToolHomes};
use crate::mcp_sign_in::{self, McpSignInFlag};
use crate::output::{CliError, warn};

/// `use`'s options.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UseArgs {
    pub env: String,
    /// The tools to install for; the detected ones when empty.
    pub targets: Vec<Tool>,
    pub models: bool,
    pub global: bool,
    pub dir: Option<PathBuf>,
    pub dry_run: bool,
    pub yes: bool,
    pub force: bool,
    /// `--mcp-sign-in` (D280).
    pub mcp_sign_in: Option<McpSignInFlag>,
}

/// `uninstall`'s options.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UninstallArgs {
    /// Every one installed when empty.
    pub envs: Vec<String>,
    pub targets: Vec<Tool>,
    pub global: bool,
    pub dir: Option<PathBuf>,
    pub dry_run: bool,
    pub yes: bool,
    pub force: bool,
}

/// The tools to install for: those named, or those found here.
/// Each tool's state of registration before an install (D235).
fn registered(adapters: &[&'static dyn Adapter], scope: &Scope) -> Vec<adapters::Registered> {
    adapters.iter().map(|a| a.registered(scope)).collect()
}

/// Brings each tool's own registry to what the install now declares
/// (D235): its commands run when the program is on `PATH`, else are shown
/// to run by hand; on a dry run they are only shown. A line for each.
///
/// `homes` are those the lock says it was installed in. A command for a
/// tool whose home moved since runs with the old one (D245). A lock from
/// before that says nothing, and its commands followed the variable.
fn register(
    ctx: &Context<'_>,
    adapters: &[&'static dyn Adapter],
    scope: &Scope,
    before: &[adapters::Registered],
    dry_run: bool,
    homes: &BTreeMap<Tool, PathBuf>,
) -> String {
    let mut out = String::new();
    let (now, default) = (ctx.homes(), ToolHomes::from_env(&|_| None, &ctx.home));
    for (a, before) in adapters.iter().zip(before) {
        let tool = a.tool();
        let variable = ToolHomes::variable(tool);
        let old = homes.get(&tool).filter(|old| *old != now.get(tool));
        // The default home is the one with the variable unset.
        let with = match old {
            None => String::new(),
            Some(old) if old == default.get(tool) => format!(" with {variable} unset"),
            Some(old) => format!(" with {variable}={}", old.display()),
        };
        for c in a.registrations(scope, before) {
            if dry_run {
                let _ = writeln!(out, "Would run `{c}`{with}.");
                continue;
            }
            // The context's PATH: a test's has none, so it never runs the
            // person's own tools.
            let found = ctx
                .vars
                .get("PATH")
                .and_then(|p| adapters::find_in(&c.program, p.as_ref(), ctx.vars.get("PATHEXT")));
            let Some(program) = found else {
                let place = c
                    .dir
                    .as_ref()
                    .map(|d| format!(" in {}", d.display()))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "Run `{c}`{place}{with}: {} loads it only then.",
                    tool.title()
                );
                continue;
            };
            let mut command = std::process::Command::new(program);
            command.args(&c.args);
            if let Some(dir) = &c.dir {
                command.current_dir(dir);
            }
            match old {
                None => {}
                Some(old) if old == default.get(tool) => {
                    command.env_remove(variable);
                }
                Some(old) => {
                    command.env(variable, old);
                }
            }
            match run_bounded(command, TOOL_COMMAND_LIMIT) {
                Bounded::Done(o) if o.status.success() => {
                    let _ = writeln!(out, "Ran `{c}`{with}.");
                }
                Bounded::Done(o) => warn(&format!(
                    "`{c}` failed ({}): {}; run it yourself{with}",
                    o.status,
                    String::from_utf8_lossy(&o.stderr).trim()
                )),
                Bounded::TimedOut => warn(&format!(
                    "`{c}` didn't finish in {} s, so it was stopped; run it yourself{with}",
                    TOOL_COMMAND_LIMIT.as_secs()
                )),
                Bounded::Failed(e) => {
                    warn(&format!("couldn't run `{c}`: {e}; run it yourself{with}"));
                }
            }
        }
    }
    out
}

/// The most one of a tool's own commands may take before it is stopped.
const TOOL_COMMAND_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// How a bounded command ended.
#[derive(Debug)]
enum Bounded {
    Done(std::process::Output),
    TimedOut,
    Failed(std::io::Error),
}

/// Runs `command` with no input, its output read as it comes (so a full
/// pipe can't stall it), and kills it after `limit`.
fn run_bounded(mut command: std::process::Command, limit: std::time::Duration) -> Bounded {
    use std::io::Read as _;
    use std::process::Stdio;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => return Bounded::Failed(e),
    };
    let drain = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let stdout = drain(child.stdout.take().map(|p| Box::new(p) as _));
    let stderr = drain(child.stderr.take().map(|p| Box::new(p) as _));
    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Bounded::TimedOut;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(e) => return Bounded::Failed(e),
        }
    };
    Bounded::Done(std::process::Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

fn chosen(targets: &[Tool], scope: &Scope) -> Result<Vec<&'static dyn Adapter>, CliError> {
    let all = adapters::all();
    let supported = || {
        all.iter()
            .map(|a| a.tool().as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    if targets.is_empty() {
        let found: Vec<&'static dyn Adapter> =
            all.iter().copied().filter(|a| a.detect(scope)).collect();
        if found.is_empty() {
            return Err(CliError::usage("no coding tool found here")
                .with_hint(format!("name one with --target ({})", supported())));
        }
        return Ok(found);
    }
    targets
        .iter()
        .map(|t| {
            all.iter().copied().find(|a| a.tool() == *t).ok_or_else(|| {
                CliError::usage(format!("sekisho can't install for {t} yet"))
                    .with_hint(format!("--target takes {}", supported()))
            })
        })
        .collect()
}

fn env_name(name: &str) -> Result<EnvName, CliError> {
    EnvName::parse(name).map_err(|e| CliError::usage(e.to_string()))
}

fn models_of(lock: &Lock) -> Vec<(Tool, EnvName)> {
    lock.models
        .iter()
        .filter_map(|(t, e)| Some((Tool::parse(t)?, EnvName::parse(e).ok()?)))
        .collect()
}

/// The `+ ~ - !` list (D203), with each update's diff when asked.
fn list(report: &Report, diffs: bool) -> String {
    let mut out = String::new();
    for item in &report.items {
        let _ = writeln!(out, "{} {}: {}", item.sign.mark(), item.tool, item.what);
        if diffs
            && item.sign == Sign::Updated
            && let Some(diff) = &item.diff
        {
            for line in diff.lines() {
                let _ = writeln!(out, "    {line}");
            }
        }
    }
    out
}

/// What `use` says after its list: each tool's model environment, when it
/// changed or the folder holds several (D216), and what a session here also
/// gets from the global install, with whose copy wins a shared name (D214).
pub fn use_notices(
    report: &Report,
    models_before: &[(Tool, EnvName)],
    environments: usize,
) -> Vec<String> {
    let mut out = Vec::new();
    for (tool, env) in &report.models {
        if environments > 1 || !models_before.contains(&(*tool, env.clone())) {
            out.push(format!("{} takes its models from \"{env}\".", tool.title()));
        }
    }
    out.extend(layered_notices(&report.layered));
    out
}

/// What a session here also gets from the global install, with whose copy
/// wins a shared name (D214), one line per tool and environment.
pub(crate) fn layered_notices(layered: &[install::Layered]) -> Vec<String> {
    let mut out = Vec::new();
    let mut groups: BTreeMap<(Tool, String), Vec<String>> = BTreeMap::new();
    for l in layered {
        let what = format!("{} \"{}\"", l.kind.word(), l.name);
        let item = match (l.here, l.used) {
            (true, ScopeKind::Global) => {
                format!("{what} (the session uses \"{}\"'s)", l.other_env)
            }
            (true, ScopeKind::Project) => format!("{what} (the session uses this folder's)"),
            (false, _) => what,
        };
        groups
            .entry((l.tool, l.other_env.to_string()))
            .or_default()
            .push(item);
    }
    for ((tool, env), items) in groups {
        out.push(format!(
            "{} also loads the global environment \"{env}\": {}.",
            tool.title(),
            items.join(", ")
        ));
    }
    out
}

/// Every file the delivery document lists, by SHA-256, from the server.
async fn fetch_files(
    ctx: &Context<'_>,
    d: &Delivery,
) -> Result<BTreeMap<String, Vec<u8>>, CliError> {
    let (server, credential) = ctx.caller().await?;
    let wanted: BTreeSet<&str> = d
        .entries
        .iter()
        .flat_map(|e| e.files.iter().map(|f| f.sha256.as_str()))
        .collect();
    let mut blobs = BTreeMap::new();
    for sha in wanted {
        let bytes = server
            .get_bytes(
                &format!("/api/v1/me/environments/{}/blobs/{sha}", d.environment),
                Some(&credential),
            )
            .await?;
        blobs.insert(sha.to_owned(), bytes);
    }
    Ok(blobs)
}

/// `sekisho use <env>`.
pub async fn use_(
    ctx: &Context<'_>,
    args: &UseArgs,
    ask: &dyn Fn(&[String]) -> bool,
) -> Result<String, CliError> {
    let env = env_name(&args.env)?;
    let scope = ctx.scope(args.global, args.dir.as_deref());
    let adapters = chosen(&args.targets, &scope)?;
    let (server, credential) = ctx.caller().await?;
    let d: Delivery = server
        .get_json(
            &format!("/api/v1/me/environments/{env}/delivery"),
            Some(&credential),
        )
        .await?;
    if d.compute_revision() != d.revision || d.environment != env {
        return Err(CliError::new(
            crate::output::Exit::Refused,
            "the server's delivery document doesn't match its revision",
        ));
    }
    // Over the limits, nothing is downloaded (D207).
    install::check_sizes(&d)?;
    let blobs = fetch_files(ctx, &d).await?;
    let fetch = |sha: &str| -> Result<Vec<u8>, InstallError> {
        blobs
            .get(sha)
            .cloned()
            .ok_or_else(|| InstallError::Io(format!("the server sent no file {sha}")))
    };
    let (before, _) = scope.read_lock_or_fresh()?;
    let was_registered = registered(&adapters, &scope);
    let kept = before.environments.get(env.as_str()).and_then(|e| e.mcp);
    let choice = mcp_sign_in::choose(args.mcp_sign_in, kept, &ctx.vars);
    let mut options = Options {
        dry_run: args.dry_run,
        yes: args.yes,
        force: args.force,
        models: args.models,
        sekisho: Some(ctx.sekisho.clone()),
        mcp: Some(choice),
        set_vars: mcp_sign_in::bridge_vars()
            .into_iter()
            .filter(|v| ctx.vars.get(v).is_some())
            .map(str::to_owned)
            .collect(),
    };
    let report = match install::install(&d, &adapters, &scope, &options, &fetch) {
        Err(InstallError::NeedsConsent(items)) if !args.dry_run && ask(&items) => {
            options.yes = true;
            install::install(&d, &adapters, &scope, &options, &fetch)?
        }
        other => other?,
    };
    for w in &report.warnings {
        warn(w);
    }
    let environments = if args.dry_run {
        before.environments.len() + usize::from(!before.environments.contains_key(env.as_str()))
    } else {
        scope.read_lock()?.environments.len()
    };
    let mut out = list(&report, args.dry_run);
    if report.items.is_empty() {
        let _ = writeln!(out, "Nothing to change: {env} is already installed here.");
    }
    out.push_str(&register(
        ctx,
        &adapters,
        &scope,
        &was_registered,
        args.dry_run,
        // `use` stops when a home moved, so they are the current ones.
        &BTreeMap::new(),
    ));
    if !d.notice.is_empty() {
        let _ = writeln!(out, "{env}: {}", d.notice);
    }
    for notice in use_notices(&report, &models_of(&before), environments) {
        let _ = writeln!(out, "{notice}");
    }
    if d.mcp.is_some() {
        let verb = if args.dry_run { "would sign" } else { "sign" };
        let _ = writeln!(out, "Tools {verb} in to {env}'s MCP endpoint {choice}.");
        if !args.dry_run {
            for line in super::connections::unconnected_lines(
                &super::connections::unconnected(ctx, env.as_str()).await,
            ) {
                let _ = writeln!(out, "{line}");
            }
        }
    }
    if !args.dry_run {
        for a in &adapters {
            if let Some(note) = a.note(&scope) {
                let _ = writeln!(out, "{note}");
            }
            if let Some(hint) = a.start_hint(&d) {
                let _ = writeln!(out, "{hint}");
            }
        }
    }
    Ok(out)
}

/// `sekisho uninstall [<env>…]`.
pub async fn uninstall(ctx: &Context<'_>, args: &UninstallArgs) -> Result<String, CliError> {
    let scope = ctx.scope(args.global, args.dir.as_deref());
    let lock = scope.read_lock()?;
    let scope = scope.as_installed(&lock);
    let envs: Vec<EnvName> = args
        .envs
        .iter()
        .map(|e| env_name(e))
        .collect::<Result<_, _>>()?;
    if let Some(missing) = envs
        .iter()
        .find(|e| !lock.environments.contains_key(e.as_str()))
    {
        return Err(CliError::error(format!("{missing} isn't installed here")));
    }
    let options = Options {
        dry_run: args.dry_run,
        yes: args.yes,
        force: args.force,
        ..Options::default()
    };
    let tools: Vec<&'static dyn Adapter> = adapters::all()
        .into_iter()
        .filter(|a| args.targets.is_empty() || args.targets.contains(&a.tool()))
        .collect();
    let was_registered = registered(&tools, &scope);
    let report = install::uninstall(
        &scope,
        (!envs.is_empty()).then_some(envs.as_slice()),
        (!args.targets.is_empty()).then_some(args.targets.as_slice()),
        &options,
    )?;
    for w in &report.warnings {
        warn(w);
    }
    let mut out = list(&report, args.dry_run);
    if report.items.is_empty() {
        out.push_str("Nothing to remove.\n");
    }
    out.push_str(&register(
        ctx,
        &tools,
        &scope,
        &was_registered,
        args.dry_run,
        &lock.homes,
    ));
    for (tool, env) in &report.models {
        let _ = writeln!(out, "{} takes its models from \"{env}\".", tool.title());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script_unix: &str, script_windows: &str) -> std::process::Command {
        if cfg!(windows) {
            let mut c = std::process::Command::new("powershell");
            c.args(["-NoProfile", "-Command", script_windows]);
            c
        } else {
            let mut c = std::process::Command::new("sh");
            c.args(["-c", script_unix]);
            c
        }
    }

    /// A tool's own command that hangs doesn't hang `use`: it is stopped
    /// after the limit; one that finishes gives its output.
    #[test]
    fn a_hung_tool_command_is_stopped() {
        let started = std::time::Instant::now();
        let ran = run_bounded(
            shell("sleep 30", "Start-Sleep -Seconds 30"),
            std::time::Duration::from_millis(500),
        );
        assert!(matches!(ran, Bounded::TimedOut), "{ran:?}");
        assert!(started.elapsed() < std::time::Duration::from_secs(10));

        let ran = run_bounded(
            shell("echo hi", "Write-Output hi"),
            std::time::Duration::from_secs(60),
        );
        let Bounded::Done(out) = ran else {
            panic!("{ran:?}");
        };
        assert!(out.status.success());
        assert!(String::from_utf8_lossy(&out.stdout).contains("hi"));
    }
}
