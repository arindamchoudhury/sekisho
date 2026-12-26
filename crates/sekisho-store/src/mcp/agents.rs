//! The A2A agents of environments: what each environment's route reaches,
//! the credential an admin gives an agent (D267), and who owns each task and
//! context ID (D290).
//!
//! The route and the hook both read [`EnvAgent`]; the gateway also reads the
//! credentials. Nothing here reaches the agent.

use std::collections::HashMap;
use std::sync::Arc;

use sekisho_a2a::{Interface, NoInterface, interface};
use sekisho_catalog::model::{A2aAgentSpec, EntrySpec, PinnedCard};
use sekisho_catalog::names::EntryKind;
use sekisho_core::audit::{AuditContext, Target};
use sekisho_core::secret::Secret;
use sekisho_core::secret_box::SecretBox;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Row};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use super::connections::open;
use super::names::named;
use crate::address::is_own_address;
use crate::audit::change::{AgentCredentialRecord, change_event, entry_path, record_change};
use crate::audit::record;
use crate::catalog::EntryKey;
use crate::error::bad_column;
use crate::notify::{ChangeKind, notify};
use crate::{Result, Store, StoreError};

/// How long an ID stays after it was last used (D290).
pub const A2A_ID_LIFETIME: Duration = Duration::days(30);
/// The most a credential's value may hold.
const MAX_CREDENTIAL_VALUE: usize = 8 * 1024;

/// One agent of an environment, as the route, the gateway and the hook see
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvAgent {
    /// Its name on the route: `/env/<env>/a2a/<target>`.
    pub target: String,
    pub entry: EntryKey,
    pub entry_id: Uuid,
    /// Where the entry says the agent is.
    pub url: String,
    /// What the catalog entry says about telling the agent who is calling
    /// (D247, D266). Use [`EnvAgent::caller_identity`], which also counts a
    /// link.
    pub catalog_caller_identity: bool,
    /// The Sekisho agent whose A2A address this entry is (its user ID), when
    /// one is linked (D341): the entry then serves only callers who hold Call
    /// on that agent, and always gets the caller token.
    pub linked: Option<Uuid>,
    /// Where and how Sekisho calls it, or why it can't.
    pub interface: Result<Interface, NoInterface>,
    /// The pinned card, only when it was asked for.
    pub card: Option<Arc<PinnedCard>>,
}

impl EnvAgent {
    /// Whether Sekisho tells the agent who is calling: the catalog says so, or
    /// the entry is a Sekisho agent's address (D160, D341), which always is.
    pub fn caller_identity(&self) -> bool {
        self.catalog_caller_identity || self.linked.is_some()
    }

    /// The interface, when there is one: the agent has a route only then.
    pub fn callable(&self) -> Option<&Interface> {
        self.interface.as_ref().ok()
    }
}

/// An agent's credential, as the gateway adds it to each call.
#[derive(Clone, Debug)]
pub struct AgentCredential {
    pub header: String,
    pub value: Secret,
}

/// What a request names or an answer reveals, once checked against who owns
/// the IDs (see [`Store::admit_a2a_ids`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdsAdmitted {
    Yes,
    /// A task the person doesn't have, or one that has expired.
    UnknownTask,
    /// A context another person owns.
    ForeignContext,
}

/// Which table a header is allowed in as an agent's credential.
///
/// Refused: names that carry the connection, the framing or Sekisho's own
/// answers, and anything that is not a header name.
pub fn check_credential_header(header: &str) -> std::result::Result<(), String> {
    if header.is_empty() || header.len() > 256 {
        return Err("the header's name must be 1 to 256 characters".into());
    }
    let token = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
    if !header.chars().all(token) {
        return Err("the header's name has characters a header name can't".into());
    }
    let h = header.to_ascii_lowercase();
    let refused = h.starts_with("x-sekisho-")
        || matches!(
            h.as_str(),
            "host"
                | "cookie"
                | "content-length"
                | "connection"
                | "keep-alive"
                | "proxy-authenticate"
                | "proxy-authorization"
                | "proxy-connection"
                | "te"
                | "trailer"
                | "transfer-encoding"
                | "upgrade"
        );
    if refused {
        return Err(format!(
            "Sekisho doesn't send the header {header} to an agent"
        ));
    }
    Ok(())
}

