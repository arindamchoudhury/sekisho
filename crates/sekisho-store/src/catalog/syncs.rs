//! Recording a sync and applying one.

use std::collections::HashSet;

use base64::Engine;
use sekisho_catalog::model::{EntrySpec, ObotVmcp, Refusal, Warning};
use sekisho_catalog::names::{EntryKind, EntryName, SourceKind, SourceName};
use sekisho_core::audit::{AuditContext, Outcome, Target, listed_within};
use sekisho_core::secret_box::SecretBox;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use super::git_mode::git_mode_target;
use super::sources::{open_token, source_target};
use super::{
    Applied, EntryKey, SyncOutcome, SyncOutcomeKind, SyncRecord, SyncReport, entry_kind,
    entry_name, source_kind, source_name,
};
use super::{holders, toolkits};
use crate::audit::change::{CommitRecord, change_event, entry_path};
use crate::audit::record as audit_record;
use crate::error::bad_column;
use crate::notify::{ChangeKind, notify};
use crate::tool_grants::record_a2a_gone_stale;
use crate::{Result, Store, StoreError};

/// A stored error is cut to this many bytes.
const MAX_ERROR: usize = 2048;
/// How many bytes of JSON each list of paths in an apply's `details` takes
/// at most: the three and their counts fit it.
const APPLIED_LIST_MAX_BYTES: usize = 1_024;
/// The same for each of the two lists in `git_mode.applied`'s.
const GIT_MODE_LIST_MAX_BYTES: usize = 1_536;
const REDACTED: &str = "[redacted]";

/// The report kept with a sync.
#[derive(Default, Serialize, Deserialize)]
struct StoredReport {
    #[serde(default)]
    new: Vec<(EntryKind, EntryName)>,
    #[serde(default)]
    updated: Vec<(EntryKind, EntryName)>,
    #[serde(default)]
    unchanged: Vec<(EntryKind, EntryName)>,
    #[serde(default)]
    missing: Vec<(EntryKind, EntryName)>,
    #[serde(default)]
    refused: Vec<Refusal>,
    #[serde(default)]
    warnings: Vec<Warning>,
    #[serde(default)]
    vmcps: Vec<ObotVmcp>,
    #[serde(default)]
    environments: serde_json::Value,
}

/// Removes every form of a source's token from text: the token itself and
/// the `Authorization: Basic` value made from it (D165).
struct Redactor(Vec<String>);

impl Redactor {
    fn new(username: Option<&str>, token: Option<&str>) -> Self {
        let mut secrets = Vec::new();
        if let Some(token) = token.filter(|t| !t.is_empty()) {
            let user = username.unwrap_or("x-access-token");
            let engine = base64::engine::general_purpose::STANDARD;
            secrets.push(engine.encode(format!("{user}:{token}")));
            secrets.push(token.to_owned());
        }
        Self(secrets)
    }

    fn clean(&self, text: &str) -> String {
        self.0.iter().fold(text.to_owned(), |t, secret| {
            t.replace(secret.as_str(), REDACTED)
        })
    }

    /// Cleans every string in a JSON document.
    fn clean_json(&self, value: serde_json::Value) -> serde_json::Value {
        use serde_json::Value;
        match value {
            Value::String(s) => Value::String(self.clean(&s)),
            Value::Array(items) => {
                Value::Array(items.into_iter().map(|v| self.clean_json(v)).collect())
            }
            Value::Object(map) => Value::Object(
                map.into_iter()
                    .map(|(k, v)| (self.clean(&k), self.clean_json(v)))
                    .collect(),
            ),
            other => other,
        }
    }
}

/// Cuts text to `max` bytes at a character boundary.
fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

impl Store {
    /// Records a sync of `name` and makes its next one due at
    /// `next_sync_at`, releasing the claim. A successful sync's entries,
    /// revisions and files are stored; a source's first is applied at once.
    /// The source's token never reaches the stored error or report.
    pub async fn record_sync(
        &self,
        secret_box: &SecretBox,
        name: &SourceName,
        record: SyncRecord,
        next_sync_at: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<SyncReport> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "select id, kind, username, sealed_token, applied_commit, updated_at \
             from catalog_sources where name = $1 for update",
        )
        .bind(name.as_str())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;
        let source_id: Uuid = row.try_get("id")?;
        let username: Option<String> = row.try_get("username")?;
        let token = open_token(secret_box, row.try_get("sealed_token")?)?;
        let was: Option<String> = row.try_get("applied_commit")?;
        let first = was.is_none();
        let redact = Redactor::new(username.as_deref(), token.as_deref());

