//! `sekisho status`: what is installed in this folder (or globally), and
//! how it stands (plan 4, Task 10). Against the server: whether each
//! environment is current, what changed there by entry, quarantined
//! entries still installed, and the person's spend. On the machine alone:
//! drift against the lock (D203), MCP servers and plugin marketplaces
//! Sekisho didn't write (D211), which never leave the machine, and what
//! the global install adds to a session here (D214).

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use sekisho_catalog::delivery::Delivery;

use super::Context;
use super::connections::{ConnectionRow, unconnected, unconnected_lines};
use super::use_::layered_notices;
use crate::adapters::{self, Adapter, ContentKind, ScopeKind, Tool};
use crate::install::lock::{EnvLock, Lock};
use crate::install::merge::SECTION;
use crate::install::status::{drift, installed_adapters, layered_here};
use crate::mcp_sign_in::McpChoice;
use crate::output::CliError;
use crate::server::CallError;

/// `status`'s options.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusArgs {
    pub global: bool,
    pub dir: Option<PathBuf>,
    /// Ask the server nothing: drift, unmanaged config and the global
    /// install only.
    pub offline: bool,
    pub json: bool,
}

/// Everything `status` says, as `--json` prints it.
#[derive(Clone, Debug, Default, Serialize)]
pub struct StatusReport {
    /// `project` or `global`.
    pub scope: String,
    /// The project folder, for a project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// In the order they were installed.
    pub environments: Vec<EnvStatus>,
    /// The budgets that count the caller; `None` offline or when the
    /// server didn't answer.
    pub spend: Option<Vec<Budget>>,
    pub quarantined: Vec<Quarantined>,
    pub drift: Vec<DriftItem>,
    pub unmanaged: Vec<Unmanaged>,
    /// What a session here also gets from the global install.
    pub notices: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct EnvStatus {
    pub name: String,
    /// The tools it is installed for.
    pub tools: Vec<String>,
    /// The tools that take their models from it (D216).
    pub models_for: Vec<String>,
    /// `current`, `changed` (the server delivers another revision),
    /// `unchecked` (offline), `unreachable` or `unavailable` (the server
    /// answered, but not with this environment).
    pub state: String,
    /// What changed on the server, by entry.
    pub changes: Vec<Change>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// How its tools sign in to its MCP endpoint, as `use` chose (D280).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp_sign_in: Option<McpChoice>,
    /// Its MCP servers that still need connecting; never with a key.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unconnected: Vec<ConnectionRow>,
}

/// A catalog entry the server delivers differently: `+` new, `~` another
/// version, `-` gone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    pub sign: String,
    pub kind: String,
    pub source: String,
    pub name: String,
}

/// A budget as `GET /api/v1/me/spend` answers it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    pub scope: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub limit_usd: String,
    pub spent_usd: String,
    pub resets_at: String,
}

