//! The lock file (D201): `.sekisho/lock.json` in a project folder,
//! `<config dir>/global/lock.json` globally; one per scope whatever the
//! number of environments. [`installed`] gives only the part `sekisho env
//! list` shows:
//!
//! ```json
//! {"version": 1,
//!  "environments": {"<env>": {...}, ...},
//!  "models": {"<tool>": "<env>", ...}}
//! ```
//!
//! `environments` holds every environment installed in the scope (D215);
//! `models` each tool's model environment (D216), tools named as
//! `Tool::as_str` spells them (`claude-code`, `codex`, …). The rest is
//! [`Lock`]: per tool each whole file with its SHA-256 and each key Sekisho
//! owns in a shared file with the SHA-256 of the value it wrote, each with
//! the environments that deliver it.
//!
//! Every lock is signed (D236): `mac` is HMAC-SHA256, in hex, over the lock
//! as written without it, keyed by [`LockKey`], 32 random bytes in
//! Sekisho's config folder. A lock this machine didn't write, which a
//! repository or a copied folder can carry, fails the check and is never
//! acted on: `uninstall`, `status` and `run` refuse it, and `use` starts
//! afresh, asking about the files in its way.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use sekisho_catalog::names::{EntryKind, EntryName, SourceName};
use serde::{Deserialize, Serialize};

use sha2::{Digest, Sha256};

use super::scope::ToolHomes;
use crate::adapters::{Format, Origin, RelPath, Root, RunSpec, Tool};
use crate::output::{CliError, Exit};

/// HMAC-SHA256 (RFC 2104).
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.map(|b| b ^ byte);
    let mut inner = Sha256::new();
    inner.update(pad(0x36));
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(pad(0x5c));
    outer.update(inner);
    let mut out = [0u8; 32];
    out.copy_from_slice(&outer.finalize());
    out
}

/// This machine's key for signing its locks (D236): `lock.key` in
/// Sekisho's config folder, made the first time (0600 on Unix).
#[derive(Clone)]
pub struct LockKey(pub(crate) [u8; 32]);

impl std::fmt::Debug for LockKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LockKey(..)")
    }
}

impl LockKey {
    pub fn load_or_create(config: &Path) -> Result<Self, CliError> {
        let path = config.join("lock.key");
        let failed =
            |e: std::io::Error| CliError::error(format!("can't use {}: {e}", path.display()));
        let parse = |text: &str| -> Option<[u8; 32]> {
            let text = text.trim();
            if text.len() != 64 {
                return None;
            }
            let mut out = [0u8; 32];
            for (i, byte) in out.iter_mut().enumerate() {
                *byte = u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()?;
            }
            Some(out)
        };
        let not_a_key = || CliError::error(format!("{} isn't a Sekisho lock key", path.display()));
        match std::fs::read_to_string(&path) {
            Ok(text) => return parse(&text).map(Self).ok_or_else(not_a_key),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(failed(e)),
        }
        std::fs::create_dir_all(config).map_err(failed)?;
        let key: [u8; 32] = sekisho_core::keys::random_bytes();
        let text: String = key.iter().map(|b| format!("{b:02x}")).collect();
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(mut f) => {
                use std::io::Write as _;
                f.write_all(text.as_bytes()).map_err(failed)?;
                f.sync_all().map_err(failed)?;
                Ok(Self(key))
            }
            // Another sekisho made it first: theirs is the key.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let text = std::fs::read_to_string(&path).map_err(failed)?;
                parse(&text).map(Self).ok_or_else(not_a_key)
            }
            Err(e) => Err(failed(e)),
        }
    }
}

/// A project folder's lock file.
pub fn project_lock(folder: &Path) -> PathBuf {
    folder.join(".sekisho").join("lock.json")
}

/// What a lock says is installed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Installed {
    /// The environments installed, by name.
    pub environments: Vec<String>,
    /// Each tool's model environment.
    pub models: BTreeMap<String, String>,
}

impl Installed {
    pub fn has(&self, environment: &str) -> bool {
        self.environments.iter().any(|e| e == environment)
    }

    /// The tools that take their models from `environment`, sorted.
    pub fn model_tools(&self, environment: &str) -> Vec<String> {
        self.models
            .iter()
            .filter(|(_, env)| *env == environment)
            .map(|(tool, _)| tool.clone())
            .collect()
    }
}

