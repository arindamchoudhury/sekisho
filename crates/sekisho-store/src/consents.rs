//! A signed-in person who has yet to approve an MCP client, or has and is
//! connecting servers (D254). No code exists until the row is taken.
//!
//! The ID in the page's address is stored only as SHA-256.

use sekisho_core::audit::{AuditContext, AuditEvent, EnvRef, Outcome, Target, URL_MAX, cut};
use sekisho_core::keys::{hash_secret, random_secret};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::error::bad_column;
use crate::{Result, Store, audit};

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

/// What the record of an answered consent says that its row doesn't hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsentAbout {
    /// How the client registered: `cli`, `tool`, `metadata_document` or
    /// `registered`.
    pub registered: &'static str,
    /// Whose endpoint the client asked for, if there is still one.
    pub environment: Option<EnvRef>,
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

/// The record of a consent's answer: approved, or refused for `refused`. A
/// client whose name isn't known has none there.
pub fn consent_event(
    request: &NewConsent,
    refused: Option<&'static str>,
    now: OffsetDateTime,
    about: &ConsentAbout,
    ctx: &AuditContext,
) -> AuditEvent {
    let mut event = match refused {
        None => ctx.event("account.client_approved", Outcome::Success, now),
        Some(reason) => ctx
            .event("account.client_denied", Outcome::Failure, now)
            .with_reason(reason),
    };
    event.environment = about.environment.clone();
    event
        .with_target(Target {
            kind: "client",
            id: Some(request.client_id.clone()),
            name: Some(request.client_name.clone()).filter(|name| !name.is_empty()),
        })
        .with_details(json!({
            "registered": about.registered,
            "redirect_uri": cut(&request.redirect_uri, URL_MAX),
        }))
}

async fn answered(
    conn: &mut PgConnection,
    consent: &Consent,
    refused: Option<&'static str>,
    now: OffsetDateTime,
    about: &ConsentAbout,
    ctx: &AuditContext,
) -> Result<()> {
    let mut event = consent_event(&consent.request, refused, now, about, ctx);
    if refused.is_some() {
        // As on the refusals the sign-in pages record themselves.
        event = event.with_route("oauth");
    }
    audit::record(conn, &event).await?;
    Ok(())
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

    /// Approves a consent; `false`, recording nothing, if it already was, or
    /// is gone.
    pub async fn approve_consent(
        &self,
        id: &str,
        now: OffsetDateTime,
        about: &ConsentAbout,
        ctx: &AuditContext,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(concat!(
            "update consents set approved_at = $2 \
             where id_sha256 = $1 and approved_at is null and expires_at > $2 returning ",
            consent_columns!()
        ))
        .bind(&hash_secret(id)[..])
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else { return Ok(false) };
        answered(&mut tx, &from_row(&row)?, None, now, about, ctx).await?;
        tx.commit().await?;
        Ok(true)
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

    /// Deletes a consent its person may not give, whose refusal is on record
    /// already. `false` if it was already gone.
    pub async fn leave_consent(&self, id: &str) -> Result<bool> {
        let done = sqlx::query("delete from consents where id_sha256 = $1")
            .bind(&hash_secret(id)[..])
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Deletes a consent the person said no to: `denied`, or `cancelled` once
    /// they had approved it. `false`, recording nothing, if it was already
    /// gone.
    pub async fn delete_consent(
        &self,
        id: &str,
        now: OffsetDateTime,
        about: &ConsentAbout,
        ctx: &AuditContext,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(concat!(
            "delete from consents where id_sha256 = $1 returning ",
            consent_columns!()
        ))
        .bind(&hash_secret(id)[..])
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else { return Ok(false) };
        let consent = from_row(&row)?;
        let reason = if consent.approved {
            "cancelled"
        } else {
            "denied"
        };
        answered(&mut tx, &consent, Some(reason), now, about, ctx).await?;
        tx.commit().await?;
        Ok(true)
    }
}