        // A sync that read the source's settings before they last changed
        // read another URL, ref or folder: kept as failed, never applied.
        // Both times are the database's, so clocks can't disagree.
        let changed: OffsetDateTime = row.try_get("updated_at")?;
        let stale = record.settings_at.is_some_and(|read| read != changed);
        let outcome = match record.outcome {
            SyncOutcome::Ok(_) | SyncOutcome::Unchanged if stale => SyncOutcome::Failed(
                "the source's settings changed during the sync; the next sync reads it as \
                     it is now"
                    .to_owned(),
            ),
            other => other,
        };
        let (outcome, error, found) = match outcome {
            SyncOutcome::Ok(found) => (SyncOutcomeKind::Ok, None, Some(found)),
            SyncOutcome::Unchanged => (SyncOutcomeKind::Unchanged, None, None),
            SyncOutcome::Failed(message) => (
                SyncOutcomeKind::Failed,
                Some(cut(&redact.clean(&message), MAX_ERROR)),
                None,
            ),
        };
        let commit = record.commit.map(|c| redact.clean(&c));
        let sync_id: Uuid = sqlx::query_scalar(
            "insert into catalog_syncs (source_id, started_at, finished_at, commit, outcome, error) \
             values ($1, $2, $3, $4, $5, $6) returning id",
        )
        .bind(source_id)
        .bind(record.started_at)
        .bind(record.finished_at)
        .bind(&commit)
        .bind(outcome.as_str())
        .bind(&error)
        .fetch_one(&mut *tx)
        .await?;

        let mut report = StoredReport::default();
        let mut applied = false;
        if let Some(mut found) = found {
            holders::lock(&mut tx).await?;
            let commit = commit.clone().unwrap_or_default();
            let mut seen = HashSet::new();
            // Toolkits last, so their references can name this sync's
            // entries.
            let (toolkits, others): (Vec<_>, Vec<_>) = found
                .entries
                .iter()
                .partition(|e| e.kind == EntryKind::Toolkit);
            for entry in others.into_iter().chain(toolkits) {
                if let Some(reason) = holders::refusal(
                    &mut tx,
                    source_id,
                    entry.kind,
                    entry.name.as_str(),
                    &entry.spec,
                )
                .await?
                {
                    found.refused.push(Refusal {
                        path: entry.path.clone(),
                        kind: Some(entry.kind),
                        name: Some(entry.name.to_string()),
                        reason,
                    });
                    continue;
                }
                let mut bindings = None;
                if let EntrySpec::Toolkit(spec) = &entry.spec
                    && !toolkits::revision_exists(
                        &mut tx,
                        source_id,
                        entry.name.as_str(),
                        &entry.digest,
                    )
                    .await?
                {
                    match toolkits::bind(&mut tx, source_id, spec).await? {
                        Ok(bound) => bindings = Some(bound),
                        Err(reason) => {
                            found.refused.push(Refusal {
                                path: entry.path.clone(),
                                kind: Some(entry.kind),
                                name: Some(entry.name.to_string()),
                                reason,
                            });
                            continue;
                        }
                    }
                }
                seen.insert((entry.kind, entry.name.to_string()));
                let (change, revision) =
                    store_entry(&mut tx, source_id, sync_id, &commit, entry).await?;
                if let (Some(bindings), Some(revision)) = (bindings, revision) {
                    toolkits::store_bindings(&mut tx, revision, &bindings).await?;
                }
                let into = match change {
                    Change::New => &mut report.new,
                    Change::Updated => &mut report.updated,
                    Change::Unchanged => &mut report.unchanged,
                };
                into.push((entry.kind, entry.name.clone()));
            }
            let refused: HashSet<(EntryKind, String)> = found
                .refused
                .iter()
                .filter_map(|r| Some((r.kind?, r.name.clone()?)))
                .collect();
            let refused_paths: HashSet<&str> = found
                .refused
                .iter()
                .filter(|r| r.name.is_none())
                .map(|r| r.path.as_str())
                .collect();
            let rows = sqlx::query(
                "select kind, name, path from catalog_entries where source_id = $1 \
                 order by kind, name",
            )
            .bind(source_id)
            .fetch_all(&mut *tx)
            .await?;
            for row in rows {
                let kind = entry_kind(&row.try_get::<String, _>("kind")?)?;
                let name: String = row.try_get("name")?;
                let path: String = row.try_get("path")?;
                let key = (kind, name.clone());
                if !seen.contains(&key)
                    && !refused.contains(&key)
                    && !refused_paths.contains(path.as_str())
                {
                    report.missing.push((kind, entry_name(&name)?));
                }
            }
            report.refused = found.refused;
            report.warnings = found.warnings;
            report.vmcps = found.vmcps;
            report.environments = found.environments;
        }
        let stored = redact.clean_json(serde_json::to_value(&report).expect("reports serialise"));
        sqlx::query("update catalog_syncs set report = $2 where id = $1")
            .bind(sync_id)
            .bind(&stored)
            .execute(&mut *tx)
            .await?;
        // Git mode's syncs apply themselves: each new commit is applied
        // (D175).
        let environments = row.try_get::<String, _>("kind")? == "environments";
        if outcome == SyncOutcomeKind::Ok && !environments {
            let target = source_target(source_id, name);
            record_synced(&mut tx, ctx, target, source_id, sync_id, &stored).await?;
        }
        if outcome == SyncOutcomeKind::Ok && (first || environments) {
            apply_in(&mut tx, source_id, sync_id, record.finished_at, ctx).await?;
            applied = true;
        }
        if outcome == SyncOutcomeKind::Ok && environments {
            // Its environments were saved, each with its own records, before
            // this: a sync that failed in between left theirs alone.
            let event = change_event(
                ctx,
                "git_mode.applied",
                git_mode_target(source_id),
                Some(&CommitRecord::new(was.as_deref())),
                Some(&CommitRecord::new(commit.as_deref())),
                OffsetDateTime::now_utc(),
            )
            .with_details(git_mode_applied(&stored["environments"]));
            audit_record(&mut tx, &event).await?;
        }
        sqlx::query(
            "update catalog_sources set next_sync_at = $2, claimed_until = null where id = $1",
        )
        .bind(source_id)
        .bind(next_sync_at)
        .execute(&mut *tx)
        .await?;
        if applied {
            crate::mcp::prune(&mut tx, ctx, OffsetDateTime::now_utc()).await?;
        }
        notify(&mut tx, ChangeKind::Catalog).await?;
        if applied {
            notify(&mut tx, ChangeKind::Environments).await?;
        }
        tx.commit().await?;

