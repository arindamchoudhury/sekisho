//! Audit keys (D383): credentials that read the audit for a program and
//! belong to nobody.
//!
//! An admin makes one, for 90 days unless they say otherwise and at most 365.
//! It outlives its maker: offboarding names the ones a person made
//! ([`Store::offboard`]) and leaves them alone, so that a SIEM doesn't stop
//! unnoticed. It is replaced by making another, of the same name if they
//! like, and revoking the old one.
//!
//! None of this tells the other replicas: a key is read from the database at
//! every request, and nothing keeps it.

use sekisho_core::audit::{AuditContext, AuditEvent, Outcome, Target};
use sekisho_core::audit_keys::{
    AUDIT_KEY_LIFE, AUDIT_KEY_MAX_LIFE, AuditKeyId, generate_audit_key,
};
use sekisho_core::keys::{KeyState, effective_state};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::audit::change::at;
use crate::audit::record;
use crate::error::{FieldError, bad_column, check, check_label};
use crate::{Result, Store, StoreError};

/// An audit key as it is kept, without its secret or the secret's hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditKey {
    pub id: AuditKeyId,
    pub name: String,
    /// The admin who made it.
    pub created_by: Uuid,
    pub created_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
    pub revoked_at: Option<OffsetDateTime>,
}

impl AuditKey {
    /// Revoked before Expired before Active, and never another: who made it
    /// doesn't matter to it.
    pub fn state(&self, now: OffsetDateTime) -> KeyState {
        effective_state(self.revoked_at, false, Some(self.expires_at), now)
    }

    /// The record of a change to this key. `key_id` is where the filter `key`
    /// finds it.
    fn event(&self, ctx: &AuditContext, name: &'static str, now: OffsetDateTime) -> AuditEvent {
        ctx.event(name, Outcome::Success, now)
            .with_target(Target {
                kind: "audit_key",
                id: Some(self.id.to_string()),
                name: Some(self.name.clone()),
            })
            .with_details(json!({
                "key_id": self.id.as_str(),
                "expires_at": at(self.expires_at),
            }))
    }
}

/// Expands to the query of audit keys up to its filter.
macro_rules! select_audit_keys {
    () => {
        "select id, name, secret_sha256, created_by, created_at, expires_at, revoked_at \
         from audit_keys"
    };
}

fn from_row(row: &PgRow) -> Result<AuditKey> {
    let id: String = row.try_get("id")?;
    Ok(AuditKey {
        id: AuditKeyId::parse(&id).ok_or_else(|| bad_column("audit key id", &id))?,
        name: row.try_get("name")?,
        created_by: row.try_get("created_by")?,
        created_at: row.try_get("created_at")?,
        expires_at: row.try_get("expires_at")?,
        revoked_at: row.try_get("revoked_at")?,
    })
}

/// The keys `maker` made that are neither revoked nor expired at `now`, by
/// name, then ID.
pub(crate) async fn active_made_by(
    conn: &mut PgConnection,
    maker: &Uuid,
    now: OffsetDateTime,
) -> Result<Vec<AuditKey>> {
    sqlx::query(concat!(
        select_audit_keys!(),
        " where created_by = $1 and revoked_at is null and expires_at > $2 order by name, id"
    ))
    .bind(maker)
    .bind(now)
    .fetch_all(conn)
    .await?
    .iter()
    .map(from_row)
    .collect()
}

impl Store {
    /// Makes an audit key that ends at `expires_at`, or in 90 days. The token
    /// is returned once, here.
    ///
    /// Validation on `name`, and on `expires_at` when it isn't in the future
    /// or is past 365 days from now; Conflict for a maker disabled meanwhile.
    pub async fn create_audit_key(
        &self,
        name: &str,
        created_by: &Uuid,
        expires_at: Option<OffsetDateTime>,
        ctx: &AuditContext,
    ) -> Result<(AuditKey, String)> {
        let now = OffsetDateTime::now_utc();
        let expires_at = expires_at.unwrap_or(now + AUDIT_KEY_LIFE);
        let mut errors = Vec::new();
        check_label(&mut errors, "name", name);
        if expires_at <= now {
            errors.push(FieldError::new("expires_at", "must be in the future"));
        } else if expires_at > now + AUDIT_KEY_MAX_LIFE {
            errors.push(FieldError::new(
                "expires_at",
                "an audit key lasts at most 365 days",
            ));
        }
        check(errors)?;
        let mut tx = self.pool.begin().await?;
        // Offboarding locks this row too, for update: it lists this key, or
        // this finds its maker disabled.
        let disabled: bool =
            sqlx::query_scalar("select disabled_at is not null from users where id = $1 for share")
                .bind(created_by)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(StoreError::NotFound)?;
        if disabled {
            return Err(StoreError::Conflict(
                "a disabled person can't make an audit key".into(),
            ));
        }
        let generated = generate_audit_key();
        // Read back so timestamps carry the database's precision.
        let row = sqlx::query(
            "insert into audit_keys (id, name, secret_sha256, created_by, created_at, expires_at) \
             values ($1, $2, $3, $4, $5, $6) \
             returning id, name, created_by, created_at, expires_at, revoked_at",
        )
        .bind(generated.id.as_str())
        .bind(name)
        .bind(&generated.secret_sha256[..])
        .bind(created_by)
        .bind(now)
        .bind(expires_at)
        .fetch_one(&mut *tx)
        .await?;
        let key = from_row(&row)?;
        record(&mut tx, &key.event(ctx, "audit_key.created", now)).await?;
        tx.commit().await?;
        Ok((key, generated.token))
    }

    /// Every audit key, revoked and expired ones too, newest first.
    pub async fn list_audit_keys(&self) -> Result<Vec<AuditKey>> {
        sqlx::query(concat!(
            select_audit_keys!(),
            " order by created_at desc, id"
        ))
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(from_row)
        .collect()
    }

    /// The key and its secret's SHA-256, whatever state it is in.
    pub async fn find_audit_key(&self, id: &AuditKeyId) -> Result<Option<(AuditKey, [u8; 32])>> {
        let row = sqlx::query(concat!(select_audit_keys!(), " where id = $1"))
            .bind(id.as_str())
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let hash: Vec<u8> = row.try_get("secret_sha256")?;
        let hash = hash
            .try_into()
            .map_err(|_| bad_column("audit key hash", id.as_str()))?;
        Ok(Some((from_row(&row)?, hash)))
    }

    /// Revokes the key. Again, it changes and records nothing. NotFound for a
    /// key that isn't there.
    pub async fn revoke_audit_key(&self, id: &AuditKeyId, ctx: &AuditContext) -> Result<()> {
        let now = OffsetDateTime::now_utc();
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(concat!(select_audit_keys!(), " where id = $1 for update"))
            .bind(id.as_str())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(StoreError::NotFound)?;
        let key = from_row(&row)?;
        if key.revoked_at.is_some() {
            return Ok(());
        }
        sqlx::query("update audit_keys set revoked_at = $2 where id = $1")
            .bind(id.as_str())
            .bind(now)
            .execute(&mut *tx)
            .await?;
        record(&mut tx, &key.event(ctx, "audit_key.revoked", now)).await?;
        tx.commit().await?;
        Ok(())
    }
}
