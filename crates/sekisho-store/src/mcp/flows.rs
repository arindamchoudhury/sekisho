//! Sign-ins at servers waiting for their answer, and the servers to check
//! (D261).

use sekisho_catalog::model::{EntrySpec, McpRuntime, McpServerSpec};
use sekisho_core::keys::hash_secret;
use sekisho_core::secret::Secret;
use sekisho_core::secret_box::SecretBox;
use sqlx::Row;
use sqlx::postgres::PgRow;
use time::OffsetDateTime;
use uuid::Uuid;

use super::connections::open;
use super::servers::ServerState;
use crate::address::AddressError;
use crate::catalog::{EntryKey, entry_name, source_name};
use crate::error::bad_column;
use crate::{CONNECT_LINK_LIFETIME, Result, Store};

/// A sign-in at a server, from its redirect to its answer.
#[derive(Clone, Debug)]
pub struct ConnectFlow {
    /// The SHA-256 of the link that started it.
    pub link: [u8; 32],
    /// Of the cookie of the browser it started in.
    pub browser_sha256: [u8; 32],
    /// Sekisho's PKCE verifier.
    pub verifier: Secret,
    pub issuer: String,
    pub redirect_uri: String,
    /// The connection's generation when it started.
    pub generation: i64,
    /// The checked metadata and what was asked for.
    pub metadata: serde_json::Value,
}

/// An applied remote server.
#[derive(Clone, Debug)]
pub struct RemoteServer {
    pub entry: Uuid,
    pub key: EntryKey,
    pub url: String,
    pub spec: McpServerSpec,
    /// Its source's.
    pub allow_private: bool,
}

const SERVERS: &str = "select e.id, s.name as source, e.name, r.spec, s.allow_private_network \
     from catalog_entries e join catalog_sources s on s.id = e.source_id \
     join catalog_revisions r on r.id = e.applied_revision_id \
     where e.kind = 'mcp_server' and e.removed_at is null and e.quarantined_at is null";

fn remote(row: &PgRow) -> Result<Option<RemoteServer>> {
    let spec: EntrySpec = serde_json::from_value(row.try_get("spec")?)
        .map_err(|e| bad_column("revision spec", &e.to_string()))?;
    let EntrySpec::McpServer(spec) = spec else {
        return Ok(None);
    };
    let McpRuntime::Remote { url } = &spec.runtime else {
        return Ok(None);
    };
    Ok(Some(RemoteServer {
        entry: row.try_get("id")?,
        key: EntryKey {
            kind: sekisho_catalog::names::EntryKind::McpServer,
            source: source_name(&row.try_get::<String, _>("source")?)?,
            name: entry_name(&row.try_get::<String, _>("name")?)?,
        },
        url: url.clone(),
        allow_private: row.try_get("allow_private_network")?,
        spec,
    }))
}

