//! One-time links that start connecting a server (D259). Only the SHA-256
//! of a link's token is stored.

use sekisho_core::keys::{hash_secret, random_secret};
use sqlx::Row;
use sqlx::postgres::PgRow;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{Result, Store, StoreError};

/// How long a connect link works, once.
pub const CONNECT_LINK_LIFETIME: Duration = Duration::minutes(10);

/// Who a link is for, and what it connects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectLink {
    pub user: Uuid,
    pub entry: Uuid,
    pub environment: Uuid,
    pub wanted_scopes: Vec<String>,
}

fn from_row(row: PgRow) -> Result<ConnectLink> {
    Ok(ConnectLink {
        user: row.try_get("user_id")?,
        entry: row.try_get("entry_id")?,
        environment: row.try_get("environment_id")?,
        wanted_scopes: row.try_get("wanted_scopes")?,
    })
}

impl Store {
    /// Returns the link's token, shown once, and when it expires. NotFound
    /// for a person who may no longer act.
    pub async fn create_connect_link(
        &self,
        user: Uuid,
        entry: Uuid,
        environment: Uuid,
        wanted_scopes: &[String],
        now: OffsetDateTime,
    ) -> Result<(String, OffsetDateTime)> {
        let token = random_secret();
        let expires_at = now + CONNECT_LINK_LIFETIME;
        let mut tx = self.pool.begin().await?;
        sqlx::query_scalar::<_, Uuid>(
            "select id from users where id = $1 and disabled_at is null \
             and idp_refused_at is null for share",
        )
        .bind(user)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;
        sqlx::query("delete from mcp_connect_links where expires_at <= $1")
            .bind(now)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "insert into mcp_connect_links \
             (token_sha256, user_id, entry_id, environment_id, wanted_scopes, expires_at) \
             values ($1, $2, $3, $4, $5, $6)",
        )
        .bind(&hash_secret(&token)[..])
        .bind(user)
        .bind(entry)
        .bind(environment)
        .bind(wanted_scopes)
        .bind(expires_at)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok((token, expires_at))
    }

    /// An unused, unexpired link.
    pub async fn connect_link(
        &self,
        token: &str,
        now: OffsetDateTime,
    ) -> Result<Option<ConnectLink>> {
        self.connect_link_hash(&hash_secret(token), now).await
    }

    pub async fn connect_link_hash(
        &self,
        sha256: &[u8; 32],
        now: OffsetDateTime,
    ) -> Result<Option<ConnectLink>> {
        sqlx::query(
            "select * from mcp_connect_links \
             where token_sha256 = $1 and used_at is null and expires_at > $2",
        )
        .bind(&sha256[..])
        .bind(now)
        .fetch_optional(&self.pool)
        .await?
        .map(from_row)
        .transpose()
    }

    /// Uses an unused, unexpired link up; one caller gets it.
    pub async fn use_connect_link(
        &self,
        token: &str,
        now: OffsetDateTime,
    ) -> Result<Option<ConnectLink>> {
        self.use_connect_link_hash(&hash_secret(token), now).await
    }

    pub async fn use_connect_link_hash(
        &self,
        sha256: &[u8; 32],
        now: OffsetDateTime,
    ) -> Result<Option<ConnectLink>> {
        sqlx::query(
            "update mcp_connect_links set used_at = $2 \
             where token_sha256 = $1 and used_at is null and expires_at > $2 returning *",
        )
        .bind(&sha256[..])
        .bind(now)
        .fetch_optional(&self.pool)
        .await?
        .map(from_row)
        .transpose()
    }
}
