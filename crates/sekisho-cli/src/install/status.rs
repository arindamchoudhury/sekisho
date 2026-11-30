//! What `sekisho status` reads on the machine alone (plan 4, Task 10):
//! drift against the lock (D203) and what the other scope adds (D214).

use std::collections::BTreeSet;

use sekisho_catalog::model::sha256_hex;

use super::files::{self, Disk};
use super::lock::Lock;
use super::plan::{abs, layered, value_sha, what_file};
use super::{Layered, Scope, merge};
use crate::adapters::{self, Adapter, Tool};
use crate::output::CliError;

/// A file or key Sekisho wrote that isn't as it left it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drift {
    pub tool: Tool,
    pub what: String,
    /// Edited since Sekisho wrote it, or gone.
    pub missing: bool,
}

/// Each file and key of the scope's lock whose content differs from what
/// was written (a hand edit) or that is gone, once each.
pub fn drift(scope: &Scope) -> Result<Vec<Drift>, CliError> {
    let lock = scope.read_lock()?;
    let scope = &scope.as_installed(&lock);
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for l in &lock.files {
        if !seen.insert((l.root, l.path.to_string())) {
            continue;
        }
        let Some(root) = scope.root(l.root) else {
            continue;
        };
        let what = what_file(scope, l.root, &l.path);
        match files::read(&abs(&root, &l.path)).map_err(|e| CliError::error(e.to_string()))? {
            Disk::Missing => out.push(Drift {
                tool: l.tool,
                what,
                missing: true,
            }),
            Disk::File(bytes) if sha256_hex(&bytes) != l.sha256 => out.push(Drift {
                tool: l.tool,
                what,
                missing: false,
            }),
            _ => {}
        }
    }
    let mut seen = BTreeSet::new();
    for l in &lock.keys {
        if !seen.insert((l.root, l.file.to_string(), l.key.clone())) {
            continue;
        }
        let Some(root) = scope.root(l.root) else {
            continue;
        };
        let what = format!(
            "{} {}",
            what_file(scope, l.root, &l.file),
            merge::show_key(&l.key)
        );
        let text = std::fs::read_to_string(abs(&root, &l.file)).ok();
        let value = text
            .as_deref()
            .and_then(|t| merge::get(l.format, t, &l.key).ok().flatten());
        match value {
            None => out.push(Drift {
                tool: l.tool,
                what,
                missing: true,
            }),
            Some(v) if value_sha(&v) != l.sha256 => out.push(Drift {
                tool: l.tool,
                what,
                missing: false,
            }),
            _ => {}
        }
    }
    Ok(out)
}

/// The tools the scope's lock installs for, as adapters.
pub fn installed_adapters(lock: &Lock) -> Vec<&'static dyn Adapter> {
    let tools: BTreeSet<Tool> = lock
        .environments
        .values()
        .flat_map(|e| e.tools.keys().copied())
        .collect();
    adapters::all()
        .into_iter()
        .filter(|a| tools.contains(&a.tool()))
        .collect()
}

/// What a session in the scope also gets from the other scope's install,
/// and whose copy of a shared name it uses (D214).
pub fn layered_here(scope: &Scope) -> Result<Vec<Layered>, CliError> {
    let lock = scope.read_lock()?;
    let adapters = installed_adapters(&lock);
    layered(scope, &lock, &adapters).map_err(|e| CliError::error(e.to_string()))
}
