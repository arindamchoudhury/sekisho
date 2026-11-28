//! `sekisho check <path>` (D141, D212): the rules a sync applies to a
//! catalog source, or the checks Git mode's environment files get on save,
//! run on a folder without a server, so a pull request fails before
//! Sekisho would refuse it. `--server` adds whether each reference (a
//! toolkit's members, an environment's entries) names exactly one entry,
//! asked of `POST /api/v1/check/references` with the caller's session or
//! environment key. Container image digests and agent cards need the
//! network, so the sync checks those.

use std::fmt::Write as _;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use sekisho_catalog::check::check_source;
use sekisho_catalog::model::{EntrySpec, McpRuntime, SourceCheck};
use sekisho_catalog::names::{EntryKind, EntryRef, SourceKind};
use sekisho_catalog::source::Folder;

use super::Context;
use crate::output::CliError;

/// The most references the server checks in one request.
const BATCH: usize = 1000;

/// `check`'s options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckArgs {
    /// The repository, or the source's folder.
    pub path: PathBuf,
    /// What the folder holds, as a catalog source's kind.
    pub kind: SourceKind,
    /// The source's folder inside `path`, as the source names it.
    pub folder: Option<String>,
    /// Also ask the server whether each reference names one entry.
    pub server: bool,
    pub json: bool,
}

impl Default for CheckArgs {
    fn default() -> Self {
        Self {
            path: PathBuf::from("."),
            kind: SourceKind::Catalog,
            folder: None,
            server: false,
            json: false,
        }
    }
}

/// What `check` prints, and whether anything was refused (exit 3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckOutput {
    pub text: String,
    pub failed: bool,
}

#[derive(Serialize)]
struct Report {
    path: String,
    kind: &'static str,
    entries: Vec<EntryView>,
    environments: Vec<EnvView>,
    refused: Vec<Refused>,
    warnings: Vec<WarningView>,
    /// The server's answers, with `--server`.
    #[serde(skip_serializing_if = "Option::is_none")]
    references: Option<Vec<Checked>>,
    /// What only the sync checks.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    not_checked: Vec<String>,
    failed: bool,
}

#[derive(Serialize)]
struct EntryView {
    kind: &'static str,
    name: String,
    path: String,
}

#[derive(Serialize)]
struct EnvView {
    name: String,
    path: String,
}

#[derive(Serialize)]
struct Refused {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    reason: String,
}

#[derive(Serialize)]
struct WarningView {
    path: String,
    message: String,
}

/// One reference and the server's answer.
#[derive(Clone, Serialize)]
struct Checked {
    path: String,
    kind: &'static str,
    reference: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct Ask<'a> {
    kind: EntryKind,
    reference: &'a str,
}

#[derive(Serialize)]
struct AskBody<'a> {
    references: Vec<Ask<'a>>,
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

fn word(kind: EntryKind) -> &'static str {
    match kind {
        EntryKind::McpServer => "MCP server",
        EntryKind::A2aAgent => "A2A agent",
        EntryKind::Skill => "skill",
        EntryKind::Plugin => "plugin",
        EntryKind::Prompt => "prompt",
        EntryKind::Instruction => "instruction",
        EntryKind::Toolkit => "toolkit",
    }
}

/// Every reference the check found, with the file it is in: toolkits'
/// members not in the same folder, and environments' entries.
fn references(check: &SourceCheck) -> Vec<(String, EntryKind, EntryRef)> {
    let local = |kind: EntryKind, r: &EntryRef| {
        r.source.is_none()
            && check
                .entries
                .iter()
                .any(|e| e.kind == kind && e.name == r.name)
    };
    let mut out = Vec::new();
    for e in &check.entries {
        if let EntrySpec::Toolkit(spec) = &e.spec {
            for (kind, r) in spec.references() {
                // A bare name is bound to the toolkit's own source first
                // (D187), which this folder is.
                if !local(kind, r) {
                    out.push((e.path.clone(), kind, r.clone()));
                }
            }
        }
    }
    for (path, doc) in &check.environments {
        let mut push = |kind, r: &EntryRef| out.push((path.clone(), kind, r.clone()));
        for s in &doc.mcp_servers {
            push(EntryKind::McpServer, &s.server);
        }
        for (kind, refs) in [
            (EntryKind::A2aAgent, &doc.a2a_agents),
            (EntryKind::Skill, &doc.skills),
            (EntryKind::Plugin, &doc.plugins),
            (EntryKind::Prompt, &doc.prompts),
            (EntryKind::Instruction, &doc.instructions),
            (EntryKind::Toolkit, &doc.toolkits),
        ] {
            for r in refs {
                push(kind, r);
            }
        }
    }
    out
}

