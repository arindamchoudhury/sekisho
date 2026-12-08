//! A signed-in person who has yet to approve an MCP client, or has and is
//! connecting servers (D254). No code exists until the row is taken.
//!
//! The ID in the page's address is stored only as SHA-256.

use sekisho_core::keys::{hash_secret, random_secret};
use sqlx::Row;
use sqlx::postgres::PgRow;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::error::bad_column;
use crate::{Result, Store};

/// How long the approval and connect pages work, together.
pub const CONSENT_LIFETIME: Duration = Duration::minutes(10);

/// What [`Store::save_consent`] takes: who signed in, and what the client
/// asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewConsent {
    pub user: Uuid,
    pub client_id: String,
    pub client_name: String,
    pub redirect_uri: String,
    pub client_state: Option<String>,
    pub code_challenge: String,
    /// The MCP endpoint the sign-in is for.
    pub resource: String,
    /// The SHA-256 of the cookie that binds the pages to one browser.
    pub browser_sha256: [u8; 32],
}

/// A consent still open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Consent {
    pub request: NewConsent,
    pub approved: bool,
}

/// The columns [`from_row`] reads.
macro_rules! consent_columns {
    () => {
        "user_id, client_id, client_name, redirect_uri, client_state, code_challenge, resource, \
         browser_sha256, approved_at is not null as approved"
    };
}

fn from_row(row: &PgRow) -> Result<Consent> {
    let browser: Vec<u8> = row.try_get("browser_sha256")?;
    Ok(Consent {
        request: NewConsent {
            user: row.try_get("user_id")?,
            client_id: row.try_get("client_id")?,
            client_name: row.try_get("client_name")?,
            redirect_uri: row.try_get("redirect_uri")?,
            client_state: row.try_get("client_state")?,
            code_challenge: row.try_get("code_challenge")?,
            resource: row.try_get("resource")?,
            browser_sha256: browser
                .try_into()
                .map_err(|_| bad_column("consent browser_sha256", "not 32 bytes"))?,
        },
        approved: row.try_get("approved")?,
    })
}

impl Store {
    /// Keeps a consent, and returns the ID its pages are addressed by.
    pub async fn save_consent(&self, consent: NewConsent, now: OffsetDateTime) -> Result<String> {
        let id = random_secret();
        let mut tx = self.pool.begin().await?;
        sqlx::query("delete from consents where expires_at <= $1")
            .bind(now)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "insert into consents (id_sha256, user_id, client_id, client_name, redirect_uri, \
             client_state, code_challenge, resource, browser_sha256, expires_at) \
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(&hash_secret(&id)[..])
        .bind(consent.user)
        .bind(&consent.client_id)
        .bind(&consent.client_name)
        .bind(&consent.redirect_uri)
        .bind(&consent.client_state)
        .bind(&consent.code_challenge)
        .bind(&consent.resource)
        .bind(&consent.browser_sha256[..])
        .bind(now + CONSENT_LIFETIME)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// The consent with this ID, unless it is gone or expired.
    pub async fn consent(&self, id: &str, now: OffsetDateTime) -> Result<Option<Consent>> {
        let row = sqlx::query(concat!(
            "select ",
            consent_columns!(),
            " from consents where id_sha256 = $1 and expires_at > $2"
        ))
        .bind(&hash_secret(id)[..])
        .bind(now)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(from_row).transpose()
    }

    /// Approves a consent; `false` if it already was, or is gone.
    pub async fn approve_consent(&self, id: &str, now: OffsetDateTime) -> Result<bool> {
        let approved = sqlx::query(
            "update consents set approved_at = $2 \
             where id_sha256 = $1 and approved_at is null and expires_at > $2",
        )
        .bind(&hash_secret(id)[..])
        .bind(now)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(approved > 0)
    }

    /// Deletes an approved consent and returns it, once: what a code is then
    /// made from.
    pub async fn take_approved_consent(
        &self,
        id: &str,
        now: OffsetDateTime,
    ) -> Result<Option<NewConsent>> {
        let row = sqlx::query(concat!(
            "delete from consents \
             where id_sha256 = $1 and approved_at is not null and expires_at > $2 returning ",
            consent_columns!()
        ))
        .bind(&hash_secret(id)[..])
        .bind(now)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(from_row).transpose()?.map(|c| c.request))
    }

    /// Deletes a consent; `false` if it was already gone.
    pub async fn delete_consent(&self, id: &str) -> Result<bool> {
        let deleted = sqlx::query("delete from consents where id_sha256 = $1")
            .bind(&hash_secret(id)[..])
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(deleted > 0)
    }
}
