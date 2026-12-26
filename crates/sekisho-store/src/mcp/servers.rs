//! The remote servers of environments, and Sekisho's OAuth clients at them.

use std::collections::{BTreeSet, HashMap};

use sekisho_catalog::model::{
    ConfigTarget, EntrySpec, McpRuntime, McpServerSpec, ServerInstructions, SignIn,
};
use sekisho_catalog::names::EntryKind;
use sekisho_core::audit::{AuditContext, Target};
use sekisho_core::secret::Secret;
use sekisho_core::secret_box::SecretBox;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use super::connections::{open, retire};
use super::names::targets;
use crate::audit::change::{McpClientRecord, change_event, entry_path, record_change};
use crate::audit::record;
use crate::catalog::EntryKey;
use crate::error::bad_column;
use crate::notify::{ChangeKind, notify};
use crate::{Result, Store};

/// One remote server of an environment, as the gateway and the hook see it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvServer {
    /// Its name on the endpoint.
    pub target: String,
    pub entry: EntryKey,
    pub entry_id: Uuid,
    pub url: String,
    pub cap: ScopeCap,
    pub tools: Option<Vec<String>>,
    pub fixed_headers: Vec<(String, String)>,
    pub sign_in: ServerSignIn,
    /// The entry says `instructions: keep` (D296): what the server says in
    /// `instructions` reaches the coding tool.
    pub keep_instructions: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerSignIn {
    /// Not checked yet.
    Unknown,
    None,
    OAuth,
    /// The person supplies one header.
    PersonalHeader {
        name: String,
        prefix: Option<String>,
    },
    /// Why, shown to admins.
    Unsupported(String),
}

/// What a check of a server found (D261), for one URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerState {
    Unknown,
    None,
    OAuth,
    Unsupported(String),
}

/// The most that may be asked for: `None` is uncapped, `Some(vec![])` lets
/// nobody connect. Sorted, unique.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ScopeCap(pub Option<Vec<String>>);

/// What both the entry's list and the environment's allow.
pub fn effective_cap(entry: Option<&[String]>, env: Option<&[String]>) -> ScopeCap {
    let set = |list: &[String]| list.iter().cloned().collect::<BTreeSet<String>>();
    let cap = match (entry.map(set), env.map(set)) {
        (Some(a), Some(b)) => Some(a.intersection(&b).cloned().collect()),
        (Some(a), None) => Some(a.into_iter().collect()),
        (None, Some(b)) => Some(b.into_iter().collect()),
        (None, None) => None,
    };
    ScopeCap(cap)
}

/// Headers Sekisho never lets a catalog set: they carry the connection, the
/// protocol or Sekisho's own answers.
fn reserved(header: &str) -> bool {
    let h = header.to_ascii_lowercase();
    h.starts_with("mcp-")
        || h.starts_with("x-sekisho-")
        || matches!(
            h.as_str(),
            "host"
                | "cookie"
                | "connection"
                | "keep-alive"
                | "proxy-authenticate"
                | "proxy-authorization"
                | "proxy-connection"
                | "te"
                | "trailer"
                | "transfer-encoding"
                | "upgrade"
        )
}

/// The headers with a fixed value, and how a person signs in.
fn headers_and_sign_in(
    spec: &McpServerSpec,
    found: Option<ServerState>,
) -> (Vec<(String, String)>, ServerSignIn) {
    let mut fixed = Vec::new();
    let mut personal = Vec::new();
    let mut refused = Vec::new();
    for field in &spec.config {
        if field.target != ConfigTarget::Header {
            continue;
        }
        if reserved(&field.key) {
            refused.push(field.key.as_str());
            continue;
        }
        match &field.value {
            Some(value) => fixed.push((field.key.clone(), value.clone())),
            None => personal.push((field.key.clone(), field.prefix.clone())),
        }
    }
    let sign_in = if !refused.is_empty() {
        ServerSignIn::Unsupported(format!(
            "Sekisho doesn't send the header {}",
            refused.join(", ")
        ))
    } else if let Some(ServerState::Unsupported(why)) = &found {
        ServerSignIn::Unsupported(why.clone())
    } else if personal.len() > 1 {
        ServerSignIn::Unsupported("it needs more than one header of each person's own".into())
    } else if let Some((name, prefix)) = personal.pop() {
        ServerSignIn::PersonalHeader { name, prefix }
    } else if spec.sign_in == SignIn::None {
        ServerSignIn::None
    } else if spec.sign_in == SignIn::Oauth || spec.static_oauth || spec.oauth_scopes.is_some() {
        ServerSignIn::OAuth
    } else {
        match found {
            Some(ServerState::None) => ServerSignIn::None,
            Some(ServerState::OAuth) => ServerSignIn::OAuth,
            _ => ServerSignIn::Unknown,
        }
    };
    (fixed, sign_in)
}

