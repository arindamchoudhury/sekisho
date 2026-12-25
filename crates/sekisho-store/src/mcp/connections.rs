//! A person's connections: one per server, URL and scope cap (D260).

use std::collections::{HashMap, HashSet};
use std::fmt;

use sekisho_catalog::names::EntryKind;
use sekisho_core::audit::{AuditContext, Outcome, URL_MAX, cut, listed};
use sekisho_core::secret::Secret;
use sekisho_core::secret_box::SecretBox;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Postgres, Row, Transaction};
use time::OffsetDateTime;
use url::Url;
use uuid::Uuid;

use super::servers::{EnvServer, ScopeCap, drop_unused_clients, servers_in};
use crate::catalog::{EntryKey, entry_name, source_name};
use crate::error::bad_column;
use crate::notify::{ChangeKind, notify};
use crate::sessions::person;
use crate::{Result, Store, StoreError, audit};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ConnectionKey {
    pub user: Uuid,
    pub entry: Uuid,
    pub url: String,
    pub cap: ScopeCap,
}

#[derive(Clone, Debug)]
pub struct NewConnection {
    pub access: Secret,
    pub refresh: Option<Secret>,
    pub expires_at: Option<OffsetDateTime>,
    pub scopes: Vec<String>,
    /// What issued the tokens; `None` for a personal header.
    pub issued_by: Option<IssuedBy>,
}

/// A connection refreshes and revokes only with what issued it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssuedBy {
    /// Sekisho's client's row.
    pub client: Uuid,
    pub issuer: String,
    pub token_endpoint: Url,
    pub revocation_endpoint: Option<Url>,
    /// The `resource` its tokens are for.
    pub resource: String,
    /// The client's secret goes in the body.
    pub secret_in_body: bool,
}

/// A connection without its tokens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionInfo {
    pub id: Uuid,
    pub entry: EntryKey,
    pub url: String,
    pub cap: ScopeCap,
    pub needs_sign_in: bool,
    pub scopes: Vec<String>,
    pub wanted_scopes: Vec<String>,
    pub updated_at: OffsetDateTime,
}

/// What to revoke at the server, now deleted here.
#[derive(Clone, Debug)]
pub struct Disconnected {
    pub issued_by: Option<IssuedBy>,
    /// The client to revoke as.
    pub client: Option<RevocationClient>,
    /// The refresh token first, if any, then the access token.
    pub tokens: Vec<Secret>,
    /// The server's source's, for the revocation request.
    pub allow_private: bool,
}

#[derive(Clone, Debug)]
pub struct RevocationClient {
    pub client_id: String,
    pub secret: Option<Secret>,
}

pub(super) fn open(secret_box: &SecretBox, sealed: &[u8]) -> Result<Secret> {
    String::from_utf8(secret_box.open(sealed)?)
        .map(Secret::new)
        .map_err(|_| bad_column("MCP secret", "not UTF-8"))
}

fn url(s: &str) -> Result<Url> {
    Url::parse(s).map_err(|_| bad_column("endpoint", s))
}

pub(super) fn cap_sha256(cap: &ScopeCap) -> Vec<u8> {
    let json = serde_json::to_vec(&cap.0).expect("a list of strings serialises");
    Sha256::digest(json).to_vec()
}

/// The server a row names by its entry's `name` and its source's, `source`.
fn server_key(row: &PgRow) -> Result<EntryKey> {
    Ok(EntryKey {
        kind: EntryKind::McpServer,
        source: source_name(&row.try_get::<String, _>("source")?)?,
        name: entry_name(&row.try_get::<String, _>("name")?)?,
    })
}

fn issued_by(row: &PgRow, client: &str) -> Result<Option<IssuedBy>> {
    let Some(client) = row.try_get::<Option<Uuid>, _>(client)? else {
        return Ok(None);
    };
    let revocation: Option<String> = row.try_get("revocation_endpoint")?;
    Ok(Some(IssuedBy {
        client,
        issuer: row.try_get("issuer")?,
        token_endpoint: url(&row.try_get::<String, _>("token_endpoint")?)?,
        revocation_endpoint: revocation.as_deref().map(url).transpose()?,
        resource: row
            .try_get::<Option<String>, _>("resource")?
            .unwrap_or_default(),
        secret_in_body: row.try_get("secret_in_body")?,
    }))
}