        let report: StoredReport = serde_json::from_value(stored).unwrap_or_default();
        Ok(SyncReport {
            id: sync_id,
            started_at: record.started_at,
            finished_at: record.finished_at,
            commit,
            outcome,
            error,
            new: report.new,
            updated: report.updated,
            unchanged: report.unchanged,
            missing: report.missing,
            refused: report.refused,
            warnings: report.warnings,
            vmcps: report.vmcps,
            environments: report.environments,
            applied,
        })
    }

    /// The Obot virtual servers in the latest applied sync of `name`: what
    /// environments may be made from. Empty before the first apply.
    pub async fn applied_vmcps(&self, name: &SourceName) -> Result<Vec<ObotVmcp>> {
        let row: Option<(Uuid, Option<serde_json::Value>)> = sqlx::query_as(
            "select s.id, (select y.report from catalog_syncs y where y.source_id = s.id \
             and y.applied_at is not null order by y.seq desc limit 1) \
             from catalog_sources s where s.name = $1",
        )
        .bind(name.as_str())
        .fetch_optional(&self.pool)
        .await?;
        let (_, report) = row.ok_or(StoreError::NotFound)?;
        let report: StoredReport = match report {
            Some(v) => serde_json::from_value(v)
                .map_err(|e| crate::error::bad_column("report", &e.to_string()))?,
            None => StoredReport::default(),
        };
        Ok(report.vmcps)
    }

    /// The report of the latest sync of `name`. NotFound when the source
    /// is unknown or has never synced.
    pub async fn latest_sync_report(&self, name: &SourceName) -> Result<SyncReport> {
        let row = sqlx::query(
            "select y.id, y.started_at, y.finished_at, y.commit, y.outcome, y.error, y.report, \
             y.applied_at from catalog_syncs y join catalog_sources s on s.id = y.source_id \
             where s.name = $1 order by y.seq desc limit 1",
        )
        .bind(name.as_str())
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StoreError::NotFound)?;
        let stored: Option<serde_json::Value> = row.try_get("report")?;
        let report: StoredReport = match stored {
            Some(v) => serde_json::from_value(v)
                .map_err(|e| crate::error::bad_column("report", &e.to_string()))?,
            None => StoredReport::default(),
        };
        Ok(SyncReport {
            id: row.try_get("id")?,
            started_at: row.try_get("started_at")?,
            finished_at: row.try_get("finished_at")?,
            commit: row.try_get("commit")?,
            outcome: SyncOutcomeKind::parse(&row.try_get::<String, _>("outcome")?)?,
            error: row.try_get("error")?,
            new: report.new,
            updated: report.updated,
            unchanged: report.unchanged,
            missing: report.missing,
            refused: report.refused,
            warnings: report.warnings,
            vmcps: report.vmcps,
            environments: report.environments,
            applied: row
                .try_get::<Option<OffsetDateTime>, _>("applied_at")?
                .is_some(),
        })
    }

    /// Applies the latest successful sync of `name`: its entries' found
    /// revisions become the ones environments use. Conflict when there is
    /// none, or it is applied already.
    pub async fn apply_source(
        &self,
        name: &SourceName,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<Applied> {
        let mut tx = self.pool.begin().await?;
        let source_id: Uuid =
            sqlx::query_scalar("select id from catalog_sources where name = $1 for update")
                .bind(name.as_str())
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(StoreError::NotFound)?;
        let latest = sqlx::query(
            "select id, applied_at from catalog_syncs where source_id = $1 and outcome = 'ok' \
             order by seq desc limit 1",
        )
        .bind(source_id)
        .fetch_optional(&mut *tx)
        .await?;
        let sync_id: Uuid = match latest {
            Some(row)
                if row
                    .try_get::<Option<OffsetDateTime>, _>("applied_at")?
                    .is_none() =>
            {
                row.try_get("id")?
            }
            _ => {
                return Err(StoreError::Conflict(format!(
                    "source {name} has no sync waiting to be applied"
                )));
            }
        };
        holders::lock(&mut tx).await?;
        let applied = apply_in(&mut tx, source_id, sync_id, now, ctx).await?;
        crate::mcp::prune(&mut tx, ctx, OffsetDateTime::now_utc()).await?;
        notify(&mut tx, ChangeKind::Catalog).await?;
        notify(&mut tx, ChangeKind::Environments).await?;
        tx.commit().await?;
        Ok(applied)
    }
}