/// An entry the server has quarantined that is still installed here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Quarantined {
    pub environment: String,
    pub kind: String,
    pub source: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DriftItem {
    pub tool: String,
    pub what: String,
    /// `edited` or `missing`.
    pub state: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Unmanaged {
    pub tool: String,
    /// `MCP server` or `plugin marketplace`.
    pub kind: String,
    pub name: String,
    pub file: String,
}

fn entry_kind(kind: sekisho_catalog::names::EntryKind) -> String {
    kind.as_str().replace('_', " ")
}

/// The server's changes to `held` since it was installed.
fn changes(held: &EnvLock, d: &Delivery) -> Vec<Change> {
    let quarantined: BTreeSet<_> = d
        .quarantined
        .iter()
        .map(|q| (q.kind, q.source.to_string(), q.name.to_string()))
        .collect();
    let now: Vec<_> = d
        .entries
        .iter()
        .filter(|e| !quarantined.contains(&(e.kind, e.source.to_string(), e.name.to_string())))
        .collect();
    let mut out = Vec::new();
    let change = |sign: &str, kind, source: &str, name: &str| Change {
        sign: sign.into(),
        kind: entry_kind(kind),
        source: source.into(),
        name: name.into(),
    };
    for e in &now {
        match held
            .entries
            .iter()
            .find(|h| h.kind == e.kind && h.source == e.source && h.name == e.name)
        {
            None => out.push(change("+", e.kind, e.source.as_str(), e.name.as_str())),
            Some(h) if h.digest != e.digest => {
                out.push(change("~", e.kind, e.source.as_str(), e.name.as_str()))
            }
            Some(_) => {}
        }
    }
    // A quarantined entry still here is listed on its own.
    for h in &held.entries {
        if quarantined.contains(&(h.kind, h.source.to_string(), h.name.to_string())) {
            continue;
        }
        if !now
            .iter()
            .any(|e| h.kind == e.kind && h.source == e.source && h.name == e.name)
        {
            out.push(change("-", h.kind, h.source.as_str(), h.name.as_str()));
        }
    }
    out
}

/// The tools whose one instructions value per scope (Codex's
/// `developer_instructions`, Pi's `APPEND_SYSTEM.md`) the folder's replaces
/// the global install's (D222).
fn replaced_instructions(here: &Lock, other: &Lock, adapters: &[&dyn Adapter]) -> Vec<String> {
    let sections = |lock: &Lock, tool: Tool| {
        lock.keys
            .iter()
            .any(|k| k.tool == tool && k.key.iter().any(|s| s.starts_with(SECTION)))
    };
    adapters
        .iter()
        .filter(|a| !a.layering().instructions.both_load)
        .filter(|a| sections(here, a.tool()) && sections(other, a.tool()))
        .map(|a| {
            format!(
                "{}: this folder's instructions replace the global install's.",
                a.tool().title()
            )
        })
        .collect()
}

/// `sekisho status`, as `--json` prints it.
pub async fn status_report(ctx: &Context<'_>, args: &StatusArgs) -> Result<StatusReport, CliError> {
    let scope = ctx.scope(args.global, args.dir.as_deref());
    let lock = scope.read_lock()?;
    let project = scope.kind() == ScopeKind::Project;
    let mut report = StatusReport {
        scope: if project { "project" } else { "global" }.into(),
        folder: scope.project_folder().map(|p| p.display().to_string()),
        ..StatusReport::default()
    };

    let mut envs: Vec<(&String, &EnvLock)> = lock.environments.iter().collect();
    envs.sort_by_key(|(_, e)| e.order);
    let caller = if args.offline || envs.is_empty() {
        None
    } else {
        Some(ctx.caller().await)
    };
    for (name, held) in envs {
        let mut env = EnvStatus {
            name: name.clone(),
            tools: held.tools.keys().map(|t| t.as_str().to_owned()).collect(),
            models_for: lock
                .models
                .iter()
                .filter(|(_, e)| *e == name)
                .map(|(t, _)| t.clone())
                .collect(),
            state: "unchecked".into(),
            mcp_sign_in: held.mcp,
            ..EnvStatus::default()
        };
        match &caller {
            None => {}
            Some(Err(e)) => {
                env.state = "unreachable".into();
                env.error = Some(e.message.clone());
            }
            Some(Ok((server, credential))) => {
                let got: Result<Delivery, CallError> = server
                    .get_json(
                        &format!("/api/v1/me/environments/{name}/delivery"),
                        Some(credential),
                    )
                    .await;
                match got {
                    Err(e) => {
                        env.state = match e {
                            CallError::Transport(_) | CallError::Timeout => "unreachable",
                            _ => "unavailable",
                        }
                        .into();
                        env.error = Some(e.to_string());
                    }
                    Ok(d) => {
                        env.state = if d.revision == held.revision {
                            "current"
                        } else {
                            "changed"
                        }
                        .into();
                        env.changes = changes(held, &d);
                        if d.mcp.is_some() {
                            env.unconnected = unconnected(ctx, name).await;
                        } else {
                            env.mcp_sign_in = None;
                        }
                        for q in &d.quarantined {
                            if held.entries.iter().any(|h| {
                                h.kind == q.kind && h.source == q.source && h.name == q.name
                            }) {
                                report.quarantined.push(Quarantined {
                                    environment: name.clone(),
                                    kind: entry_kind(q.kind),
                                    source: q.source.to_string(),
                                    name: q.name.to_string(),
                                });
                            }
                        }
                    }
                }
            }
        }
        report.environments.push(env);
    }
    if let Some(Ok((server, credential))) = &caller {
        report.spend = server
            .get_json::<Vec<Budget>>("/api/v1/me/spend", Some(credential))
            .await
            .ok();
    }

    report.drift = drift(&scope)?
        .into_iter()
        .map(|d| DriftItem {
            tool: d.tool.as_str().into(),
            what: d.what,
            state: if d.missing { "missing" } else { "edited" }.into(),
        })
        .collect();

    // The other scope's install is Sekisho's too.
    let other = match scope.other() {
        Some(o) => o.read_lock()?,
        None => Lock::default(),
    };
    let mut adapters = installed_adapters(&lock);
    if adapters.is_empty() {
        adapters = adapters::all()
            .into_iter()
            .filter(|a| a.detect(&scope))
            .collect();
    }
    for a in &adapters {
        for u in a.unmanaged(&scope, &[&lock, &other]) {
            report.unmanaged.push(Unmanaged {
                tool: u.tool.as_str().into(),
                kind: match u.kind {
                    ContentKind::Plugins => "plugin marketplace".into(),
                    k => k.word().into(),
                },
                name: u.name,
                file: u.file,
            });
        }
    }

    report.notices = Tool::ALL
        .into_iter()
        .filter_map(|tool| scope.moved(&lock, tool))
        .map(|moved| format!("{moved}."))
        .collect();
    if project {
        report
            .notices
            .extend(layered_notices(&layered_here(&scope)?));
        report
            .notices
            .extend(replaced_instructions(&lock, &other, &adapters));
    }
    Ok(report)
}

/// `sekisho status`.
pub async fn status(ctx: &Context<'_>, args: &StatusArgs) -> Result<String, CliError> {
    let r = status_report(ctx, args).await?;
    if args.json {
        return Ok(serde_json::to_string_pretty(&r).expect("the report serializes") + "\n");
    }
    let mut out = String::new();
    match &r.folder {
        Some(folder) => {
            let _ = writeln!(out, "In {folder}:");
        }
        None => {
            let _ = writeln!(out, "Your global install:");
        }
    }
    if r.environments.is_empty() {
        let _ = writeln!(out, "  nothing is installed.");
    }
    for e in &r.environments {
        let mut line = format!("  {} for {}", e.name, e.tools.join(", "));
        if !e.models_for.is_empty() {
            let _ = write!(line, " (models for {})", e.models_for.join(", "));
        }
        let state = match e.state.as_str() {
            "current" => "current".to_owned(),
            "changed" => format!(
                "changed on the server; run `sekisho use {}` to update",
                e.name
            ),
            "unchecked" => "not checked (offline)".to_owned(),
            other => format!(
                "{other}: {}",
                e.error.as_deref().unwrap_or("the server didn't answer")
            ),
        };
        let _ = writeln!(out, "{line}: {state}");
        for c in &e.changes {
            let _ = writeln!(out, "    {} {} {}@{}", c.sign, c.kind, c.name, c.source);
        }
        if let Some(choice) = e.mcp_sign_in {
            let _ = writeln!(out, "    Tools sign in to its MCP endpoint {choice}.");
        }
        for line in unconnected_lines(&e.unconnected) {
            let _ = writeln!(out, "    {line}");
        }
    }
    if !r.quarantined.is_empty() {
        let _ = writeln!(
            out,
            "Still installed here, though quarantined on the server:"
        );
        for q in &r.quarantined {
            let _ = writeln!(
                out,
                "  {} {}@{} ({}): run `sekisho use {}` to remove it",
                q.kind, q.name, q.source, q.environment, q.environment
            );
        }
    }
    if let Some(spend) = &r.spend {
        if !spend.is_empty() {
            let _ = writeln!(out, "Spend:");
        }
        for b in spend {
            let _ = writeln!(
                out,
                "  {} budget {}: ${} of ${}, resets {}",
                b.scope, b.name, b.spent_usd, b.limit_usd, b.resets_at
            );
        }
    }
    if !r.drift.is_empty() {
        let _ = writeln!(out, "Changed since Sekisho wrote them:");
        for d in &r.drift {
            let mark = if d.state == "missing" { '-' } else { '~' };
            let _ = writeln!(out, "  {mark} {}: {} ({})", d.tool, d.what, d.state);
        }
        let _ = writeln!(
            out,
            "  `sekisho use` keeps your edits; `sekisho use --force` puts Sekisho's back."
        );
    }
    if !r.unmanaged.is_empty() {
        let _ = writeln!(
            out,
            "Not installed by Sekisho (kept on this machine, never sent):"
        );
        for u in &r.unmanaged {
            let _ = writeln!(out, "  {}: {} \"{}\" in {}", u.tool, u.kind, u.name, u.file);
        }
    }
    for n in &r.notices {
        let _ = writeln!(out, "{n}");
    }
    Ok(out)
}