fn sealed_tokens(row: &PgRow, secret_box: &SecretBox) -> Result<(Secret, Option<Secret>)> {
    let access = open(secret_box, &row.try_get::<Vec<u8>, _>("access_ciphertext")?)?;
    let refresh: Option<Vec<u8>> = row.try_get("refresh_ciphertext")?;
    let refresh = refresh.map(|r| open(secret_box, &r)).transpose()?;
    Ok((access, refresh))
}

/// What a record says of a connection: never its tokens.
fn details(id: Uuid, server: &EntryKey, url: &str, scopes: &[String]) -> Value {
    json!({
        "connection": id,
        "server": format!("{}@{}", server.name, server.source),
        "url": cut(url, URL_MAX),
        "scopes": listed(scopes),
    })
}

/// Records the end of these connections, whose rows are locked here and still
/// there: who they belong to and what they reached goes with them.
async fn record_ended(
    conn: &mut PgConnection,
    reasons: &HashMap<Uuid, &'static str>,
    ctx: &AuditContext,
    now: OffsetDateTime,
) -> Result<()> {
    let ids: Vec<Uuid> = reasons.keys().copied().collect();
    let rows = sqlx::query(
        "select m.id, m.user_id, u.email, s.name as source, e.name, m.url, m.scopes \
         from mcp_connections m join users u on u.id = m.user_id \
         join catalog_entries e on e.id = m.entry_id \
         join catalog_sources s on s.id = e.source_id \
         where m.id = any($1) order by m.id for update of m",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    let mut events = Vec::with_capacity(rows.len());
    for row in &rows {
        let id: Uuid = row.try_get("id")?;
        let server = server_key(row)?;
        let (url, scopes): (String, Vec<String>) = (row.try_get("url")?, row.try_get("scopes")?);
        events.push(
            ctx.event("account.disconnected", Outcome::Success, now)
                .with_reason(reasons[&id])
                .with_target(person(row.try_get("user_id")?, row.try_get("email")?))
                .with_details(details(id, &server, &url, &scopes)),
        );
    }
    audit::record_many(conn, &events).await
}

/// Deletes these connections, each for its reason, queueing their tokens for
/// revocation where the server can revoke them.
pub(super) async fn retire(
    conn: &mut PgConnection,
    ended: &[(Uuid, &'static str)],
    ctx: &AuditContext,
    now: OffsetDateTime,
) -> Result<()> {
    if ended.is_empty() {
        return Ok(());
    }
    let reasons: HashMap<Uuid, &'static str> = ended.iter().copied().collect();
    record_ended(conn, &reasons, ctx, now).await?;
    let ids: Vec<Uuid> = reasons.into_keys().collect();
    sqlx::query(
        "insert into mcp_revocations (client, client_id, secret_ciphertext, issuer, \
         token_endpoint, revocation_endpoint, resource, secret_in_body, access_ciphertext, refresh_ciphertext, allow_private) \
         select c.id, c.client_id, c.secret_ciphertext, m.issuer, m.token_endpoint, \
         m.revocation_endpoint, coalesce(m.resource, ''), m.secret_in_body, m.access_ciphertext, m.refresh_ciphertext, s.allow_private_network \
         from mcp_connections m join mcp_oauth_clients c on c.id = m.oauth_client_id \
         join catalog_entries e on e.id = m.entry_id join catalog_sources s on s.id = e.source_id \
         where m.id = any($1) and m.revocation_endpoint is not null",
    )
    .bind(&ids)
    .execute(&mut *conn)
    .await?;
    sqlx::query("delete from mcp_connections where id = any($1)")
        .bind(&ids)
        .execute(&mut *conn)
        .await?;
    drop_unused_clients(conn).await?;
    notify(conn, ChangeKind::McpConnections).await?;
    Ok(())
}

/// People who may no longer act, for `reason`: their connections and links
/// go.
pub(crate) async fn forget_users(
    conn: &mut PgConnection,
    users: &[Uuid],
    reason: &'static str,
    ctx: &AuditContext,
    now: OffsetDateTime,
) -> Result<()> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "select id from mcp_connections where user_id = any($1) order by id for update",
    )
    .bind(users)
    .fetch_all(&mut *conn)
    .await?;
    let ended: Vec<_> = ids.into_iter().map(|id| (id, reason)).collect();
    retire(conn, &ended, ctx, now).await?;
    sqlx::query("delete from mcp_connect_links where user_id = any($1)")
        .bind(users)
        .execute(&mut *conn)
        .await?;
    sqlx::query("delete from mcp_instructions where user_id = any($1)")
        .bind(users)
        .execute(conn)
        .await?;
    Ok(())
}

/// Before a source's entries are deleted.
pub(crate) async fn forget_entries_of_source(
    conn: &mut PgConnection,
    source: Uuid,
    ctx: &AuditContext,
    now: OffsetDateTime,
) -> Result<()> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "select m.id from mcp_connections m join catalog_entries e on e.id = m.entry_id \
         where e.source_id = $1 order by m.id for update of m",
    )
    .bind(source)
    .fetch_all(&mut *conn)
    .await?;
    let ended: Vec<_> = ids.into_iter().map(|id| (id, "source_removed")).collect();
    retire(conn, &ended, ctx, now).await
}