/// `sekisho check`.
pub async fn check(ctx: &Context<'_>, args: &CheckArgs) -> Result<CheckOutput, CliError> {
    let base = if args.path.is_absolute() {
        args.path.clone()
    } else {
        ctx.folder.join(&args.path)
    };
    let root = match &args.folder {
        None => base,
        Some(f) => {
            let folder = Folder::parse(f).map_err(|e| CliError::usage(e.to_string()))?;
            let mut root = base;
            root.extend(folder.as_str().split('/').filter(|s| !s.is_empty()));
            root
        }
    };
    let found = check_source(args.kind, &root).map_err(|e| match e {
        sekisho_catalog::check::CheckError::Missing {} => CliError::usage(format!(
            "{} doesn't exist or isn't a folder",
            root.display()
        )),
        other => CliError::error(other.to_string()),
    })?;

    let mut report = Report {
        path: root.display().to_string(),
        kind: args.kind.as_str(),
        entries: found
            .entries
            .iter()
            .map(|e| EntryView {
                kind: word(e.kind),
                name: e.name.to_string(),
                path: e.path.clone(),
            })
            .collect(),
        environments: found
            .environments
            .iter()
            .map(|(path, doc)| EnvView {
                name: doc.name.to_string(),
                path: path.clone(),
            })
            .collect(),
        refused: found
            .refused
            .iter()
            .map(|r| Refused {
                path: r.path.clone(),
                kind: r.kind.map(word),
                name: r.name.clone(),
                reason: r.reason.clone(),
            })
            .collect(),
        warnings: found
            .warnings
            .iter()
            .map(|w| WarningView {
                path: w.path.clone(),
                message: w.message.clone(),
            })
            .collect(),
        references: None,
        not_checked: Vec::new(),
        failed: false,
    };
    let images = found.entries.iter().any(|e| {
        matches!(
            &e.spec,
            EntrySpec::McpServer(s) if matches!(s.runtime, McpRuntime::Container { .. })
        )
    });
    if images {
        report
            .not_checked
            .push("container image tags are resolved to digests at sync".into());
    }
    if found.entries.iter().any(|e| e.kind == EntryKind::A2aAgent) {
        report
            .not_checked
            .push("A2A agents' cards are fetched and pinned at sync".into());
    }

    if args.server {
        let refs = references(&found);
        let mut checked = Vec::with_capacity(refs.len());
        if !refs.is_empty() {
            let (server, credential) = ctx.caller().await?;
            let texts: Vec<String> = refs.iter().map(|(_, _, r)| r.to_string()).collect();
            for (chunk, texts) in refs.chunks(BATCH).zip(texts.chunks(BATCH)) {
                let body = AskBody {
                    references: chunk
                        .iter()
                        .zip(texts)
                        .map(|((_, kind, _), text)| Ask {
                            kind: *kind,
                            reference: text,
                        })
                        .collect(),
                };
                let answers: Vec<Answer> = server
                    .post_json("/api/v1/check/references", &body, Some(&credential))
                    .await
                    .map_err(|e| CliError::error(e.to_string()))?;
                for (((path, kind, _), text), answer) in chunk.iter().zip(texts).zip(answers) {
                    checked.push(Checked {
                        path: path.clone(),
                        kind: word(*kind),
                        reference: text.clone(),
                        source: answer.source,
                        name: answer.name,
                        error: answer.error,
                    });
                }
            }
        }
        report.references = Some(checked);
    }

    let bad_references = report
        .references
        .iter()
        .flatten()
        .filter(|c| c.error.is_some())
        .count();
    report.failed = !report.refused.is_empty() || bad_references > 0;

    if args.json {
        let text = serde_json::to_string_pretty(&report).expect("the report serializes") + "\n";
        return Ok(CheckOutput {
            text,
            failed: report.failed,
        });
    }
    Ok(CheckOutput {
        text: render(&report, args.kind, bad_references),
        failed: report.failed,
    })
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn render(r: &Report, kind: SourceKind, bad_references: usize) -> String {
    let mut out = String::new();
    let found = if kind == SourceKind::Environments {
        plural(r.environments.len(), "environment", "environments")
    } else {
        plural(r.entries.len(), "entry", "entries")
    };
    let _ = writeln!(
        out,
        "Checked {} as a {} source: {found}, {} refused, {}.",
        r.path,
        r.kind,
        r.refused.len(),
        plural(r.warnings.len(), "warning", "warnings")
    );
    for e in &r.entries {
        let _ = writeln!(out, "  {} {} ({})", e.kind, e.name, e.path);
    }
    for e in &r.environments {
        let _ = writeln!(out, "  environment {} ({})", e.name, e.path);
    }
    if !r.refused.is_empty() {
        let _ = writeln!(out, "Refused:");
        for f in &r.refused {
            let what = match (&f.kind, &f.name) {
                (Some(k), Some(n)) => format!(" {k} {n}:"),
                (None, Some(n)) => format!(" {n}:"),
                _ => String::new(),
            };
            let _ = writeln!(out, "  {}:{what} {}", f.path, f.reason);
        }
    }
    if !r.warnings.is_empty() {
        let _ = writeln!(out, "Warnings:");
        for w in &r.warnings {
            let _ = writeln!(out, "  {}: {}", w.path, w.message);
        }
    }
    if let Some(checked) = &r.references {
        let _ = writeln!(
            out,
            "References: {} checked with the server, {} not found or not one entry.",
            checked.len(),
            bad_references
        );
        for c in checked.iter().filter(|c| c.error.is_some()) {
            let _ = writeln!(
                out,
                "  {}: {} {}: {}",
                c.path,
                c.kind,
                c.reference,
                c.error.as_deref().unwrap_or_default()
            );
        }
    }
    for n in &r.not_checked {
        let _ = writeln!(out, "Not checked here: {n}.");
    }
    out
}