/// A credential's value: printable ASCII, so it is one header value.
pub fn check_credential_value(value: &str) -> std::result::Result<(), String> {
    if value.is_empty() || value.len() > MAX_CREDENTIAL_VALUE {
        return Err(format!(
            "the value must be 1 to {MAX_CREDENTIAL_VALUE} characters"
        ));
    }
    if !value.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return Err("the value may hold only printable ASCII".into());
    }
    Ok(())
}

fn sha(id: &str) -> Vec<u8> {
    Sha256::digest(id.as_bytes()).to_vec()
}

/// Where and how Sekisho calls an agent, or why it can't: the card's
/// JSON-RPC interface on the entry's own origin, and not at one of
/// Sekisho's own addresses.
fn agent_interface(
    card: Option<&PinnedCard>,
    url: &str,
    own: &crate::address::OwnAddresses,
) -> std::result::Result<Interface, NoInterface> {
    let found = match card {
        Some(card) => interface(card, url),
        None => Err(NoInterface::NoCard),
    }?;
    // By name and by literal address; a host that only resolves to
    // Sekisho's address is the sync's check (D265).
    let parsed = url::Url::parse(&found.url).ok();
    if parsed.is_none_or(|u| is_own_address(&u, &[], own)) {
        return Err(NoInterface::OwnAddress);
    }
    Ok(found)
}

/// [`Store::env_agents`] inside a transaction, which sees its own writes.
pub(crate) async fn agents_in(
    conn: &mut PgConnection,
    environments: &[Uuid],
    own: &crate::address::OwnAddresses,
    with_cards: bool,
) -> Result<HashMap<Uuid, std::result::Result<Vec<EnvAgent>, String>>> {
    let catalogs = crate::environments::catalogs_in(conn, environments).await?;
    let revisions: Vec<Uuid> = catalogs
        .values()
        .flatten()
        .filter(|d| d.key.kind == EntryKind::A2aAgent && !d.removed && !d.quarantined)
        .filter_map(|d| d.revision)
        .collect();
    let rows: Vec<(Uuid, Uuid, serde_json::Value)> =
        sqlx::query_as("select id, entry_id, spec from catalog_revisions where id = any($1)")
            .bind(&revisions)
            .fetch_all(&mut *conn)
            .await?;
    let mut specs: HashMap<Uuid, (Uuid, A2aAgentSpec)> = HashMap::new();
    for (revision, entry, spec) in rows {
        let spec: EntrySpec = serde_json::from_value(spec)
            .map_err(|e| bad_column("revision spec", &e.to_string()))?;
        if let EntrySpec::A2aAgent(spec) = spec {
            specs.insert(revision, (entry, spec));
        }
    }
    // The Sekisho agent each entry is the address of, by entry (D341): one
    // agent at most per entry.
    let entries: Vec<Uuid> = specs.values().map(|(entry, _)| *entry).collect();
    let linked: HashMap<Uuid, Uuid> =
        sqlx::query_as("select entry_id, id from agents where entry_id = any($1)")
            .bind(&entries)
            .fetch_all(&mut *conn)
            .await?
            .into_iter()
            .collect();
    let mut out = HashMap::new();
    for env in environments {
        let mut list: Vec<EnvAgent> = Vec::new();
        for d in catalogs.get(env).into_iter().flatten() {
            if d.key.kind != EntryKind::A2aAgent || d.quarantined || d.removed {
                continue;
            }
            let Some((entry_id, spec)) = d.revision.and_then(|r| specs.get(&r)) else {
                continue;
            };
            let card = spec.card.as_ref();
            let found = agent_interface(card, &spec.url, own);
            list.push(EnvAgent {
                target: String::new(),
                entry: d.key.clone(),
                entry_id: *entry_id,
                url: spec.url.clone(),
                catalog_caller_identity: spec.caller_identity,
                linked: linked.get(entry_id).copied(),
                interface: found,
                card: if with_cards {
                    card.cloned().map(Arc::new)
                } else {
                    None
                },
            });
        }
        let names: Vec<(&str, &str)> = list
            .iter()
            .map(|a| (a.entry.source.as_str(), a.entry.name.as_str()))
            .collect();
        let named = named("A2A agents", &names).map(|names| {
            for (agent, target) in list.iter_mut().zip(names) {
                agent.target = target;
            }
            list
        });
        out.insert(*env, named);
    }
    Ok(out)
}

/// What the records of an agent's credential are about.
fn credential_target(id: Uuid, agent: &EntryKey) -> Target {
    Target {
        kind: "agent_credential",
        id: Some(id.to_string()),
        name: Some(entry_path(agent)),
    }
}