/// Retires connections that no environment can use, inside the transaction
/// that changed what environments have. A quarantine is expected to be
/// lifted, so its connections stay.
pub(crate) async fn prune(
    conn: &mut PgConnection,
    ctx: &AuditContext,
    now: OffsetDateTime,
) -> Result<()> {
    let rows = sqlx::query("select id, entry_id, url, cap from mcp_connections order by id")
        .fetch_all(&mut *conn)
        .await?;
    let has_instructions: bool =
        sqlx::query_scalar("select exists (select 1 from mcp_instructions)")
            .fetch_one(&mut *conn)
            .await?;
    if rows.is_empty() && !has_instructions {
        return Ok(());
    }
    let environments: Vec<Uuid> = sqlx::query_scalar("select id from environments")
        .fetch_all(&mut *conn)
        .await?;
    let servers: Vec<EnvServer> = servers_in(conn, &environments)
        .await?
        .into_values()
        .flatten()
        .map(|(s, _)| s)
        .collect();
    if has_instructions {
        // Kept text is for a server that still keeps it, at its URL.
        let kept: HashSet<(Uuid, String)> = servers
            .iter()
            .filter(|s| s.keep_instructions)
            .map(|s| (s.entry_id, s.url.clone()))
            .collect();
        let kept: Vec<(Uuid, String)> = kept.into_iter().collect();
        super::instructions::prune(conn, &kept).await?;
    }
    let usable: HashSet<(Uuid, String, ScopeCap)> = servers
        .into_iter()
        .map(|s| (s.entry_id, s.url, s.cap))
        .collect();
    let mut unusable = Vec::new();
    for row in rows {
        let key = (
            row.try_get("entry_id")?,
            row.try_get("url")?,
            ScopeCap(row.try_get("cap")?),
        );
        if usable.contains(&key) {
            continue;
        }
        let (entry, url, _) = &key;
        let reason = if usable.iter().any(|(e, u, _)| e == entry && u == url) {
            "cap_changed"
        } else if usable.iter().any(|(e, _, _)| e == entry) {
            "server_moved"
        } else {
            "no_environment"
        };
        unusable.push((row.try_get("id")?, reason));
    }
    retire(conn, &unusable, ctx, now).await
}

/// A connection's row, locked; dropping it changes nothing.
pub struct ConnectionLock {
    tx: Transaction<'static, Postgres>,
    row: PgRow,
    id: Uuid,
}

