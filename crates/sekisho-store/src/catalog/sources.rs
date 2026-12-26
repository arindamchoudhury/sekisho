//! Catalog sources: adding, changing, reading, deleting and claiming them.

use sekisho_catalog::names::{SourceKind, SourceName};
use sekisho_catalog::source::{Folder, GitRef, SourceUrl};
use sekisho_core::audit::{AuditContext, Target};
use sekisho_core::secret_box::SecretBox;
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use super::git_mode::{git_mode_record, git_mode_row, git_mode_target};
use super::{
    NewSource, Source, SourcePatch, SyncOutcomeKind, SyncSummary, source_kind, source_name,
};
use crate::audit::change::{SourceRecord, change_event};
use crate::audit::record;
use crate::error::{FieldError, bad_column, check, is_unique_violation};
use crate::notify::{ChangeKind, notify};
use crate::users::agent_cannot;
use crate::{Result, Store, StoreError};

/// Every source's columns, its latest sync, whether its latest successful
/// sync waits for apply, and whether a replica holds it.
macro_rules! source_select {
    () => {
        "select s.id, s.name, s.kind, s.url, s.git_ref, s.folder, s.username, s.updated_at, \
         s.sealed_token is not null as has_token, s.allow_private_network, s.added_by, \
         s.applied_commit, coalesce(s.claimed_until > now(), false) as syncing, \
         l.id as sync_id, l.started_at, l.finished_at, l.commit as sync_commit, \
         l.outcome, l.error, l.applied_at as sync_applied_at, \
         coalesce((select y.applied_at is null from catalog_syncs y \
                   where y.source_id = s.id and y.outcome = 'ok' \
                   order by y.seq desc limit 1), false) as pending \
         from catalog_sources s \
         left join lateral (select * from catalog_syncs y where y.source_id = s.id \
                            order by y.seq desc limit 1) l on true"
    };
}

fn from_row(row: &PgRow) -> Result<Source> {
    let url: String = row.try_get("url")?;
    let git_ref: Option<String> = row.try_get("git_ref")?;
    let folder: String = row.try_get("folder")?;
    let latest_sync = match row.try_get::<Option<Uuid>, _>("sync_id")? {
        None => None,
        Some(id) => Some(SyncSummary {
            id,
            started_at: row.try_get("started_at")?,
            finished_at: row.try_get("finished_at")?,
            commit: row.try_get("sync_commit")?,
            outcome: SyncOutcomeKind::parse(&row.try_get::<String, _>("outcome")?)?,
            error: row.try_get("error")?,
            applied_at: row.try_get("sync_applied_at")?,
        }),
    };
    Ok(Source {
        id: row.try_get("id")?,
        name: source_name(&row.try_get::<String, _>("name")?)?,
        kind: source_kind(&row.try_get::<String, _>("kind")?)?,
        // Stored URLs were checked when saved; plain http only where the
        // install allowed it, so it is read back as allowed.
        url: SourceUrl::parse(&url, true).map_err(|_| bad_column("url", &url))?,
        git_ref: git_ref
            .map(|r| GitRef::parse(&r).map_err(|_| bad_column("git_ref", &r)))
            .transpose()?,
        folder: Folder::parse(&folder).map_err(|_| bad_column("folder", &folder))?,
        username: row.try_get("username")?,
        has_token: row.try_get("has_token")?,
        allow_private_network: row.try_get("allow_private_network")?,
        added_by: row.try_get("added_by")?,
        applied_commit: row.try_get("applied_commit")?,
        latest_sync,
        pending: row.try_get("pending")?,
        syncing: row.try_get("syncing")?,
        updated_at: row.try_get("updated_at")?,
    })
}

const MAX_USERNAME: usize = 255;
const MAX_TOKEN: usize = 4096;