/// [`Store::env_servers`] inside a transaction, which sees its own writes.
/// Quarantined entries are included, marked, for pruning.
pub(crate) async fn servers_in(
    conn: &mut PgConnection,
    environments: &[Uuid],
) -> Result<HashMap<Uuid, Vec<(EnvServer, bool)>>> {
    let catalogs = crate::environments::catalogs_in(conn, environments).await?;
    let revisions: Vec<Uuid> = catalogs
        .values()
        .flatten()
        .filter(|d| d.key.kind == EntryKind::McpServer && !d.removed)
        .filter_map(|d| d.revision)
        .collect();
    let rows: Vec<(Uuid, Uuid, serde_json::Value)> =
        sqlx::query_as("select id, entry_id, spec from catalog_revisions where id = any($1)")
            .bind(&revisions)
            .fetch_all(&mut *conn)
            .await?;
    let mut specs = HashMap::new();
    for (revision, entry, spec) in rows {
        let spec: EntrySpec = serde_json::from_value(spec)
            .map_err(|e| bad_column("revision spec", &e.to_string()))?;
        if let EntrySpec::McpServer(spec) = spec {
            specs.insert(revision, (entry, spec));
        }
    }
    let entries: Vec<Uuid> = specs.values().map(|(entry, _)| *entry).collect();
    let rows: Vec<(Uuid, String, String, Option<String>)> = sqlx::query_as(
        "select entry_id, url, mode, metadata->>'reason' from mcp_server_sign_in \
         where entry_id = any($1)",
    )
    .bind(&entries)
    .fetch_all(&mut *conn)
    .await?;
    let mut found = HashMap::new();
    for (entry, url, mode, reason) in rows {
        let state = match mode.as_str() {
            "unknown" => ServerState::Unknown,
            "none" => ServerState::None,
            "oauth" => ServerState::OAuth,
            "unsupported" => ServerState::Unsupported(reason.unwrap_or_default()),
            other => return Err(bad_column("sign-in mode", other)),
        };
        found.insert((entry, url), state);
    }
    let mut out = HashMap::new();
    for env in environments {
        let mut list = Vec::new();
        for d in catalogs.get(env).into_iter().flatten() {
            let Some((entry_id, spec)) = d.revision.and_then(|r| specs.get(&r)) else {
                continue;
            };
            let McpRuntime::Remote { url } = &spec.runtime else {
                continue;
            };
            let state = found.get(&(*entry_id, url.clone())).cloned();
            let (fixed_headers, sign_in) = headers_and_sign_in(spec, state);
            list.push((
                EnvServer {
                    target: String::new(),
                    entry: d.key.clone(),
                    entry_id: *entry_id,
                    url: url.clone(),
                    cap: effective_cap(spec.oauth_scopes.as_deref(), d.scopes.as_deref()),
                    tools: d.tools.clone(),
                    fixed_headers,
                    sign_in,
                    keep_instructions: spec.instructions == ServerInstructions::Keep,
                },
                d.quarantined,
            ));
        }
        out.insert(*env, list);
    }
    Ok(out)
}