/// Shows which connection, not its tokens.
impl fmt::Debug for ConnectionLock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectionLock")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Writes the tokens over the row `id`, connected, one generation on.
async fn put(
    conn: &mut PgConnection,
    secret_box: &SecretBox,
    id: Uuid,
    c: &NewConnection,
) -> Result<()> {
    let seal = |s: &Secret| secret_box.seal(s.expose().as_bytes());
    let by = c.issued_by.as_ref();
    sqlx::query(
        "update mcp_connections set status = 'connected', access_ciphertext = $2, \
         refresh_ciphertext = $3, expires_at = $4, scopes = $5, wanted_scopes = '{}', \
         oauth_client_id = $6, issuer = $7, token_endpoint = $8, revocation_endpoint = $9, \
         resource = $10, secret_in_body = $11, generation = generation + 1, checked_at = null, updated_at = now() where id = $1",
    )
    .bind(id)
    .bind(seal(&c.access))
    .bind(c.refresh.as_ref().map(seal))
    .bind(c.expires_at)
    .bind(&c.scopes)
    .bind(by.map(|b| b.client))
    .bind(by.map(|b| b.issuer.as_str()))
    .bind(by.map(|b| b.token_endpoint.as_str()))
    .bind(by.and_then(|b| b.revocation_endpoint.as_ref().map(Url::as_str)))
    .bind(by.map(|b| b.resource.as_str()))
    .bind(by.is_some_and(|b| b.secret_in_body))
    .execute(&mut *conn)
    .await?;
    drop_unused_clients(conn).await?;
    notify(conn, ChangeKind::McpConnections).await?;
    Ok(())
}

impl ConnectionLock {
    /// The person must sign in again before it is used.
    pub fn signed_out(&self) -> Result<bool> {
        Ok(self.row.try_get::<String, _>("status")? == "needs_sign_in")
    }

    /// Whether the connection was made or changed less than `within` ago.
    pub fn changed_within(&self, within: std::time::Duration) -> Result<bool> {
        let at: OffsetDateTime = self.row.try_get("updated_at")?;
        Ok(OffsetDateTime::now_utc() - at < within)
    }

    /// Writes what a refresh answered, in a savepoint so a failed write can
    /// be tried again; [`ConnectionLock::commit`] keeps it.
    pub async fn try_replace(&mut self, secret_box: &SecretBox, c: &NewConnection) -> Result<()> {
        let mut savepoint = sqlx::Acquire::begin(&mut self.tx).await?;
        put(&mut savepoint, secret_box, self.id, c).await?;
        savepoint.commit().await?;
        Ok(())
    }

    pub async fn commit(self) -> Result<()> {
        self.tx.commit().await?;
        Ok(())
    }

    pub fn tokens(&self, secret_box: &SecretBox) -> Result<NewConnection> {
        let (access, refresh) = sealed_tokens(&self.row, secret_box)?;
        Ok(NewConnection {
            access,
            refresh,
            expires_at: self.row.try_get("expires_at")?,
            scopes: self.row.try_get("scopes")?,
            issued_by: issued_by(&self.row, "oauth_client_id")?,
        })
    }

    /// Stores what a refresh answered.
    pub async fn replace(mut self, secret_box: &SecretBox, c: NewConnection) -> Result<()> {
        put(&mut self.tx, secret_box, self.id, &c).await?;
        self.tx.commit().await?;
        Ok(())
    }

    /// The tokens no longer do: the person signs in again, for `wanted`
    /// scopes where the server named them.
    pub async fn needs_sign_in(mut self, wanted: Option<Vec<String>>) -> Result<()> {
        sqlx::query(
            "update mcp_connections set status = 'needs_sign_in', wanted_scopes = $2, \
             updated_at = now() where id = $1",
        )
        .bind(self.id)
        .bind(wanted.unwrap_or_default())
        .execute(&mut *self.tx)
        .await?;
        notify(&mut self.tx, ChangeKind::McpConnections).await?;
        self.tx.commit().await?;
        Ok(())
    }
}

/// [`Store::connected_keys`] on one connection.
pub(crate) async fn connected_keys_in(conn: &mut PgConnection) -> Result<Vec<ConnectionKey>> {
    let rows = sqlx::query(
        "select user_id, entry_id, url, cap from mcp_connections \
         where status = 'connected' order by id",
    )
    .fetch_all(conn)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(ConnectionKey {
                user: row.try_get("user_id")?,
                entry: row.try_get("entry_id")?,
                url: row.try_get("url")?,
                cap: ScopeCap(row.try_get("cap")?),
            })
        })
        .collect()
}

impl Store {
    /// The connection's generation, for a sign-in that is starting; 0 where
    /// there is none.
    pub async fn connection_generation(&self, k: &ConnectionKey) -> Result<i64> {
        let generation: Option<i64> = sqlx::query_scalar(
            "select generation from mcp_connections \
             where user_id = $1 and entry_id = $2 and url = $3 and cap_sha256 = $4",
        )
        .bind(k.user)
        .bind(k.entry)
        .bind(&k.url)
        .bind(cap_sha256(&k.cap))
        .fetch_optional(&self.pool)
        .await?;
        Ok(generation.unwrap_or(0))
    }