/// A username and token travel in an `Authorization: Basic` header that
/// `git` sets from its environment, so neither may hold a control
/// character or whitespace, and the username no `:`.
fn check_credentials(errors: &mut Vec<FieldError>, username: Option<&str>, token: Option<&str>) {
    let bad_username = |u: &str| {
        u.is_empty()
            || u.chars().count() > MAX_USERNAME
            || u.chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == ':')
    };
    let bad_token = |t: &str| {
        t.is_empty()
            || t.len() > MAX_TOKEN
            || t.chars().any(|c| c.is_control() || c.is_whitespace())
    };
    if username.is_some_and(bad_username) {
        errors.push(FieldError::new(
            "username",
            "use 1-255 characters without spaces, control characters or :",
        ));
    }
    if token.is_some_and(bad_token) {
        errors.push(FieldError::new(
            "token",
            "use 1-4096 characters without spaces or control characters",
        ));
    }
}

/// Git mode's source alone has the `environments` kind and name.
fn check_kind(errors: &mut Vec<FieldError>, name: &SourceName, kind: SourceKind) {
    let git_mode = name == &SourceName::git_mode();
    if (kind == SourceKind::Environments) != git_mode {
        errors.push(FieldError::new(
            "kind",
            "only Git mode has an environments source",
        ));
    }
}

/// The source as it stands on `conn`.
pub(super) async fn source_in(
    conn: &mut PgConnection,
    name: &SourceName,
) -> Result<Option<Source>> {
    sqlx::query(concat!(source_select!(), " where s.name = $1"))
        .bind(name.as_str())
        .fetch_optional(conn)
        .await?
        .as_ref()
        .map(from_row)
        .transpose()
}

/// Locks the source against every other change and answers it as it then is.
pub(super) async fn locked_source(
    conn: &mut PgConnection,
    name: &SourceName,
) -> Result<Option<Source>> {
    sqlx::query("select 1 from catalog_sources where name = $1 for update")
        .bind(name.as_str())
        .execute(&mut *conn)
        .await?;
    source_in(conn, name).await
}