/// The remote servers worth probing for agents' tools, each once: applied,
/// not removed and not quarantined, and listed by an environment or by one of
/// its unquarantined toolkits. What differs by environment (the allowed
/// tools, the scopes, the name on the endpoint) is left empty or as the entry
/// says: a probe asks the server what it has, not what an environment allows.
/// Cheaper than [`servers_in`] for every environment, which is what runs
/// every few seconds.
pub(crate) async fn probe_candidates(conn: &mut PgConnection) -> Result<Vec<EnvServer>> {
    let rows: Vec<(Uuid, String, String, Uuid)> = sqlx::query_as(
        "select c.id, s.name, c.name, c.applied_revision_id \
         from catalog_entries c join catalog_sources s on s.id = c.source_id \
         where c.kind = 'mcp_server' and c.removed_at is null and c.quarantined_at is null \
           and c.applied_revision_id is not null \
           and (exists (select 1 from environment_entries ee where ee.entry_id = c.id) \
             or exists (select 1 from environment_entries ee \
                join catalog_entries t on t.id = ee.entry_id and t.quarantined_at is null \
                join catalog_toolkit_members m on m.revision_id = t.applied_revision_id \
                where ee.kind = 'toolkit' and m.entry_id = c.id)) \
         order by c.id",
    )
    .fetch_all(&mut *conn)
    .await?;
    let revisions: Vec<Uuid> = rows.iter().map(|r| r.3).collect();
    let specs: Vec<(Uuid, serde_json::Value)> =
        sqlx::query_as("select id, spec from catalog_revisions where id = any($1)")
            .bind(&revisions)
            .fetch_all(&mut *conn)
            .await?;
    let specs: HashMap<Uuid, McpServerSpec> = specs
        .into_iter()
        .filter_map(
            |(revision, spec)| match serde_json::from_value::<EntrySpec>(spec) {
                Ok(EntrySpec::McpServer(spec)) => Some(Ok((revision, spec))),
                Ok(_) => None,
                Err(e) => Some(Err(bad_column("revision spec", &e.to_string()))),
            },
        )
        .collect::<Result<_>>()?;
    let entries: Vec<Uuid> = rows.iter().map(|r| r.0).collect();
    let states: Vec<(Uuid, String, String, Option<String>)> = sqlx::query_as(
        "select entry_id, url, mode, metadata->>'reason' from mcp_server_sign_in \
         where entry_id = any($1)",
    )
    .bind(&entries)
    .fetch_all(&mut *conn)
    .await?;
    let mut found = HashMap::new();
    for (entry, url, mode, reason) in states {
        let state = match mode.as_str() {
            "unknown" => ServerState::Unknown,
            "none" => ServerState::None,
            "oauth" => ServerState::OAuth,
            "unsupported" => ServerState::Unsupported(reason.unwrap_or_default()),
            other => return Err(bad_column("sign-in mode", other)),
        };
        found.insert((entry, url), state);
    }
    let mut out = Vec::new();
    for (entry_id, source, name, revision) in rows {
        // Two entries may share a revision only by being the same entry.
        let Some(spec) = specs.get(&revision) else {
            continue;
        };
        let McpRuntime::Remote { url } = &spec.runtime else {
            continue;
        };
        let state = found.get(&(entry_id, url.clone())).cloned();
        let (fixed_headers, sign_in) = headers_and_sign_in(spec, state);
        out.push(EnvServer {
            target: String::new(),
            entry: EntryKey {
                kind: EntryKind::McpServer,
                source: crate::catalog::source_name(&source)?,
                name: crate::catalog::entry_name(&name)?,
            },
            entry_id,
            url: url.clone(),
            cap: effective_cap(spec.oauth_scopes.as_deref(), None),
            tools: None,
            fixed_headers,
            sign_in,
            keep_instructions: spec.instructions == ServerInstructions::Keep,
        });
    }
    Ok(out)
}

/// [`Store::env_servers`] on one connection.
pub(crate) async fn env_servers_in(
    conn: &mut PgConnection,
    environments: &[Uuid],
) -> Result<HashMap<Uuid, Result<Vec<EnvServer>, String>>> {
    let all = servers_in(conn, environments).await?;
    Ok(all
        .into_iter()
        .map(|(env, list)| {
            let mut list: Vec<EnvServer> = list
                .into_iter()
                .filter(|(_, quarantined)| !quarantined)
                .map(|(s, _)| s)
                .collect();
            let names: Vec<(&str, &str)> = list
                .iter()
                .map(|s| (s.entry.source.as_str(), s.entry.name.as_str()))
                .collect();
            let named = targets(&names).map(|names| {
                for (server, target) in list.iter_mut().zip(names) {
                    server.target = target;
                }
                list
            });
            (env, named)
        })
        .collect())
}

/// Whose client Sekisho is at a server, when it registered itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisteredKind {
    Cimd,
    Dynamic,
}

impl RegisteredKind {
    fn as_str(self) -> &'static str {
        match self {
            RegisteredKind::Cimd => "cimd",
            RegisteredKind::Dynamic => "dynamic",
        }
    }
}

/// Sekisho's OAuth client at a server's authorization server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthServerClient {
    pub id: Uuid,
    /// An admin registered it.
    pub admin: bool,
    pub client_id: String,
    pub secret: Option<Secret>,
}

fn client_row(secret_box: &SecretBox, row: &sqlx::postgres::PgRow) -> Result<OAuthServerClient> {
    let sealed: Option<Vec<u8>> = row.try_get("secret_ciphertext")?;
    Ok(OAuthServerClient {
        id: row.try_get("id")?,
        admin: row.try_get::<String, _>("kind")? == "admin",
        client_id: row.try_get("client_id")?,
        secret: sealed.map(|s| open(secret_box, &s)).transpose()?,
    })
}