/// What the lock at `path` says is installed; nothing when there is no
/// lock, or one this machine didn't write (D236). A lock that can't be read
/// is an error naming it.
pub fn installed(path: &Path, key: &LockKey) -> Result<Installed, CliError> {
    let (lock, _) = Lock::read_or_fresh(path, key)?;
    Ok(Installed {
        environments: lock.environments.into_keys().collect(),
        models: lock.models,
    })
}

/// The lock's format version.
pub const VERSION: u32 = 1;

/// A scope's whole lock.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Lock {
    pub version: u32,
    #[serde(default)]
    pub environments: BTreeMap<String, EnvLock>,
    /// Each tool's model environment (D216).
    #[serde(default)]
    pub models: BTreeMap<String, String>,
    #[serde(default)]
    pub files: Vec<FileLock>,
    #[serde(default)]
    pub keys: Vec<KeyLock>,
    /// The home each tool had when its files here were written (D245),
    /// since its variable can move it later. A tool without one was
    /// installed in its default home: before locks said so, every install
    /// was.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub homes: BTreeMap<Tool, PathBuf>,
    /// HMAC-SHA256 in hex over the lock without it (D236).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
}

/// One installed environment.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EnvLock {
    /// The delivery document's revision.
    pub revision: String,
    /// When it was first installed, as a count: the earliest takes the
    /// models when the model environment goes (D216).
    pub order: u64,
    pub entries: Vec<EntryLock>,
    /// Per tool it was installed for: its model settings, written only
    /// while it is the tool's model environment and kept here so another
    /// environment's uninstall can hand the models to it offline.
    pub tools: BTreeMap<Tool, ToolLock>,
}

/// A delivered catalog entry at its revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryLock {
    pub kind: EntryKind,
    pub source: SourceName,
    pub name: EntryName,
    pub commit: String,
    pub digest: String,
}

/// One environment's model settings for one tool, and how `sekisho run`
/// starts the tool (Task 7).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolLock {
    #[serde(default)]
    pub model_files: Vec<StoredFile>,
    #[serde(default)]
    pub model_keys: Vec<StoredKey>,
    #[serde(default)]
    pub run: Option<RunSpec>,
    /// Bytes of instructions every session loads from the environment
    /// (D221).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub always_loaded: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// A model settings file, kept whole: never a secret (Global Constraints).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredFile {
    pub root: Root,
    pub path: RelPath,
    /// Base64.
    pub content: String,
    pub executable: bool,
}

/// A model settings key, kept whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoredKey {
    pub root: Root,
    pub file: RelPath,
    pub format: Format,
    pub key: Vec<String>,
    pub value: serde_json::Value,
}

/// A whole file Sekisho wrote for a tool.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileLock {
    pub tool: Tool,
    pub root: Root,
    pub path: RelPath,
    pub sha256: String,
    pub origin: Origin,
    /// The environments that deliver it, in install order.
    pub envs: Vec<String>,
}

/// A key Sekisho owns in a shared file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyLock {
    pub tool: Tool,
    pub root: Root,
    pub file: RelPath,
    pub format: Format,
    pub key: Vec<String>,
    /// Of the value's canonical JSON.
    pub sha256: String,
    pub origin: Origin,
    pub envs: Vec<String>,
    /// Sekisho made the file, so it goes when nothing is left in it.
    pub created_file: bool,
}

impl Lock {
    /// The lock at `path`, checked against `key`; an empty one when there
    /// is none, and a refusal for one this machine didn't write (D236).
    pub fn read(path: &Path, key: &LockKey) -> Result<Lock, CliError> {
        match Self::read_or_fresh(path, key)? {
            (lock, false) => Ok(lock),
            (_, true) => Err(Self::foreign(path)),
        }
    }