/// Adds a source, sealing its token, once `actor` is found to be a person;
/// the caller locked them (users before sources).
pub(super) async fn add_in(
    conn: &mut PgConnection,
    secret_box: &SecretBox,
    new: &NewSource,
    actor: Uuid,
) -> Result<Source> {
    let mut errors = Vec::new();
    check_kind(&mut errors, &new.name, new.kind);
    check_credentials(&mut errors, new.username.as_deref(), new.token.as_deref());
    check(errors)?;
    let sealed = new.token.as_ref().map(|t| secret_box.seal(t.as_bytes()));
    sqlx::query(
        "insert into catalog_sources (name, kind, url, git_ref, folder, username, \
         sealed_token, allow_private_network, added_by) \
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(new.name.as_str())
    .bind(new.kind.as_str())
    .bind(new.url.as_str())
    .bind(new.git_ref.as_ref().map(GitRef::as_str))
    .bind(new.folder.as_str())
    .bind(&new.username)
    .bind(sealed)
    .bind(new.allow_private_network)
    .bind(actor)
    .execute(&mut *conn)
    .await
    .map_err(|e| {
        if is_unique_violation(&e) {
            StoreError::Conflict(format!("a source named {} already exists", new.name))
        } else {
            e.into()
        }
    })?;
    source_in(conn, &new.name)
        .await?
        .ok_or(StoreError::NotFound)
}

/// What a patch did to a source.
pub(super) struct SourceChange {
    pub after: Source,
    /// Something was written: the fields differ, or a token was given.
    pub changed: bool,
    /// A token was given, the same as before or not.
    pub secret_replaced: bool,
}

/// Merges `patch` into `current`, which the caller holds locked. Writes
/// nothing when it changes nothing.
pub(super) async fn update_in(
    conn: &mut PgConnection,
    secret_box: &SecretBox,
    current: &Source,
    patch: SourcePatch,
) -> Result<SourceChange> {
    let mut errors = Vec::new();
    check_credentials(
        &mut errors,
        patch.username.as_ref().and_then(Option::as_deref),
        patch.token.as_ref().and_then(Option::as_deref),
    );
    let moves = patch.url.as_ref().is_some_and(|u| u != &current.url);
    // Giving the token again, or clearing it, lets the URL move.
    if moves && current.has_token && patch.token.is_none() {
        errors.push(FieldError::new(
            "token",
            "changing the URL needs the token again",
        ));
    }
    check(errors)?;
    let url = patch.url.unwrap_or_else(|| current.url.clone());
    let git_ref = patch.git_ref.unwrap_or_else(|| current.git_ref.clone());
    let folder = patch.folder.unwrap_or_else(|| current.folder.clone());
    let username = patch.username.unwrap_or_else(|| current.username.clone());
    let allow_private_network = patch
        .allow_private_network
        .unwrap_or(current.allow_private_network);
    let rereads = moves || git_ref != current.git_ref || folder != current.folder;
    // Some(new) seals it; Some(None) clears it; None keeps it.
    let (set_token, sealed) = match &patch.token {
        Some(Some(t)) => (true, Some(secret_box.seal(t.as_bytes()))),
        Some(None) => (true, None),
        None => (false, None),
    };
    let secret_replaced = sealed.is_some();
    let changed = rereads
        || username != current.username
        || allow_private_network != current.allow_private_network
        || secret_replaced
        || (set_token && current.has_token);
    if !changed {
        return Ok(SourceChange {
            after: current.clone(),
            changed,
            secret_replaced,
        });
    }
    sqlx::query(
        "update catalog_sources set url = $2, git_ref = $3, folder = $4, username = $5, \
         allow_private_network = $6, \
         sealed_token = case when $7 then $8 else sealed_token end, \
         next_sync_at = case when $9 then now() else next_sync_at end, \
         updated_at = now() \
         where id = $1",
    )
    .bind(current.id)
    .bind(url.as_str())
    .bind(git_ref.as_ref().map(GitRef::as_str))
    .bind(folder.as_str())
    .bind(&username)
    .bind(allow_private_network)
    .bind(set_token)
    .bind(sealed)
    .bind(rereads)
    .execute(&mut *conn)
    .await?;
    let after = source_in(conn, &current.name)
        .await?
        .ok_or(StoreError::NotFound)?;
    Ok(SourceChange {
        after,
        changed,
        secret_replaced,
    })
}

/// What a source's records are about.
pub(super) fn source_target(id: Uuid, name: &SourceName) -> Target {
    Target {
        kind: "catalog_source",
        id: Some(id.to_string()),
        name: Some(name.to_string()),
    }
}

impl Store {
    /// Adds a source, sealing its token. Its first sync is due at once.
    pub async fn add_source(
        &self,
        secret_box: &SecretBox,
        new: NewSource,
        actor: Uuid,
        ctx: &AuditContext,
    ) -> Result<Source> {
        let mut tx = self.pool.begin().await?;
        // Users before sources. Its entries are the adder's: never an agent's.
        let agent: Option<bool> =
            sqlx::query_scalar("select kind = 'agent' from users where id = $1 for share")
                .bind(actor)
                .fetch_optional(&mut *tx)
                .await?;
        if agent == Some(true) {
            check(vec![agent_cannot("added_by", "add a catalog source")])?;
        }
        let source = add_in(&mut tx, secret_box, &new, actor).await?;
        let mut event = change_event(
            ctx,
            "catalog_source.created",
            source_target(source.id, &source.name),
            None,
            Some(&SourceRecord::from(&source)),
            OffsetDateTime::now_utc(),
        );
        if source.has_token {
            event = event.with_details(json!({ "secret_replaced": true }));
        }
        record(&mut tx, &event).await?;
        notify(&mut tx, ChangeKind::Catalog).await?;
        tx.commit().await?;
        Ok(source)
    }

    /// Changes a source's settings. A new URL needs the token again while
    /// one is stored (D69), so no one redirects a token they don't have. A
    /// change to what is read makes the next sync due at once; one that
    /// changes nothing writes nothing. Two changes at once are both kept,
    /// the second made to what the first left.
    pub async fn update_source(
        &self,
        secret_box: &SecretBox,
        name: &SourceName,
        patch: SourcePatch,
        ctx: &AuditContext,
    ) -> Result<Source> {
        let mut tx = self.pool.begin().await?;
        let current = locked_source(&mut tx, name)
            .await?
            .ok_or(StoreError::NotFound)?;
        let change = update_in(&mut tx, secret_box, &current, patch).await?;
        if !change.changed {
            return Ok(change.after);
        }
        let now = OffsetDateTime::now_utc();
        let mut event = if current.kind == SourceKind::Environments {
            let mode = git_mode_row(&mut tx).await?;
            let before = git_mode_record(&mut tx, &current, mode.as_ref()).await?;
            let after = git_mode_record(&mut tx, &change.after, mode.as_ref()).await?;
            let target = git_mode_target(current.id);
            let states = (Some(&before), Some(&after));
            change_event(ctx, "git_mode.updated", target, states.0, states.1, now)
        } else {
            change_event(
                ctx,
                "catalog_source.updated",
                source_target(current.id, name),
                Some(&SourceRecord::from(&current)),
                Some(&SourceRecord::from(&change.after)),
                now,
            )
        };
        if change.secret_replaced {
            event = event.with_details(json!({ "secret_replaced": true }));
        }
        record(&mut tx, &event).await?;
        notify(&mut tx, ChangeKind::Catalog).await?;
        tx.commit().await?;
        Ok(change.after)
    }

    /// Deletes a source with its syncs, entries and their revisions.
    /// `InUse` while an environment lists one of its entries, or another
    /// source's toolkit does in its applied or pending revision. Its record
    /// counts what goes with it.
    pub async fn delete_source(&self, name: &SourceName, ctx: &AuditContext) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let source = locked_source(&mut tx, name)
            .await?
            .ok_or(StoreError::NotFound)?;
        let id = source.id;
        // Environments that list one of its entries, and toolkits elsewhere
        // that do, keep it (D186).
        let environments: Vec<String> = sqlx::query_scalar(
            "select distinct e.name from environment_entries ee \
             join environments e on e.id = ee.environment_id \
             join catalog_entries c on c.id = ee.entry_id \
             where c.source_id = $1 order by e.name",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        let mut users: Vec<String> = environments
            .into_iter()
            .map(|e| format!("environment {e}"))
            .collect();
        users.extend(super::toolkits::toolkits_using_source(&mut tx, id).await?);
        // An agent's address stays: removing it would open its entry to anyone
        // in the environments that list it, should the source come back.
        let agents: Vec<String> = sqlx::query_scalar(
            "select a.name from agents a join catalog_entries c on c.id = a.entry_id \
             where c.source_id = $1 order by a.name",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        users.extend(agents.into_iter().map(|a| format!("agent {a}")));
        if !users.is_empty() {
            return Err(StoreError::InUse(users.join(", ")));
        }
        // A client or credential set meanwhile waits for these locks, and then
        // finds no entry: the counts are of all there are.
        sqlx::query(
            "select 1 from catalog_entries where source_id = $1 order by kind, name for update",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        let (entries, clients, credentials, grants): (i64, i64, i64, i64) = sqlx::query_as(
            "with mine as (select id from catalog_entries where source_id = $1) \
             select (select count(*) from mine), \
             (select count(*) from mcp_oauth_clients where entry_id in (select id from mine)), \
             (select count(*) from a2a_agent_credentials where entry_id in (select id from mine)), \
             (select count(*) from agent_tool_grants where entry_id in (select id from mine))",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        let now = OffsetDateTime::now_utc();
        let event = if source.kind == SourceKind::Environments {
            let mode = git_mode_row(&mut tx).await?;
            let before = git_mode_record(&mut tx, &source, mode.as_ref()).await?;
            let target = git_mode_target(id);
            change_event(ctx, "git_mode.disabled", target, Some(&before), None, now)
        } else {
            change_event(
                ctx,
                "catalog_source.deleted",
                source_target(id, name),
                Some(&SourceRecord::from(&source)),
                None,
                now,
            )
            .with_details(json!({
                "entries": entries,
                "mcp_clients": clients,
                "agent_credentials": credentials,
                "tool_grants": grants,
            }))
        };
        record(&mut tx, &event).await?;
        // Before its entries go, which would take the tokens unrevoked.
        crate::mcp::forget_entries_of_source(&mut tx, id, ctx, now).await?;
        // The source's own toolkits go with it, their bindings first.
        sqlx::query(
            "delete from catalog_toolkit_members m using catalog_revisions r,              catalog_entries t where r.id = m.revision_id and t.id = r.entry_id              and t.source_id = $1",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        // Toolkit versions no longer applied or waiting keep no source;
        // their bindings to its entries go. A binding a sync makes
        // meanwhile still blocks the delete (migration 0013).
        sqlx::query(
            "delete from catalog_toolkit_members m using catalog_entries member              where member.id = m.entry_id and member.source_id = $1              and not exists (select 1 from catalog_entries t                where t.applied_revision_id = m.revision_id                   or t.latest_revision_id = m.revision_id)",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        // Revisions reference their entry and entries reference revisions:
        // the links go first.
        sqlx::query(
            "update catalog_entries set applied_revision_id = null, latest_revision_id = null \
             where source_id = $1",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("delete from catalog_entries where source_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("delete from catalog_sources where id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        notify(&mut tx, ChangeKind::Catalog).await?;
        notify(&mut tx, ChangeKind::Environments).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn get_source(&self, name: &SourceName) -> Result<Source> {
        let mut conn = self.pool.acquire().await?;
        source_in(&mut conn, name)
            .await?
            .ok_or(StoreError::NotFound)
    }

    /// Every source, by name.
    pub async fn list_sources(&self) -> Result<Vec<Source>> {
        sqlx::query(concat!(source_select!(), " order by s.name"))
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(from_row)
            .collect()
    }

    /// The source's token, for the sync alone.
    pub async fn source_token(
        &self,
        secret_box: &SecretBox,
        name: &SourceName,
    ) -> Result<Option<String>> {
        let sealed: Option<Vec<u8>> =
            sqlx::query_scalar("select sealed_token from catalog_sources where name = $1")
                .bind(name.as_str())
                .fetch_optional(&self.pool)
                .await?
                .ok_or(StoreError::NotFound)?;
        open_token(secret_box, sealed)
    }

    /// Claims the source whose sync is most overdue, if any is due and no
    /// replica holds it, for `lease`.
    pub async fn claim_due_source(
        &self,
        now: OffsetDateTime,
        lease: Duration,
    ) -> Result<Option<SourceName>> {
        let name: Option<String> = sqlx::query_scalar(
            "update catalog_sources set claimed_until = $1 + $2 \
             where id = (select id from catalog_sources \
                         where next_sync_at <= $1 \
                           and (claimed_until is null or claimed_until < $1) \
                         order by next_sync_at limit 1 for update skip locked) \
             returning name",
        )
        .bind(now)
        .bind(lease)
        .fetch_optional(&self.pool)
        .await?;
        name.map(|n| source_name(&n)).transpose()
    }

    /// Claims `name` for `lease`, as an admin's sync does; `false` when a
    /// replica holds it.
    pub async fn claim_source(
        &self,
        name: &SourceName,
        now: OffsetDateTime,
        lease: Duration,
    ) -> Result<bool> {
        let claimed = sqlx::query(
            "update catalog_sources set claimed_until = $2 + $3 \
             where name = $1 and (claimed_until is null or claimed_until < $2) \
             returning id",
        )
        .bind(name.as_str())
        .bind(now)
        .bind(lease)
        .fetch_optional(&self.pool)
        .await?;
        if claimed.is_none() && !self.source_exists(name).await? {
            return Err(StoreError::NotFound);
        }
        Ok(claimed.is_some())
    }

    async fn source_exists(&self, name: &SourceName) -> Result<bool> {
        Ok(sqlx::query_scalar::<_, bool>(
            "select exists (select 1 from catalog_sources where name = $1)",
        )
        .bind(name.as_str())
        .fetch_one(&self.pool)
        .await?)
    }
}

pub(super) fn open_token(
    secret_box: &SecretBox,
    sealed: Option<Vec<u8>>,
) -> Result<Option<String>> {
    sealed
        .map(|s| {
            let bytes = secret_box.open(&s)?;
            String::from_utf8(bytes).map_err(|_| bad_column("sealed_token", "not UTF-8"))
        })
        .transpose()
}