impl Store {
    /// The A2A agents of each environment, without quarantined, removed and
    /// unapplied ones. An environment whose names clash gets the reason
    /// instead. `with_cards` keeps each pinned card, which is large.
    pub async fn env_agents(
        &self,
        environments: &[Uuid],
        with_cards: bool,
    ) -> Result<HashMap<Uuid, std::result::Result<Vec<EnvAgent>, String>>> {
        let mut conn = self.pool.acquire().await?;
        agents_in(&mut conn, environments, &self.own, with_cards).await
    }

    /// What [`Self::env_agents`] would make of this spec: the interface, or
    /// why there is none. For an entry's page.
    pub fn agent_interface(
        &self,
        spec: &A2aAgentSpec,
    ) -> std::result::Result<Interface, NoInterface> {
        agent_interface(spec.card.as_ref(), &spec.url, &self.own)
    }

    /// Sets the one header sent to an agent on every call. Sealed; never
    /// returned. The value is always given, so the call is always recorded.
    pub async fn set_agent_credential(
        &self,
        secret_box: &SecretBox,
        entry: &EntryKey,
        header: &str,
        value: &Secret,
        ctx: &AuditContext,
    ) -> Result<()> {
        check_credential_header(header).map_err(StoreError::Conflict)?;
        check_credential_value(value.expose()).map_err(StoreError::Conflict)?;
        if entry.kind != EntryKind::A2aAgent {
            return Err(StoreError::Conflict(
                "only an A2A agent has a credential".into(),
            ));
        }
        let key = entry;
        let entry = self.entry_id(key).await?;
        let mut tx = self.pool.begin().await?;
        // One change at a time: a first credential has no row to lock.
        sqlx::query("select 1 from catalog_entries where id = $1 for no key update")
            .bind(entry)
            .execute(&mut *tx)
            .await?;
        let was: Option<String> =
            sqlx::query_scalar("select header from a2a_agent_credentials where entry_id = $1")
                .bind(entry)
                .fetch_optional(&mut *tx)
                .await?;
        sqlx::query(
            "insert into a2a_agent_credentials (entry_id, header, value_ciphertext) \
             values ($1, $2, $3) on conflict (entry_id) do update \
             set header = excluded.header, value_ciphertext = excluded.value_ciphertext, \
             updated_at = now()",
        )
        .bind(entry)
        .bind(header)
        .bind(secret_box.seal(value.expose().as_bytes()))
        .execute(&mut *tx)
        .await?;
        let event = change_event(
            ctx,
            "agent_credential.set",
            credential_target(entry, key),
            was.map(|was| AgentCredentialRecord::new(key, &was))
                .as_ref(),
            Some(&AgentCredentialRecord::new(key, header)),
            OffsetDateTime::now_utc(),
        )
        .with_details(serde_json::json!({ "secret_replaced": true }));
        record(&mut tx, &event).await?;
        notify(&mut tx, ChangeKind::McpServers).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Removes the credential, if there is one.
    pub async fn delete_agent_credential(
        &self,
        entry: &EntryKey,
        ctx: &AuditContext,
    ) -> Result<()> {
        let key = entry;
        let entry = self.entry_id(key).await?;
        let mut tx = self.pool.begin().await?;
        // As a replacement does, so that the header deleted is the one the
        // record names.
        sqlx::query("select 1 from catalog_entries where id = $1 for no key update")
            .bind(entry)
            .execute(&mut *tx)
            .await?;
        let header: String = sqlx::query_scalar(
            "delete from a2a_agent_credentials where entry_id = $1 returning header",
        )
        .bind(entry)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;
        record_change(
            &mut tx,
            ctx,
            "agent_credential.deleted",
            credential_target(entry, key),
            Some(&AgentCredentialRecord::new(key, &header)),
            None,
            OffsetDateTime::now_utc(),
        )
        .await?;
        notify(&mut tx, ChangeKind::McpServers).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The header an agent's credential uses, never its value.
    pub async fn agent_credential_header(&self, entry: &EntryKey) -> Result<Option<String>> {
        let entry = self.entry_id(entry).await?;
        Ok(
            sqlx::query_scalar("select header from a2a_agent_credentials where entry_id = $1")
                .bind(entry)
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    /// The credentials of these agents, for the gateway's configuration.
    pub async fn agent_credentials(
        &self,
        secret_box: &SecretBox,
        entries: &[Uuid],
    ) -> Result<HashMap<Uuid, AgentCredential>> {
        let rows = sqlx::query(
            "select entry_id, header, value_ciphertext from a2a_agent_credentials \
             where entry_id = any($1)",
        )
        .bind(entries)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                let sealed: Vec<u8> = row.try_get("value_ciphertext")?;
                Ok((
                    row.try_get("entry_id")?,
                    AgentCredential {
                        header: row.try_get("header")?,
                        value: open(secret_box, &sealed)?,
                    },
                ))
            })
            .collect()
    }

    /// Checks the IDs a request names against who owns them, and keeps the
    /// ones the person owns alive (D290). A task must exist, belong to the
    /// person and not have expired. A context is claimed by the person when
    /// nobody owns it, and refused when another does. All or nothing.
    pub async fn admit_a2a_ids(
        &self,
        entry: Uuid,
        environment: &str,
        user: Uuid,
        ids: &sekisho_a2a::rules::TaskIds,
        now: OffsetDateTime,
    ) -> Result<IdsAdmitted> {
        if ids.is_empty() {
            return Ok(IdsAdmitted::Yes);
        }
        let mut tx = self.pool.begin().await?;
        let renewed = now + A2A_ID_LIFETIME;
        for task in &ids.tasks {
            let kept: Option<Uuid> = sqlx::query_scalar(
                "update a2a_ids set expires_at = $5 \
                 where entry_id = $1 and kind = 'task' and id_sha256 = $2 \
                 and user_id = $3 and expires_at > $4 returning user_id",
            )
            .bind(entry)
            .bind(sha(task))
            .bind(user)
            .bind(now)
            .bind(renewed)
            .fetch_optional(&mut *tx)
            .await?;
            if kept.is_none() {
                tx.rollback().await?;
                return Ok(IdsAdmitted::UnknownTask);
            }
        }
        for context in &ids.contexts {
            if !claim(&mut tx, entry, environment, user, "context", context, now).await? {
                tx.rollback().await?;
                return Ok(IdsAdmitted::ForeignContext);
            }
        }
        tx.commit().await?;
        Ok(IdsAdmitted::Yes)
    }

    /// Records the IDs an agent's answer named as the person's. An ID
    /// someone else owns is a [`StoreError::Conflict`] and nothing is kept.
    pub async fn remember_a2a_ids(
        &self,
        entry: Uuid,
        environment: &str,
        user: Uuid,
        ids: &sekisho_a2a::rules::TaskIds,
        now: OffsetDateTime,
    ) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        for (kind, list) in [("task", &ids.tasks), ("context", &ids.contexts)] {
            for id in list {
                if !claim(&mut tx, entry, environment, user, kind, id, now).await? {
                    tx.rollback().await?;
                    return Err(StoreError::Conflict(
                        "an ID in the answer belongs to someone else".into(),
                    ));
                }
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// Deletes the IDs not used for 30 days. Returns how many.
    pub async fn prune_a2a_ids(&self, now: OffsetDateTime) -> Result<u64> {
        // Conversations expire on the same clock and go with the IDs.
        sqlx::query("delete from agent_conversations where expires_at <= $1")
            .bind(now)
            .execute(&self.pool)
            .await?;
        Ok(sqlx::query("delete from a2a_ids where expires_at <= $1")
            .bind(now)
            .execute(&self.pool)
            .await?
            .rows_affected())
    }

    /// The person's conversation with an agent in an environment. It answers
    /// only when all four match, so another person's ID, or one used with
    /// another agent or environment, looks like an unknown one. A hit keeps
    /// it 30 days from now.
    pub async fn conversation(
        &self,
        id: Uuid,
        user: Uuid,
        entry: Uuid,
        environment: Uuid,
        now: OffsetDateTime,
    ) -> Result<Option<Conversation>> {
        let row = sqlx::query(
            "update agent_conversations set expires_at = $5 \
             where id = $1 and user_id = $2 and entry_id = $3 and environment_id = $4 \
             and expires_at > $6 returning context_id, task_id, task_awaiting, created_at",
        )
        .bind(id)
        .bind(user)
        .bind(entry)
        .bind(environment)
        .bind(now + A2A_ID_LIFETIME)
        .bind(now)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| {
            Ok(Conversation {
                id,
                context_id: row.try_get("context_id")?,
                task_id: row.try_get("task_id")?,
                awaiting_input: row.try_get("task_awaiting")?,
                created_at: row.try_get("created_at")?,
                expires_at: now + A2A_ID_LIFETIME,
            })
        })
        .transpose()
    }

    /// The agent a conversation is with, for the person who has it in this
    /// environment; `None` for anyone else's, an expired or an unknown one.
    /// It doesn't renew the conversation.
    pub async fn conversation_entry(
        &self,
        id: Uuid,
        user: Uuid,
        environment: Uuid,
        now: OffsetDateTime,
    ) -> Result<Option<Uuid>> {
        Ok(sqlx::query_scalar(
            "select entry_id from agent_conversations \
             where id = $1 and user_id = $2 and environment_id = $3 and expires_at > $4",
        )
        .bind(id)
        .bind(user)
        .bind(environment)
        .bind(now)
        .fetch_optional(&self.pool)
        .await?)
    }

    /// Whether the entry's source allows private network addresses.
    pub async fn entry_allows_private(&self, entry: Uuid) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "select s.allow_private_network from catalog_entries e \
             join catalog_sources s on s.id = e.source_id where e.id = $1",
        )
        .bind(entry)
        .fetch_optional(&self.pool)
        .await?
        .unwrap_or(false))
    }

