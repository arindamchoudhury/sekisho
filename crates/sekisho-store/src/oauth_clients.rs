//! OAuth clients that registered themselves (RFC 7591), and the settings
//! for how MCP clients may register (D253).

use sekisho_core::audit::{AuditContext, Outcome, Target, listed};
use sekisho_core::keys::random_secret;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;

use crate::audit::change::{McpSettingsRecord, record_change};
use crate::error::bad_column;
use crate::install::lock_settings;
use crate::{Result, Store, audit};

const MCP_SETTINGS: &str = "mcp_settings";

/// A client that registered itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthClient {
    pub id: String,
    pub name: String,
    pub redirect_uris: Vec<String>,
}

/// What admins decide about MCP clients.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpSettings {
    /// Hosts an `https` redirect URI may name.
    pub allowed_redirect_hosts: Vec<String>,
    /// Hosts client metadata documents may come from; `None` for any.
    pub metadata_document_hosts: Option<Vec<String>>,
    pub dynamic_registration: bool,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            allowed_redirect_hosts: Vec::new(),
            metadata_document_hosts: None,
            dynamic_registration: true,
        }
    }
}

impl Store {
    /// Keeps a client and returns its new random ID.
    pub async fn register_oauth_client(
        &self,
        name: &str,
        redirect_uris: &[String],
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<String> {
        let id = random_secret();
        let mut tx = self.pool().begin().await?;
        sqlx::query(
            "insert into oauth_clients (id, name, redirect_uris, created_at) \
             values ($1, $2, $3, $4)",
        )
        .bind(&id)
        .bind(name)
        .bind(redirect_uris)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        let event = ctx
            .event("account.client_registered", Outcome::Success, now)
            .with_target(Target {
                kind: "client",
                id: Some(id.clone()),
                name: Some(name.to_owned()),
            })
            .with_details(json!({"redirect_uris": listed(redirect_uris)}));
        audit::record(&mut tx, &event).await?;
        tx.commit().await?;
        Ok(id)
    }

    pub async fn oauth_client(&self, id: &str) -> Result<Option<OAuthClient>> {
        let row = sqlx::query("select name, redirect_uris from oauth_clients where id = $1")
            .bind(id)
            .fetch_optional(self.pool())
            .await?;
        row.map(|row| {
            Ok(OAuthClient {
                id: id.to_owned(),
                name: row.try_get("name")?,
                redirect_uris: row.try_get("redirect_uris")?,
            })
        })
        .transpose()
    }

    pub async fn mcp_settings(&self) -> Result<McpSettings> {
        let mut conn = self.pool().acquire().await?;
        mcp_settings_in(&mut conn).await
    }

    /// Saves the settings; the same ones again write nothing.
    pub async fn set_mcp_settings(
        &self,
        settings: &McpSettings,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<()> {
        let value = serde_json::to_vec(settings).map_err(|_| bad_column("MCP settings", "JSON"))?;
        let mut tx = self.pool().begin().await?;
        lock_settings(&mut tx).await?;
        let current = mcp_settings_in(&mut tx).await?;
        if current == *settings {
            return Ok(());
        }
        sqlx::query(
            "insert into install_settings (name, value, updated_at) values ($1, $2, $3) \
             on conflict (name) do update set value = excluded.value, \
             updated_at = excluded.updated_at",
        )
        .bind(MCP_SETTINGS)
        .bind(value)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        record_change(
            &mut tx,
            ctx,
            "mcp_settings.updated",
            Target {
                kind: "mcp_settings",
                id: None,
                name: None,
            },
            Some(&McpSettingsRecord::from(&current)),
            Some(&McpSettingsRecord::from(settings)),
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

/// The settings on `conn`, or the ones an install starts with.
async fn mcp_settings_in(conn: &mut PgConnection) -> Result<McpSettings> {
    let value: Option<Vec<u8>> =
        sqlx::query_scalar("select value from install_settings where name = $1")
            .bind(MCP_SETTINGS)
            .fetch_optional(conn)
            .await?;
    match value {
        Some(v) => serde_json::from_slice(&v).map_err(|_| bad_column("MCP settings", "not valid")),
        None => Ok(McpSettings::default()),
    }
}