/// Drops replaced clients that no connection uses any more.
pub(super) async fn drop_unused_clients(conn: &mut PgConnection) -> Result<()> {
    sqlx::query(
        "delete from mcp_oauth_clients c where replaced_at is not null and not exists \
         (select 1 from mcp_connections m where m.oauth_client_id = c.id)",
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// One change to an entry's admin clients at a time.
async fn lock_clients(conn: &mut PgConnection, entry: Uuid) -> Result<()> {
    sqlx::query("select 1 from catalog_entries where id = $1 for no key update")
        .bind(entry)
        .execute(conn)
        .await?;
    Ok(())
}

/// What a client's records are about.
fn client_target(id: Uuid, server: &EntryKey) -> Target {
    Target {
        kind: "mcp_client",
        id: Some(id.to_string()),
        name: Some(entry_path(server)),
    }
}

impl Store {
    /// The remote servers of each environment, without quarantined, removed
    /// and unapplied ones. An environment whose names clash gets the reason
    /// instead.
    pub async fn env_servers(
        &self,
        environments: &[Uuid],
    ) -> Result<HashMap<Uuid, Result<Vec<EnvServer>, String>>> {
        let mut conn = self.pool.acquire().await?;
        env_servers_in(&mut conn, environments).await
    }

    /// Records what a check of the entry's server at `url` found.
    pub async fn record_server_state(
        &self,
        entry: Uuid,
        url: &str,
        state: &ServerState,
    ) -> Result<()> {
        let (mode, metadata) = match state {
            ServerState::Unknown => ("unknown", None),
            ServerState::None => ("none", None),
            ServerState::OAuth => ("oauth", None),
            ServerState::Unsupported(why) => {
                ("unsupported", Some(serde_json::json!({ "reason": why })))
            }
        };
        let mut tx = self.pool.begin().await?;
        let changed = sqlx::query(
            "insert into mcp_server_sign_in as s (entry_id, url, mode, metadata, checked_at) \
             values ($1, $2, $3, $4, now()) on conflict (entry_id, url) do update \
             set mode = excluded.mode, metadata = excluded.metadata, checked_at = now() \
             where s.mode <> excluded.mode or s.metadata is distinct from excluded.metadata",
        )
        .bind(entry)
        .bind(url)
        .bind(mode)
        .bind(metadata)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed > 0 {
            notify(&mut tx, ChangeKind::McpServers).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Sets the admin's client for an entry's server at `issuer`. The one
    /// before is kept for the connections it issued, and no others. The
    /// secret is always given, so the call is always recorded.
    pub async fn set_admin_oauth_client(
        &self,
        secret_box: &SecretBox,
        entry: &EntryKey,
        issuer: &str,
        client_id: &str,
        secret: &Secret,
        ctx: &AuditContext,
    ) -> Result<Uuid> {
        let key = entry;
        let entry = self.entry_id(key).await?;
        let mut tx = self.pool.begin().await?;
        lock_clients(&mut tx, entry).await?;
        let was: Option<(String, String)> = sqlx::query_as(
            "update mcp_oauth_clients set replaced_at = now() \
             where entry_id = $1 and kind = 'admin' and replaced_at is null \
             returning issuer, client_id",
        )
        .bind(entry)
        .fetch_optional(&mut *tx)
        .await?;
        let id: Uuid = sqlx::query_scalar(
            "insert into mcp_oauth_clients \
             (entry_id, issuer, kind, client_id, secret_ciphertext) \
             values ($1, $2, 'admin', $3, $4) returning id",
        )
        .bind(entry)
        .bind(issuer)
        .bind(client_id)
        .bind(secret_box.seal(secret.expose().as_bytes()))
        .fetch_one(&mut *tx)
        .await?;
        drop_unused_clients(&mut tx).await?;
        let event = change_event(
            ctx,
            "mcp_client.set",
            client_target(id, key),
            was.map(|(issuer, id)| McpClientRecord::new(key, &issuer, &id))
                .as_ref(),
            Some(&McpClientRecord::new(key, issuer, client_id)),
            OffsetDateTime::now_utc(),
        )
        .with_details(serde_json::json!({ "secret_replaced": true }));
        record(&mut tx, &event).await?;
        notify(&mut tx, ChangeKind::McpServers).await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Removes the entry's admin clients, ending their connections. The record
    /// is of the current one; replaced ones kept for older connections go
    /// with it.
    pub async fn delete_admin_oauth_client(
        &self,
        entry: &EntryKey,
        ctx: &AuditContext,
    ) -> Result<()> {
        let key = entry;
        let entry = self.entry_id(key).await?;
        let mut tx = self.pool.begin().await?;
        // Before the connections are read: a client set meanwhile would
        // otherwise outlive the deletion, which found only the one it replaced.
        lock_clients(&mut tx, entry).await?;
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "select m.id from mcp_connections m \
             join mcp_oauth_clients c on c.id = m.oauth_client_id \
             where c.entry_id = $1 and c.kind = 'admin' for update of m",
        )
        .bind(entry)
        .fetch_all(&mut *tx)
        .await?;
        let ended: Vec<_> = ids.into_iter().map(|id| (id, "client_removed")).collect();
        let now = OffsetDateTime::now_utc();
        retire(&mut tx, &ended, ctx, now).await?;
        let gone: Vec<(Uuid, String, String, bool)> = sqlx::query_as(
            "delete from mcp_oauth_clients where entry_id = $1 and kind = 'admin' \
             returning id, issuer, client_id, replaced_at is null",
        )
        .bind(entry)
        .fetch_all(&mut *tx)
        .await?;
        if gone.is_empty() {
            return Ok(());
        }
        if let Some((id, issuer, client_id, _)) = gone.iter().find(|c| c.3) {
            record_change(
                &mut tx,
                ctx,
                "mcp_client.deleted",
                client_target(*id, key),
                Some(&McpClientRecord::new(key, issuer, client_id)),
                None,
                now,
            )
            .await?;
        }
        notify(&mut tx, ChangeKind::McpServers).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Keeps a client Sekisho registered at `issuer`, and returns the one to
    /// use: the first, when two were registered at once.
    pub async fn save_registered_client(
        &self,
        secret_box: &SecretBox,
        entry: Uuid,
        issuer: &str,
        kind: RegisteredKind,
        client_id: &str,
        secret: Option<&Secret>,
    ) -> Result<OAuthServerClient> {
        let mut conn = self.pool.acquire().await?;
        sqlx::query(
            "insert into mcp_oauth_clients \
             (entry_id, issuer, kind, client_id, secret_ciphertext) \
             values ($1, $2, $3, $4, $5) \
             on conflict (entry_id, issuer, kind) where replaced_at is null do nothing",
        )
        .bind(entry)
        .bind(issuer)
        .bind(kind.as_str())
        .bind(client_id)
        .bind(secret.map(|s| secret_box.seal(s.expose().as_bytes())))
        .execute(&mut *conn)
        .await?;
        drop(conn);
        self.client_where(secret_box, entry, issuer, &[kind.as_str()])
            .await?
            .ok_or(crate::StoreError::NotFound)
    }

    /// Sekisho's current client for an entry's server at `issuer`: the
    /// admin's, else its metadata document, else a registered one.
    pub async fn server_oauth_client(
        &self,
        secret_box: &SecretBox,
        entry: Uuid,
        issuer: &str,
    ) -> Result<Option<OAuthServerClient>> {
        self.client_where(secret_box, entry, issuer, &["admin", "cimd", "dynamic"])
            .await
    }

    /// The issuer the admin's current client belongs to, if there is one.
    pub async fn admin_client_issuer(&self, entry: Uuid) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            "select issuer from mcp_oauth_clients \
             where entry_id = $1 and kind = 'admin' and replaced_at is null",
        )
        .bind(entry)
        .fetch_optional(&self.pool)
        .await?)
    }

    /// A client by its row, replaced ones too: what issued a connection.
    pub async fn oauth_client_by_id(
        &self,
        secret_box: &SecretBox,
        id: Uuid,
    ) -> Result<Option<OAuthServerClient>> {
        let row = sqlx::query(
            "select id, kind, client_id, secret_ciphertext from mcp_oauth_clients where id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| client_row(secret_box, &row)).transpose()
    }

    async fn client_where(
        &self,
        secret_box: &SecretBox,
        entry: Uuid,
        issuer: &str,
        kinds: &[&str],
    ) -> Result<Option<OAuthServerClient>> {
        let row = sqlx::query(
            "select id, kind, client_id, secret_ciphertext from mcp_oauth_clients \
             where entry_id = $1 and issuer = $2 and kind = any($3) and replaced_at is null \
             order by array_position(array['admin', 'cimd', 'dynamic'], kind) limit 1",
        )
        .bind(entry)
        .bind(issuer)
        .bind(kinds)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| client_row(secret_box, &row)).transpose()
    }
}