    /// [`Lock::read`], but a lock this machine didn't write gives an empty
    /// one and `true`, for `use` to start afresh.
    pub fn read_or_fresh(path: &Path, key: &LockKey) -> Result<(Lock, bool), CliError> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Lock::empty(), false));
            }
            Err(e) => {
                return Err(CliError::error(format!(
                    "can't read {}: {e}",
                    path.display()
                )));
            }
        };
        let lock: Lock = serde_json::from_slice(&bytes).map_err(|e| {
            CliError::error(format!("{} isn't a Sekisho lock file: {e}", path.display()))
        })?;
        if lock.version != VERSION {
            return Err(CliError::error(format!(
                "{} is a version {} lock; this sekisho reads version {VERSION}",
                path.display(),
                lock.version
            )));
        }
        if !lock.verifies(key) {
            return Ok((Lock::empty(), true));
        }
        Ok((Lock { mac: None, ..lock }, false))
    }

    /// The refusal of a lock this machine didn't write.
    pub fn foreign(path: &Path) -> CliError {
        CliError::new(
            Exit::Refused,
            format!(
                "{} wasn't written by sekisho on this machine, so it isn't trusted \
                 (a repository or a copied folder can carry one)",
                path.display()
            ),
        )
        .with_hint(
            "remove it, then run `sekisho use <env>` again: it asks before changing files in its way",
        )
    }

    fn empty() -> Lock {
        Lock {
            version: VERSION,
            ..Lock::default()
        }
    }

    fn mac_for(&self, key: &LockKey) -> String {
        let body = Lock {
            mac: None,
            ..self.clone()
        }
        .to_bytes();
        hmac_sha256(&key.0, &body)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn verifies(&self, key: &LockKey) -> bool {
        let Some(mac) = &self.mac else {
            return false;
        };
        let want = self.mac_for(key);
        // In constant time.
        want.len() == mac.len()
            && want
                .bytes()
                .zip(mac.bytes())
                .fold(0u8, |acc, (a, b)| acc | (a ^ b))
                == 0
    }

    /// The lock as written, signed with `key` (D236).
    pub fn signed_bytes(&self, key: &LockKey) -> Vec<u8> {
        Lock {
            mac: Some(self.mac_for(key)),
            ..self.clone()
        }
        .to_bytes()
    }

    /// The lock as written: pretty JSON with a final newline.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = serde_json::to_vec_pretty(self).expect("locks serialize");
        out.push(b'\n');
        out
    }

    pub fn is_empty(&self) -> bool {
        self.environments.is_empty() && self.files.is_empty() && self.keys.is_empty()
    }

    /// Whether anything here moves with `tool`'s home: what is in it, and
    /// Claude Code's `.claude.json`, which is in the person's home until
    /// `CLAUDE_CONFIG_DIR` is set.
    pub fn uses_home(&self, tool: Tool) -> bool {
        let moves = |owner: Tool, root: Root| {
            root == Root::ToolHome(tool)
                || (root == Root::UserHome && owner == tool && tool == Tool::ClaudeCode)
        };
        self.files.iter().any(|f| moves(f.tool, f.root))
            || self.keys.iter().any(|k| moves(k.tool, k.root))
            || self
                .environments
                .values()
                .flat_map(|e| &e.tools)
                .any(|(owner, t)| {
                    t.model_files.iter().any(|f| moves(*owner, f.root))
                        || t.model_keys.iter().any(|k| moves(*owner, k.root))
                })
    }

    /// Records the homes of the tools just `installed`, and drops those
    /// nothing here moves with any more.
    pub fn record_homes(&mut self, homes: &ToolHomes, installed: &[Tool]) {
        for tool in Tool::ALL {
            if !self.uses_home(tool) {
                self.homes.remove(&tool);
            } else if installed.contains(&tool) {
                self.homes.insert(tool, homes.get(tool).to_path_buf());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// RFC 4231's test cases 1 and 2.
    #[test]
    fn hmac_sha256_matches_rfc_4231() {
        assert_eq!(
            hex(&hmac_sha256(&[0x0b; 20], b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    /// The key is made once, kept private, and read back the same; a lock
    /// signed with it verifies, and any change or another key doesn't.
    #[test]
    fn locks_verify_only_with_this_machines_key() {
        let tmp = tempfile::tempdir().unwrap();
        let key = LockKey::load_or_create(tmp.path()).unwrap();
        assert_eq!(LockKey::load_or_create(tmp.path()).unwrap().0, key.0);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(tmp.path().join("lock.key"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let mut lock = Lock {
            version: VERSION,
            ..Lock::default()
        };
        lock.models.insert("codex".into(), "pay".into());
        let path = tmp.path().join("lock.json");
        std::fs::write(&path, lock.signed_bytes(&key)).unwrap();
        assert_eq!(Lock::read(&path, &key).unwrap().models, lock.models);

        let other = LockKey::load_or_create(&tmp.path().join("other")).unwrap();
        assert_eq!(
            Lock::read(&path, &other).unwrap_err().exit,
            crate::output::Exit::Refused
        );
        let (fresh, foreign) = Lock::read_or_fresh(&path, &other).unwrap();
        assert!(foreign && fresh.models.is_empty());

        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("pay", "ops");
        std::fs::write(&path, text).unwrap();
        assert!(Lock::read(&path, &key).is_err());
        // No lock at all is simply empty.
        let none = tmp.path().join("none.json");
        assert!(Lock::read(&none, &key).unwrap().is_empty());
    }
}