    /// Keeps the agent's IDs for a conversation: a new one when `id` is
    /// `None`, else the person's own (`None` back when it isn't theirs).
    /// An ID that is not given stays as it was. `task` is the task's ID and
    /// whether it waits for the person's next message. The agent's IDs are
    /// never shown.
    #[allow(clippy::too_many_arguments)]
    pub async fn save_conversation(
        &self,
        id: Option<Uuid>,
        user: Uuid,
        entry: Uuid,
        environment: Uuid,
        context_id: Option<&str>,
        task: Option<(&str, bool)>,
        now: OffsetDateTime,
    ) -> Result<Option<Uuid>> {
        let expires = now + A2A_ID_LIFETIME;
        let (task_id, awaiting) = (task.map(|(t, _)| t), task.is_some_and(|(_, a)| a));
        match id {
            None => Ok(Some(
                sqlx::query_scalar(
                    "insert into agent_conversations \
                     (user_id, entry_id, environment_id, context_id, task_id, task_awaiting, \
                      expires_at) \
                     values ($1, $2, $3, $4, $5, $6, $7) returning id",
                )
                .bind(user)
                .bind(entry)
                .bind(environment)
                .bind(context_id)
                .bind(task_id)
                .bind(awaiting)
                .bind(expires)
                .fetch_one(&self.pool)
                .await?,
            )),
            Some(id) => Ok(sqlx::query_scalar(
                "update agent_conversations set expires_at = $5, \
                 context_id = coalesce($6, context_id), task_id = coalesce($7, task_id), \
                 task_awaiting = case when $7::text is null then task_awaiting else $8 end \
                 where id = $1 and user_id = $2 and entry_id = $3 and environment_id = $4 \
                 returning id",
            )
            .bind(id)
            .bind(user)
            .bind(entry)
            .bind(environment)
            .bind(expires)
            .bind(context_id)
            .bind(task_id)
            .bind(awaiting)
            .fetch_optional(&self.pool)
            .await?),
        }
    }
}

