//! Git mode (D175): environments kept in one repository, read through the
//! catalog source named `environments`, and the GitHub token that opens
//! pull requests for changes.

use sekisho_catalog::names::{SourceKind, SourceName};
use sekisho_catalog::source::{Folder, GitRef, SourceUrl};
use sekisho_core::audit::{AuditContext, Target};
use sekisho_core::secret_box::SecretBox;
use serde_json::json;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use super::sources::{add_in, locked_source, open_token, source_in, update_in};
use super::{NewSource, Source, SourcePatch};
use crate::audit::change::{GitModeRecord, OwnerRecord, change_event, record_change, who};
use crate::audit::record;
use crate::error::{FieldError, check};
use crate::notify::{ChangeKind, notify};
use crate::users::agent_cannot;
use crate::{Result, Store, StoreError};

const MAX_TOKEN: usize = 4096;

/// Git mode's settings: the repository, as for any source, and GitHub.
#[derive(Clone, Debug)]
pub struct GitModeSettings {
    pub url: SourceUrl,
    pub git_ref: Option<GitRef>,
    pub folder: Folder,
    pub username: Option<String>,
    /// Reads the repository.
    pub token: Option<String>,
    pub allow_private_network: bool,
    /// GitHub's REST API, such as `https://api.github.com`.
    pub github_api_url: String,
    /// Opens pull requests: contents and pull requests, read and write.
    pub github_token: String,
}

/// Git mode as it is on. Neither token is in it.
#[derive(Clone, Debug, PartialEq)]
pub struct GitMode {
    pub source: Source,
    pub github_api_url: String,
    /// Owns the environments Git mode creates.
    pub enabled_by: Uuid,
    pub enabled_at: OffsetDateTime,
}

/// Git mode's own row, beside its source.
pub(super) struct GitModeRow {
    github_api_url: String,
    enabled_by: Uuid,
}

/// Git mode's row, locked; the caller locked its source first.
pub(super) async fn git_mode_row(conn: &mut PgConnection) -> Result<Option<GitModeRow>> {
    let row = sqlx::query("select github_api_url, enabled_by from git_mode for update")
        .fetch_optional(conn)
        .await?;
    row.map(|row| {
        Ok(GitModeRow {
            github_api_url: row.try_get("github_api_url")?,
            enabled_by: row.try_get("enabled_by")?,
        })
    })
    .transpose()
}

/// Git mode's state for a record. `row` is `None` only for a source that an
/// earlier version left when turning Git mode on failed half way.
pub(super) async fn git_mode_record(
    conn: &mut PgConnection,
    source: &Source,
    row: Option<&GitModeRow>,
) -> Result<GitModeRecord> {
    let owner = row.map(|r| r.enabled_by);
    let people = who(conn, &Vec::from_iter(owner)).await?;
    Ok(GitModeRecord::new(
        source,
        row.map(|r| r.github_api_url.as_str()),
        OwnerRecord::new(owner, &people),
    ))
}

/// What Git mode's records are about: its source, which has no others.
pub(super) fn git_mode_target(source: Uuid) -> Target {
    Target {
        kind: "git_mode",
        id: Some(source.to_string()),
        name: Some(SourceName::git_mode().to_string()),
    }
}

