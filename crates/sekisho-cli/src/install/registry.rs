//! The scopes installed on this machine (D237): `<config dir>/scopes.json`
//! lists the project folders that hold a lock, so a file or key in a
//! tool's home or the person's home, which several scopes can deliver (a
//! Codex profile, Kilo CLI's global providers), is removed only once no
//! other scope's lock still holds it. The global scope always counts.
//!
//! ```json
//! {"projects": ["/work/app", "/work/api"]}
//! ```

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::files::write_atomic;
use super::scope::Scope;
use crate::adapters::{RelPath, Root};

#[derive(Default, Serialize, Deserialize)]
struct Registry {
    #[serde(default)]
    projects: BTreeSet<PathBuf>,
}

fn path(config: &Path) -> PathBuf {
    config.join("scopes.json")
}

fn read(config: &Path) -> Registry {
    std::fs::read(path(config))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// A folder as the registry keeps it: canonical where it exists.
fn canonical(folder: &Path) -> PathBuf {
    std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf())
}

/// Records whether `project` holds a lock now. A registry that can't be
/// written is a warning's matter for the caller, never a failed install.
pub fn record(config: &Path, project: &Path, holds: bool) -> std::io::Result<()> {
    let mut r = read(config);
    let folder = canonical(project);
    let changed = if holds {
        r.projects.insert(folder)
    } else {
        r.projects.remove(&folder)
    };
    if !changed {
        return Ok(());
    }
    let mut bytes = serde_json::to_vec_pretty(&r).expect("registries serialize");
    bytes.push(b'\n');
    write_atomic(&path(config), &bytes, false).map_err(|e| std::io::Error::other(e.to_string()))
}

/// What the other scopes on this machine hold outside their own folders:
/// absolute file paths, and (file, key) pairs. Locks this machine didn't
/// write, and folders gone since, are skipped.
#[derive(Default)]
pub struct HeldElsewhere {
    pub files: HashSet<PathBuf>,
    pub keys: HashSet<(PathBuf, Vec<String>)>,
}

/// The roots another scope's lock can share with this one: a tool's home
/// and the person's home. A project's own folder and its `.sekisho/` are
/// its alone.
fn shared_root(root: Root) -> bool {
    matches!(root, Root::ToolHome(_) | Root::UserHome)
}

fn abs(root: &Path, rel: &RelPath) -> PathBuf {
    let mut p = root.to_path_buf();
    for segment in rel.segments() {
        p.push(segment);
    }
    p
}

pub fn held_elsewhere(scope: &Scope) -> HeldElsewhere {
    let mut out = HeldElsewhere::default();
    let here = scope.project_folder().map(canonical);
    let mut others: Vec<Scope> = Vec::new();
    if scope.project_folder().is_some() {
        others.push(Scope::global(scope.config_dir(), scope.homes().clone()));
    }
    for project in read(scope.config_dir()).projects {
        if Some(&project) == here.as_ref() || !project.is_dir() {
            continue;
        }
        others.push(Scope::project(
            &project,
            scope.config_dir(),
            scope.homes().clone(),
        ));
    }
    for other in others {
        let Ok(lock) = other.read_lock() else {
            continue;
        };
        let other = other.as_installed(&lock);
        for f in lock.files.iter().filter(|f| shared_root(f.root)) {
            if let Some(dir) = other.root(f.root) {
                out.files.insert(abs(&dir, &f.path));
            }
        }
        for k in lock.keys.iter().filter(|k| shared_root(k.root)) {
            if let Some(dir) = other.root(k.root) {
                out.keys.insert((abs(&dir, &k.file), k.key.clone()));
            }
        }
    }
    out
}