enum Change {
    New,
    Updated,
    Unchanged,
}

/// Stores one found entry: its files once by SHA-256, the entry if it is
/// new, a revision if its digest is, and the entry's latest revision.
/// Answers the revision too when this call made it.
async fn store_entry(
    conn: &mut PgConnection,
    source_id: Uuid,
    sync_id: Uuid,
    commit: &str,
    entry: &super::FoundEntry,
) -> Result<(Change, Option<Uuid>)> {
    let inserted: Option<Uuid> = sqlx::query_scalar(
        "insert into catalog_entries (source_id, kind, name, path, owner_id) \
         select $1, $2, $3, $4, added_by from catalog_sources where id = $1 \
         on conflict (source_id, kind, name) do nothing returning id",
    )
    .bind(source_id)
    .bind(entry.kind.as_str())
    .bind(entry.name.as_str())
    .bind(&entry.path)
    .fetch_optional(&mut *conn)
    .await?;
    let (entry_id, latest): (Uuid, Option<Uuid>) = match inserted {
        Some(id) => (id, None),
        None => {
            sqlx::query_as(
                "select id, latest_revision_id from catalog_entries \
             where source_id = $1 and kind = $2 and name = $3 for update",
            )
            .bind(source_id)
            .bind(entry.kind.as_str())
            .bind(entry.name.as_str())
            .fetch_one(&mut *conn)
            .await?
        }
    };

    let existing: Option<Uuid> =
        sqlx::query_scalar("select id from catalog_revisions where entry_id = $1 and digest = $2")
            .bind(entry_id)
            .bind(&entry.digest)
            .fetch_optional(&mut *conn)
            .await?;
    let made = existing.is_none();
    let revision_id = match existing {
        Some(id) => id,
        None => {
            let spec = serde_json::to_value(&entry.spec).expect("specs serialise");
            let id: Uuid = sqlx::query_scalar(
                "insert into catalog_revisions (entry_id, commit, digest, spec) \
                 values ($1, $2, $3, $4) returning id",
            )
            .bind(entry_id)
            .bind(commit)
            .bind(&entry.digest)
            .bind(&spec)
            .fetch_one(&mut *conn)
            .await?;
            for file in &entry.files {
                let sha: Vec<u8> = Sha256::digest(&file.bytes).to_vec();
                sqlx::query(
                    "insert into catalog_blobs (sha256, bytes) values ($1, $2) \
                     on conflict (sha256) do nothing",
                )
                .bind(&sha)
                .bind(&file.bytes)
                .execute(&mut *conn)
                .await?;
                sqlx::query(
                    "insert into catalog_revision_files (revision_id, path, sha256, size, executable) \
                     values ($1, $2, $3, $4, $5)",
                )
                .bind(id)
                .bind(&file.path)
                .bind(&sha)
                .bind(file.bytes.len() as i64)
                .bind(file.executable)
                .execute(&mut *conn)
                .await?;
            }
            id
        }
    };
    sqlx::query(
        "update catalog_entries set latest_revision_id = $2, latest_sync_id = $3, path = $4 \
         where id = $1",
    )
    .bind(entry_id)
    .bind(revision_id)
    .bind(sync_id)
    .bind(&entry.path)
    .execute(&mut *conn)
    .await?;
    let change = match (inserted, latest) {
        (Some(_), _) => Change::New,
        (None, Some(previous)) if previous == revision_id => Change::Unchanged,
        (None, _) => Change::Updated,
    };
    Ok((change, made.then_some(revision_id)))
}