    /// Stores what a sign-in that started at `generation` got. Conflict,
    /// storing nothing, when the connection changed since and holds a scope
    /// the new token lacks: the caller revokes the token. NotFound for a
    /// person who may no longer act.
    pub async fn save_connection(
        &self,
        secret_box: &SecretBox,
        k: &ConnectionKey,
        c: NewConnection,
        generation: i64,
        ctx: &AuditContext,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        // Disabling a person waits for this, then deletes what it wrote.
        let email: String = sqlx::query_scalar(
            "select email from users where id = $1 and disabled_at is null \
             and idp_refused_at is null for share",
        )
        .bind(k.user)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;
        // A row to lock, so two first sign-ins take turns.
        let made = sqlx::query(
            "insert into mcp_connections (user_id, entry_id, url, cap_sha256, cap, status, \
             access_ciphertext, scopes, generation) \
             values ($1, $2, $3, $4, $5, 'needs_sign_in', ''::bytea, '{}', 0) \
             on conflict (user_id, entry_id, url, cap_sha256) do nothing",
        )
        .bind(k.user)
        .bind(k.entry)
        .bind(&k.url)
        .bind(cap_sha256(&k.cap))
        .bind(&k.cap.0)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let (id, stored_generation, scopes): (Uuid, i64, Vec<String>) = sqlx::query_as(
            "select id, generation, scopes from mcp_connections \
             where user_id = $1 and entry_id = $2 and url = $3 and cap_sha256 = $4 for update",
        )
        .bind(k.user)
        .bind(k.entry)
        .bind(&k.url)
        .bind(cap_sha256(&k.cap))
        .fetch_one(&mut *tx)
        .await?;
        if stored_generation != generation && scopes.iter().any(|s| !c.scopes.contains(s)) {
            return Err(StoreError::Conflict(
                "a newer sign-in finished first; start again".into(),
            ));
        }
        put(&mut tx, secret_box, id, &c).await?;
        let row = sqlx::query(
            "select s.name as source, e.name from catalog_entries e \
             join catalog_sources s on s.id = e.source_id where e.id = $1",
        )
        .bind(k.entry)
        .fetch_one(&mut *tx)
        .await?;
        let mut details = details(id, &server_key(&row)?, &k.url, &c.scopes);
        if made == 0 {
            details["replaced"] = true.into();
        }
        let event = ctx
            .event(
                "account.connected",
                Outcome::Success,
                OffsetDateTime::now_utc(),
            )
            .with_target(person(k.user, email))
            .with_details(details);
        audit::record(&mut tx, &event).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Locks the connection for a refresh. A second lock waits for the
    /// first, then sees what it left.
    pub async fn lock_connection(&self, k: &ConnectionKey) -> Result<Option<ConnectionLock>> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "select * from mcp_connections \
             where user_id = $1 and entry_id = $2 and url = $3 and cap_sha256 = $4 for update",
        )
        .bind(k.user)
        .bind(k.entry)
        .bind(&k.url)
        .bind(cap_sha256(&k.cap))
        .fetch_optional(&mut *tx)
        .await?;
        row.map(|row| {
            let id = row.try_get("id")?;
            Ok(ConnectionLock { tx, row, id })
        })
        .transpose()
    }

    /// The person's next sign-in to this connection is for `wanted` scopes
    /// (a server asked for more, D262). Its tokens, state and generation stay
    /// as they are, so it goes on working. Whether there is a connection to
    /// say so on.
    pub async fn want_scopes(&self, k: &ConnectionKey, wanted: &[String]) -> Result<bool> {
        let done = sqlx::query(
            "update mcp_connections set wanted_scopes = $5, updated_at = now() \
             where user_id = $1 and entry_id = $2 and url = $3 and cap_sha256 = $4",
        )
        .bind(k.user)
        .bind(k.entry)
        .bind(&k.url)
        .bind(cap_sha256(&k.cap))
        .bind(wanted)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// The person's connections, without tokens.
    pub async fn connections(&self, user: Uuid) -> Result<Vec<ConnectionInfo>> {
        let rows = sqlx::query(
            "select m.id, s.name as source, e.name, m.url, m.cap, m.status, m.scopes, \
             m.wanted_scopes, m.updated_at from mcp_connections m \
             join catalog_entries e on e.id = m.entry_id \
             join catalog_sources s on s.id = e.source_id \
             where m.user_id = $1 order by e.name, s.name, m.id",
        )
        .bind(user)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(ConnectionInfo {
                    id: row.try_get("id")?,
                    entry: server_key(row)?,
                    url: row.try_get("url")?,
                    cap: ScopeCap(row.try_get("cap")?),
                    needs_sign_in: row.try_get::<String, _>("status")? == "needs_sign_in",
                    scopes: row.try_get("scopes")?,
                    wanted_scopes: row.try_get("wanted_scopes")?,
                    updated_at: row.try_get("updated_at")?,
                })
            })
            .collect()
    }

    /// Deletes the person's own connection `id`, and returns what to revoke
    /// at the server.
    pub async fn disconnect(
        &self,
        secret_box: &SecretBox,
        user: Uuid,
        id: Uuid,
        ctx: &AuditContext,
    ) -> Result<Option<Disconnected>> {
        let mut tx = self.pool.begin().await?;
        let row =
            sqlx::query("select * from mcp_connections where id = $1 and user_id = $2 for update")
                .bind(id)
                .bind(user)
                .fetch_optional(&mut *tx)
                .await?;
        let Some(row) = row else { return Ok(None) };
        let issued_by = issued_by(&row, "oauth_client_id")?;
        let client = match &issued_by {
            Some(by) => {
                let (client_id, sealed): (String, Option<Vec<u8>>) = sqlx::query_as(
                    "select client_id, secret_ciphertext from mcp_oauth_clients where id = $1",
                )
                .bind(by.client)
                .fetch_one(&mut *tx)
                .await?;
                Some(RevocationClient {
                    client_id,
                    secret: sealed.map(|s| open(secret_box, &s)).transpose()?,
                })
            }
            None => None,
        };
        let (access, refresh) = sealed_tokens(&row, secret_box)?;
        super::instructions::forget(&mut tx, user, row.try_get("entry_id")?).await?;
        let allow_private: bool = sqlx::query_scalar(
            "select s.allow_private_network from catalog_entries e \
             join catalog_sources s on s.id = e.source_id where e.id = $1",
        )
        .bind(row.try_get::<Uuid, _>("entry_id")?)
        .fetch_one(&mut *tx)
        .await?;
        let reasons = HashMap::from([(id, "by_person")]);
        record_ended(&mut tx, &reasons, ctx, OffsetDateTime::now_utc()).await?;
        sqlx::query("delete from mcp_connections where id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        drop_unused_clients(&mut tx).await?;
        notify(&mut tx, ChangeKind::McpConnections).await?;
        tx.commit().await?;
        Ok(Some(Disconnected {
            issued_by,
            client,
            tokens: refresh.into_iter().chain([access]).collect(),
            allow_private,
        }))
    }

    /// Up to `limit` retired connections' tokens, each handed out once, to
    /// be revoked.
    pub async fn take_revocations(
        &self,
        secret_box: &SecretBox,
        limit: i64,
    ) -> Result<Vec<Disconnected>> {
        let rows = sqlx::query(
            "delete from mcp_revocations where id in \
             (select id from mcp_revocations order by id limit $1 for update skip locked) \
             returning *",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                let sealed: Option<Vec<u8>> = row.try_get("secret_ciphertext")?;
                let (access, refresh) = sealed_tokens(row, secret_box)?;
                Ok(Disconnected {
                    issued_by: issued_by(row, "client")?,
                    client: Some(RevocationClient {
                        client_id: row.try_get("client_id")?,
                        secret: sealed.map(|s| open(secret_box, &s)).transpose()?,
                    }),
                    tokens: refresh.into_iter().chain([access]).collect(),
                    allow_private: row.try_get("allow_private")?,
                })
            })
            .collect()
    }

    /// The keys with a usable connection, for the auth cache.
    pub async fn connected_keys(&self) -> Result<Vec<ConnectionKey>> {
        let mut conn = self.pool.acquire().await?;
        connected_keys_in(&mut conn).await
    }
}