/// A person's conversation with an agent: Sekisho's own ID, and the agent's
/// IDs it stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conversation {
    pub id: Uuid,
    pub context_id: Option<String>,
    pub task_id: Option<String>,
    /// The task waits for the person's next message.
    pub awaiting_input: bool,
    pub created_at: OffsetDateTime,
    /// When it expires if it isn't used again: 30 days after this use.
    pub expires_at: OffsetDateTime,
}

/// Makes the ID the person's when nobody owns it (or its owner's record has
/// expired) and renews it when it is already theirs. False when another
/// person owns it.
async fn claim(
    conn: &mut PgConnection,
    entry: Uuid,
    environment: &str,
    user: Uuid,
    kind: &str,
    id: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    let owner: Option<Uuid> = sqlx::query_scalar(
        "insert into a2a_ids as a (entry_id, environment_id, kind, id_sha256, user_id, expires_at) \
         values ($1, (select id from environments where name = $2), $3, $4, $5, $6) \
         on conflict (entry_id, kind, id_sha256) do update \
         set user_id = excluded.user_id, expires_at = excluded.expires_at, \
             environment_id = case when a.user_id = excluded.user_id \
                 then a.environment_id else excluded.environment_id end \
         where a.user_id = excluded.user_id or a.expires_at <= $7 \
         returning user_id",
    )
    .bind(entry)
    .bind(environment)
    .bind(kind)
    .bind(sha(id))
    .bind(user)
    .bind(now + A2A_ID_LIFETIME)
    .bind(now)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(owner.is_some())
}