/// Records a sync that found something: a source's first one always, and
/// another when it found new or updated entries, or when the missing ones
/// aren't those of the last sync that was `ok`.
async fn record_synced(
    conn: &mut PgConnection,
    ctx: &AuditContext,
    target: Target,
    source_id: Uuid,
    sync_id: Uuid,
    stored: &serde_json::Value,
) -> Result<()> {
    let previous: Option<Option<serde_json::Value>> = sqlx::query_scalar(
        "select report from catalog_syncs \
         where source_id = $1 and outcome = 'ok' and id <> $2 order by seq desc limit 1",
    )
    .bind(source_id)
    .bind(sync_id)
    .fetch_optional(&mut *conn)
    .await?;
    let count =
        |report: &serde_json::Value, list: &str| report[list].as_array().map_or(0, Vec::len);
    let (new, updated) = (count(stored, "new"), count(stored, "updated"));
    // Both lists are sorted by kind and name.
    let same = previous
        .is_some_and(|report| report.is_some_and(|report| report["missing"] == stored["missing"]));
    if new == 0 && updated == 0 && same {
        return Ok(());
    }
    let commit: Option<String> =
        sqlx::query_scalar("select commit from catalog_syncs where id = $1")
            .bind(sync_id)
            .fetch_one(&mut *conn)
            .await?;
    let event = ctx
        .event(
            "catalog_source.synced",
            Outcome::Success,
            OffsetDateTime::now_utc(),
        )
        .with_target(target)
        .with_details(json!({
            "commit": CommitRecord::new(commit.as_deref()).commit,
            "new": new,
            "updated": updated,
            "missing": count(stored, "missing"),
        }));
    audit_record(conn, &event).await?;
    Ok(())
}

/// `git_mode.applied`'s `details`, from the report Git mode's applier made:
/// how many files were applied and refused, how many environments are no
/// longer in Git, and the names of the last two.
fn git_mode_applied(report: &serde_json::Value) -> serde_json::Value {
    let list = |name: &str| report[name].as_array().map_or(&[][..], Vec::as_slice);
    let text = |value: &serde_json::Value| value.as_str().map(str::to_owned);
    // A file that couldn't be read has no name: its path says which it is.
    let refused: Vec<String> = list("refused")
        .iter()
        .filter_map(|r| text(&r["name"]).or_else(|| text(&r["path"])))
        .collect();
    let gone: Vec<String> = list("not_in_git").iter().filter_map(text).collect();
    json!({
        "applied": list("applied").len(),
        "refused": list("refused").len(),
        "not_in_git": list("not_in_git").len(),
        "refused_environments": listed_within(&refused, GIT_MODE_LIST_MAX_BYTES),
        "not_in_git_environments": listed_within(&gone, GIT_MODE_LIST_MAX_BYTES),
    })
}