impl Store {
    /// Turns Git mode on, or changes its settings: the `environments`
    /// source is added or replaced (a token not given is cleared), and
    /// `actor` becomes the owner of environments it creates from now on. One
    /// transaction: the source is never left without the rest. Conflict when
    /// someone else turns it on at the same time.
    pub async fn enable_git_mode(
        &self,
        secret_box: &SecretBox,
        settings: GitModeSettings,
        actor: Uuid,
        ctx: &AuditContext,
    ) -> Result<GitMode> {
        let token = settings.github_token.as_str();
        let bad_token = token.is_empty()
            || token.len() > MAX_TOKEN
            || token.chars().any(|c| c.is_control() || c.is_whitespace());
        // Users, then the source, then Git mode's row, as offboarding.
        let mut tx = self.pool.begin().await?;
        // The environments it creates are the actor's: never an agent's.
        let agent: Option<bool> =
            sqlx::query_scalar("select kind = 'agent' from users where id = $1 for share")
                .bind(actor)
                .fetch_optional(&mut *tx)
                .await?;
        if agent == Some(true) {
            check(vec![agent_cannot("enabled_by", "turn on Git mode")])?;
        }
        if bad_token {
            check(vec![FieldError::new(
                "github_token",
                "use 1-4096 characters without spaces or control characters",
            )])?;
        }
        let name = SourceName::git_mode();
        let current = locked_source(&mut tx, &name).await?;
        let source = match &current {
            Some(current) => {
                let patch = SourcePatch {
                    url: Some(settings.url),
                    git_ref: Some(settings.git_ref),
                    folder: Some(settings.folder),
                    username: Some(settings.username),
                    token: Some(settings.token),
                    allow_private_network: Some(settings.allow_private_network),
                };
                let change = update_in(&mut tx, secret_box, current, patch).await?;
                if change.changed {
                    change.after
                } else {
                    // Turned on again, its commit is read again, though
                    // nothing of the source differs.
                    sqlx::query("update catalog_sources set updated_at = now() where id = $1")
                        .bind(current.id)
                        .execute(&mut *tx)
                        .await?;
                    source_in(&mut tx, &name)
                        .await?
                        .ok_or(StoreError::NotFound)?
                }
            }
            None => {
                let new = NewSource {
                    name: name.clone(),
                    kind: SourceKind::Environments,
                    url: settings.url,
                    git_ref: settings.git_ref,
                    folder: settings.folder,
                    username: settings.username,
                    token: settings.token,
                    allow_private_network: settings.allow_private_network,
                };
                add_in(&mut tx, secret_box, &new, actor)
                    .await
                    .map_err(|e| match e {
                        StoreError::Conflict(_) => StoreError::Conflict(
                            "Git mode was turned on by someone else meanwhile; try again".into(),
                        ),
                        e => e,
                    })?
            }
        };
        let was = git_mode_row(&mut tx).await?;
        let before = match (&current, &was) {
            (Some(current), Some(was)) => Some(git_mode_record(&mut tx, current, Some(was)).await?),
            _ => None,
        };
        let enabled_at: OffsetDateTime = sqlx::query_scalar(
            "insert into git_mode (source_id, github_api_url, sealed_github_token, enabled_by) \
             values ($1, $2, $3, $4) \
             on conflict (singleton) do update set source_id = excluded.source_id, \
             github_api_url = excluded.github_api_url, \
             sealed_github_token = excluded.sealed_github_token, \
             enabled_by = excluded.enabled_by, enabled_at = now() returning enabled_at",
        )
        .bind(source.id)
        .bind(&settings.github_api_url)
        .bind(secret_box.seal(token.as_bytes()))
        .bind(actor)
        .fetch_one(&mut *tx)
        .await?;
        let is = GitModeRow {
            github_api_url: settings.github_api_url,
            enabled_by: actor,
        };
        let after = git_mode_record(&mut tx, &source, Some(&is)).await?;
        let event = change_event(
            ctx,
            if before.is_some() {
                "git_mode.updated"
            } else {
                "git_mode.enabled"
            },
            git_mode_target(source.id),
            before.as_ref(),
            Some(&after),
            OffsetDateTime::now_utc(),
        );
        // The GitHub token is always given.
        let event = event.with_details(json!({ "secret_replaced": true }));
        record(&mut tx, &event).await?;
        notify(&mut tx, ChangeKind::Catalog).await?;
        notify(&mut tx, ChangeKind::Environments).await?;
        tx.commit().await?;
        Ok(GitMode {
            source,
            github_api_url: is.github_api_url,
            enabled_by: actor,
            enabled_at,
        })
    }

    /// Turns Git mode off: its source goes, with its syncs; environments
    /// stay, as ordinary ones. NotFound when it is off.
    pub async fn disable_git_mode(&self, ctx: &AuditContext) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        // The source, then the environments, then Git mode's row: the order
        // offboarding takes them in.
        let source = locked_source(&mut tx, &SourceName::git_mode())
            .await?
            .ok_or(StoreError::NotFound)?;
        sqlx::query("update environments set git_path = null where git_path is not null")
            .execute(&mut *tx)
            .await?;
        let row = git_mode_row(&mut tx).await?.ok_or(StoreError::NotFound)?;
        let before = git_mode_record(&mut tx, &source, Some(&row)).await?;
        // The git_mode row and the syncs go with the source.
        sqlx::query("delete from catalog_sources where id = $1")
            .bind(source.id)
            .execute(&mut *tx)
            .await?;
        record_change(
            &mut tx,
            ctx,
            "git_mode.disabled",
            git_mode_target(source.id),
            Some(&before),
            None,
            OffsetDateTime::now_utc(),
        )
        .await?;
        notify(&mut tx, ChangeKind::Catalog).await?;
        notify(&mut tx, ChangeKind::Environments).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Git mode's settings, or `None` when it is off.
    pub async fn git_mode(&self) -> Result<Option<GitMode>> {
        let Some(row) = sqlx::query("select github_api_url, enabled_by, enabled_at from git_mode")
            .fetch_optional(&self.pool)
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(GitMode {
            source: self.get_source(&SourceName::git_mode()).await?,
            github_api_url: row.try_get("github_api_url")?,
            enabled_by: row.try_get("enabled_by")?,
            enabled_at: row.try_get("enabled_at")?,
        }))
    }

    /// The GitHub token, for proposals alone.
    pub async fn github_token(&self, secret_box: &SecretBox) -> Result<Option<String>> {
        let sealed: Option<Vec<u8>> =
            sqlx::query_scalar("select sealed_github_token from git_mode")
                .fetch_optional(&self.pool)
                .await?;
        open_token(secret_box, sealed)
    }
}