impl Store {
    pub async fn remote_servers(&self) -> Result<Vec<RemoteServer>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!("{SERVERS} order by e.id")))
            .fetch_all(&self.pool)
            .await?;
        rows.iter().filter_map(|r| remote(r).transpose()).collect()
    }

    pub async fn remote_server(&self, entry: Uuid) -> Result<Option<RemoteServer>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!("{SERVERS} and e.id = $1")))
            .bind(entry)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| remote(&r)).transpose()?.flatten())
    }

    /// The servers never checked at their URL, or due again. One whose entry
    /// went back to `auto` after only its address was checked is due at once:
    /// `unknown` with no failure counted is left by nothing else. Entries that
    /// settle their sign-in come first: they are served until they are checked.
    pub async fn due_checks(&self, now: OffsetDateTime) -> Result<Vec<RemoteServer>> {
        let later: Vec<(Uuid, String, bool)> = sqlx::query_as(
            "select entry_id, url, mode = 'unknown' and failures = 0 \
             from mcp_server_sign_in where next_check_at > $1",
        )
        .bind(now)
        .fetch_all(&self.pool)
        .await?;
        let mut servers = self.remote_servers().await?;
        servers.retain(|s| {
            !later.iter().any(|(entry, url, address_only)| {
                *entry == s.entry && *url == s.url && (s.spec.settles_sign_in() || !address_only)
            })
        });
        servers.sort_by_key(|s| !s.spec.settles_sign_in());
        Ok(servers)
    }

    /// Records a check and when the next is due: after 1, 5 and then every
    /// 30 minutes while it can't be used (a failed DNS lookup may be over
    /// soon), else daily. A server that has challenged stays `oauth`.
    pub async fn record_check(
        &self,
        entry: Uuid,
        url: &str,
        state: &ServerState,
        now: OffsetDateTime,
    ) -> Result<()> {
        let challenged: Option<bool> = sqlx::query_scalar(
            "select challenged from mcp_server_sign_in where entry_id = $1 and url = $2",
        )
        .bind(entry)
        .bind(url)
        .fetch_optional(&self.pool)
        .await?;
        let state = if challenged == Some(true) {
            &ServerState::OAuth
        } else {
            state
        };
        self.record_server_state(entry, url, state).await?;
        let retry = matches!(state, ServerState::Unknown | ServerState::Unsupported(_));
        self.schedule_check(entry, url, retry, now).await
    }

    /// Records a check of the host and address alone, for an entry that
    /// settles its sign-in. The next is due as in [`Store::record_check`]. A
    /// refusal counts even for a server that has challenged: the entry, not
    /// the challenge, says how people sign in. A failed lookup keeps what the
    /// last check found: in, or out if that was a refusal.
    pub async fn record_address_check(
        &self,
        entry: Uuid,
        url: &str,
        found: Result<(), AddressError>,
        now: OffsetDateTime,
    ) -> Result<()> {
        let retry = found.is_err();
        let state = match found {
            Ok(()) => Some(ServerState::Unknown),
            Err(AddressError::Refused(why)) => Some(ServerState::Unsupported(why)),
            Err(AddressError::Unresolved) => None,
        };
        if let Some(state) = state {
            self.record_server_state(entry, url, &state).await?;
        } else {
            // A row for the next check's time. `unknown` is what no row means,
            // so nobody is notified.
            sqlx::query(
                "insert into mcp_server_sign_in (entry_id, url, mode) \
                 values ($1, $2, 'unknown') on conflict do nothing",
            )
            .bind(entry)
            .bind(url)
            .execute(&self.pool)
            .await?;
        }
        self.schedule_check(entry, url, retry, now).await
    }

    async fn schedule_check(
        &self,
        entry: Uuid,
        url: &str,
        retry: bool,
        now: OffsetDateTime,
    ) -> Result<()> {
        sqlx::query(
            "update mcp_server_sign_in set \
             failures = case when $3 then least(failures + 1, 3) else 0 end, \
             next_check_at = $4::timestamptz + case when not $3 then interval '1 day' \
                 when failures = 0 then interval '1 minute' \
                 when failures = 1 then interval '5 minutes' \
                 else interval '30 minutes' end \
             where entry_id = $1 and url = $2",
        )
        .bind(entry)
        .bind(url)
        .bind(retry)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// A real call was challenged, and the server's metadata is good.
    pub async fn record_challenge(&self, entry: Uuid, url: &str) -> Result<()> {
        self.record_server_state(entry, url, &ServerState::OAuth)
            .await?;
        sqlx::query(
            "update mcp_server_sign_in set challenged = true where entry_id = $1 and url = $2",
        )
        .bind(entry)
        .bind(url)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Keeps a flow under its `state`, for as long as a link lasts.
    pub async fn save_connect_flow(
        &self,
        secret_box: &SecretBox,
        state: &str,
        flow: &ConnectFlow,
        now: OffsetDateTime,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("delete from mcp_connect_flows where expires_at <= $1")
            .bind(now)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "insert into mcp_connect_flows (state_sha256, link_sha256, browser_sha256, \
             verifier_ciphertext, issuer, redirect_uri, generation, metadata, expires_at) \
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(&hash_secret(state)[..])
        .bind(&flow.link[..])
        .bind(&flow.browser_sha256[..])
        .bind(secret_box.seal(flow.verifier.expose().as_bytes()))
        .bind(&flow.issuer)
        .bind(&flow.redirect_uri)
        .bind(flow.generation)
        .bind(&flow.metadata)
        .bind(now + CONNECT_LINK_LIFETIME)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Takes a flow, once.
    pub async fn take_connect_flow(
        &self,
        secret_box: &SecretBox,
        state: &str,
        now: OffsetDateTime,
    ) -> Result<Option<ConnectFlow>> {
        let row = sqlx::query("delete from mcp_connect_flows where state_sha256 = $1 returning *")
            .bind(&hash_secret(state)[..])
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else { return Ok(None) };
        if row.try_get::<OffsetDateTime, _>("expires_at")? <= now {
            return Ok(None);
        }
        let sha = |column: &str| -> Result<[u8; 32]> {
            row.try_get::<Vec<u8>, _>(column)?
                .try_into()
                .map_err(|_| bad_column("flow hash", "not 32 bytes"))
        };
        Ok(Some(ConnectFlow {
            link: sha("link_sha256")?,
            browser_sha256: sha("browser_sha256")?,
            verifier: open(
                secret_box,
                &row.try_get::<Vec<u8>, _>("verifier_ciphertext")?,
            )?,
            issuer: row.try_get("issuer")?,
            redirect_uri: row.try_get("redirect_uri")?,
            generation: row.try_get("generation")?,
            metadata: row.try_get("metadata")?,
        }))
    }
}