/// `catalog_source.applied`'s `details`: how many entries, and which.
fn applied_details(source: &SourceName, applied: &Applied) -> serde_json::Value {
    let path = |kind: EntryKind, name: &EntryName| {
        entry_path(&EntryKey {
            kind,
            source: source.clone(),
            name: name.clone(),
        })
    };
    let paths = |list: &[(EntryKind, EntryName)]| {
        let paths: Vec<String> = list.iter().map(|(kind, name)| path(*kind, name)).collect();
        listed_within(&paths, APPLIED_LIST_MAX_BYTES)
    };
    let refused: Vec<String> = applied
        .refused
        .iter()
        .map(|r| {
            let name = r.name.as_deref().and_then(|n| EntryName::parse(n).ok());
            match (r.kind, name) {
                (Some(kind), Some(name)) => path(kind, &name),
                _ => r.path.clone(),
            }
        })
        .collect();
    json!({
        "updated": applied.updated.len(),
        "removed": applied.removed.len(),
        "refused": applied.refused.len(),
        "updated_entries": paths(&applied.updated),
        "removed_entries": paths(&applied.removed),
        "refused_entries": listed_within(&refused, APPLIED_LIST_MAX_BYTES),
    })
}

/// Applies a successful sync: each entry it found uses its latest revision
/// and is no longer removed; each it neither found nor refused, by name or
/// by its folder, is marked removed and keeps its revision. Recorded always,
/// since it moves the applied commit; Git mode's caller records its own.
async fn apply_in(
    conn: &mut PgConnection,
    source_id: Uuid,
    sync_id: Uuid,
    now: OffsetDateTime,
    ctx: &AuditContext,
) -> Result<Applied> {
    let row = sqlx::query("select commit, report from catalog_syncs where id = $1")
        .bind(sync_id)
        .fetch_one(&mut *conn)
        .await?;
    let commit: Option<String> = row.try_get("commit")?;
    let report: StoredReport = serde_json::from_value(row.try_get("report")?).unwrap_or_default();
    let refused_names: HashSet<(EntryKind, String)> = report
        .refused
        .iter()
        .filter_map(|r| Some((r.kind?, r.name.clone()?)))
        .collect();
    // A refusal without a name names a path; an entry last found there is
    // kept rather than guessed removed.
    let refused_paths: HashSet<&str> = report
        .refused
        .iter()
        .filter(|r| r.name.is_none())
        .map(|r| r.path.as_str())
        .collect();

    let mut applied = Applied::default();
    let rows = sqlx::query(
        "select id, kind, name, path, latest_sync_id, applied_revision_id, latest_revision_id, \
         removed_at from catalog_entries where source_id = $1 order by kind, name for update",
    )
    .bind(source_id)
    .fetch_all(&mut *conn)
    .await?;
    for row in rows {
        let id: Uuid = row.try_get("id")?;
        let kind = entry_kind(&row.try_get::<String, _>("kind")?)?;
        let name: String = row.try_get("name")?;
        let path: String = row.try_get("path")?;
        let removed: Option<OffsetDateTime> = row.try_get("removed_at")?;
        let found = row.try_get::<Option<Uuid>, _>("latest_sync_id")? == Some(sync_id);
        if found {
            let applied_rev: Option<Uuid> = row.try_get("applied_revision_id")?;
            let latest_rev: Option<Uuid> = row.try_get("latest_revision_id")?;
            if applied_rev != latest_rev || removed.is_some() {
                // Another source may have applied this name since the sync
                // was recorded; this entry then keeps what it had.
                let spec: serde_json::Value =
                    sqlx::query_scalar("select spec from catalog_revisions where id = $1")
                        .bind(latest_rev)
                        .fetch_one(&mut *conn)
                        .await?;
                let spec: EntrySpec =
                    serde_json::from_value(spec).map_err(|e| bad_column("spec", &e.to_string()))?;
                if let Some(reason) = holders::refusal(conn, source_id, kind, &name, &spec).await? {
                    applied.refused.push(Refusal {
                        path,
                        kind: Some(kind),
                        name: Some(name),
                        reason,
                    });
                    continue;
                }
                sqlx::query(
                    "update catalog_entries set applied_revision_id = latest_revision_id, \
                     removed_at = null where id = $1",
                )
                .bind(id)
                .execute(&mut *conn)
                .await?;
                // An instruction or toolkit that would take an environment
                // over its instructions' limit keeps its last version (D221).
                if matches!(kind, EntryKind::Instruction | EntryKind::Toolkit) {
                    let over = crate::environments::instructions_over(conn, id).await?;
                    if !over.is_empty() {
                        sqlx::query(
                            "update catalog_entries set applied_revision_id = $2, \
                             removed_at = $3 where id = $1",
                        )
                        .bind(id)
                        .bind(applied_rev)
                        .bind(removed)
                        .execute(&mut *conn)
                        .await?;
                        let envs: Vec<String> = over
                            .iter()
                            .map(|(env, bytes)| format!("{env} ({bytes} bytes)"))
                            .collect();
                        applied.refused.push(Refusal {
                            path,
                            kind: Some(kind),
                            name: Some(name),
                            reason: format!(
                                "this version would take {} over {} bytes of instructions; \
                                 the last version stays",
                                envs.join(", "),
                                sekisho_catalog::instructions::MAX_ENVIRONMENT_INSTRUCTION_BYTES
                            ),
                        });
                        continue;
                    }
                }
                // A toolkit that brings servers or tools, or a server that
                // comes back, which would take a live key's tools past the
                // header cap, keeps its last version too (D338).
                if kind == EntryKind::Toolkit || (kind == EntryKind::McpServer && removed.is_some())
                {
                    let listing = crate::key_limits::environments_listing(conn, id).await?;
                    let over = crate::key_limits::over_cap(conn, &listing).await?;
                    if !over.is_empty() {
                        sqlx::query(
                            "update catalog_entries set applied_revision_id = $2, \
                             removed_at = $3 where id = $1",
                        )
                        .bind(id)
                        .bind(applied_rev)
                        .bind(removed)
                        .execute(&mut *conn)
                        .await?;
                        applied.refused.push(Refusal {
                            path,
                            kind: Some(kind),
                            name: Some(name),
                            reason: format!(
                                "{}; the last version stays",
                                crate::key_limits::refused(&over)
                            ),
                        });
                        continue;
                    }
                }
                sqlx::query(
                    "update catalog_revisions set applied_at = $2 \
                     where id = (select latest_revision_id from catalog_entries where id = $1) \
                     and applied_at is null",
                )
                .bind(id)
                .bind(now)
                .execute(&mut *conn)
                .await?;
                // An A2A grant approved for the revision that was in use is for
                // another one now: recorded once, here.
                if kind == EntryKind::A2aAgent
                    && let Some(old) = applied_rev
                {
                    record_a2a_gone_stale(conn, id, old, ctx).await?;
                }
                applied.updated.push((kind, entry_name(&name)?));
            }
        } else if removed.is_none()
            && !refused_names.contains(&(kind, name.clone()))
            && !refused_paths.contains(path.as_str())
        {
            sqlx::query("update catalog_entries set removed_at = $2 where id = $1")
                .bind(id)
                .bind(now)
                .execute(&mut *conn)
                .await?;
            applied.removed.push((kind, entry_name(&name)?));
        }
    }
    sqlx::query("update catalog_syncs set applied_at = $2 where id = $1")
        .bind(sync_id)
        .bind(now)
        .execute(&mut *conn)
        .await?;
    // The caller holds the source locked.
    let (name, kind, was): (String, String, Option<String>) =
        sqlx::query_as("select name, kind, applied_commit from catalog_sources where id = $1")
            .bind(source_id)
            .fetch_one(&mut *conn)
            .await?;
    sqlx::query("update catalog_sources set applied_commit = $2 where id = $1")
        .bind(source_id)
        .bind(&commit)
        .execute(&mut *conn)
        .await?;
    if source_kind(&kind)? != SourceKind::Environments {
        let name = source_name(&name)?;
        let event = change_event(
            ctx,
            "catalog_source.applied",
            source_target(source_id, &name),
            Some(&CommitRecord::new(was.as_deref())),
            Some(&CommitRecord::new(commit.as_deref())),
            OffsetDateTime::now_utc(),
        )
        .with_details(applied_details(&name, &applied));
        audit_record(conn, &event).await?;
    }
    Ok(applied)
}
