//! Agents: service accounts that people may Run, Call and Manage (D334,
//! D335).
//!
//! An agent is a `users` row of kind `agent` plus an `agents` row, so keys,
//! groups, budgets, spend and the hooks' payer work on it as on a person. What
//! an agent must never be is refused here and, as far as one table can say
//! it, by migration 0022: it has no Dex identity, is never an admin, owns no
//! environment, catalog entry or source, can't be a new owner at offboarding
//! and holds no access to agents.
//!
//! Locks are taken as everywhere: users, then agents, then entries.

use std::collections::HashMap;

use sekisho_catalog::names::EntryKind;
use sekisho_core::access::{GROUP_RULE, is_group_reference};
use sekisho_core::agents::{AccessGrant, AgentLevel, Subject};
use sekisho_core::audit::{AuditContext, AuditEvent, Outcome, Target};
use sekisho_core::names::AgentName;
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::audit::change::{AgentRecord, Who, change_event, who};
use crate::audit::{record, record_many};
use crate::catalog::{EntryKey, entry_kind, entry_name, source_name};
use crate::error::{FieldError, bad_column, check, is_unique_violation};
use crate::notify::{ChangeKind, notify};
use crate::users::disabling;
use crate::{Result, Store, StoreError};

const DESCRIPTION_MAX_CHARS: usize = 500;

/// An agent as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    /// The agent's user ID: its keys, budgets and spend are the user's.
    pub id: Uuid,
    pub name: AgentName,
    pub description: String,
    /// The A2A catalog entry that is its address, when it has one.
    pub entry: Option<EntryKey>,
    /// The person who made it.
    pub created_by: Uuid,
    /// Stopped: its keys admit no one.
    pub disabled: bool,
    pub created_at: OffsetDateTime,
}

macro_rules! select_agents {
    () => {
        "select a.id, a.name, a.description, a.created_by, a.created_at, \
         u.disabled_at is not null as disabled, \
         e.kind as entry_kind, e.name as entry_name, s.name as entry_source \
         from agents a join users u on u.id = a.id \
         left join catalog_entries e on e.id = a.entry_id \
         left join catalog_sources s on s.id = e.source_id"
    };
}

fn from_row(row: &PgRow) -> Result<Agent> {
    let name: String = row.try_get("name")?;
    let entry = match (
        row.try_get::<Option<String>, _>("entry_kind")?,
        row.try_get::<Option<String>, _>("entry_source")?,
        row.try_get::<Option<String>, _>("entry_name")?,
    ) {
        (Some(kind), Some(source), Some(entry)) => Some(EntryKey {
            kind: entry_kind(&kind)?,
            source: source_name(&source)?,
            name: entry_name(&entry)?,
        }),
        (None, None, None) => None,
        _ => return Err(bad_column("agent entry", &name)),
    };
    Ok(Agent {
        id: row.try_get("id")?,
        name: AgentName::parse(&name).map_err(|_| bad_column("agent name", &name))?,
        description: row.try_get("description")?,
        entry,
        created_by: row.try_get("created_by")?,
        disabled: row.try_get("disabled")?,
        created_at: row.try_get("created_at")?,
    })
}

async fn read_agent(conn: &mut PgConnection, name: &AgentName) -> Result<Agent> {
    let row = sqlx::query(concat!(select_agents!(), " where a.name = $1"))
        .bind(name.as_str())
        .fetch_optional(conn)
        .await?
        .ok_or(StoreError::NotFound)?;
    from_row(&row)
}

/// The agent whose user ID is `id`.
pub(crate) async fn agent_by_id(conn: &mut PgConnection, id: &Uuid) -> Result<Agent> {
    let row = sqlx::query(concat!(select_agents!(), " where a.id = $1"))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(StoreError::NotFound)?;
    from_row(&row)
}

/// The agent's user row, locked: users first, as everywhere.
async fn lock_agent_user(conn: &mut PgConnection, name: &AgentName) -> Result<Uuid> {
    sqlx::query_scalar(
        "select u.id from users u join agents a on a.id = u.id where a.name = $1 \
         for no key update of u",
    )
    .bind(name.as_str())
    .fetch_optional(conn)
    .await?
    .ok_or(StoreError::NotFound)
}

fn check_description(errors: &mut Vec<FieldError>, description: &str) {
    if description.chars().count() > DESCRIPTION_MAX_CHARS {
        errors.push(FieldError::new(
            "description",
            format!("use at most {DESCRIPTION_MAX_CHARS} characters"),
        ));
    } else if description.chars().any(|c| c.is_control() && c != '\n') {
        errors.push(FieldError::new(
            "description",
            "must not contain control characters",
        ));
    }
}

/// Locks the listed users, in ID order, and answers whether each is an
/// agent. A user that doesn't exist is missing from the answer.
pub(crate) async fn lock_users(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> Result<HashMap<Uuid, bool>> {
    let rows: Vec<(Uuid, String)> =
        sqlx::query_as("select id, kind from users where id = any($1) order by id for share")
            .bind(ids)
            .fetch_all(conn)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(id, kind)| (id, kind == "agent"))
        .collect())
}

/// The A2A entry `key` names, locked, or why it can't be an address.
async fn lock_a2a_entry(conn: &mut PgConnection, key: &EntryKey) -> Result<Uuid> {
    let found: Option<(Uuid, String)> = sqlx::query_as(
        "select e.id, e.kind from catalog_entries e join catalog_sources s on s.id = e.source_id \
         where e.kind = $1 and s.name = $2 and e.name = $3 for share of e",
    )
    .bind(key.kind.as_str())
    .bind(key.source.as_str())
    .bind(key.name.as_str())
    .fetch_optional(conn)
    .await?;
    let name = format!("{}/{}/{}", key.kind.path_segment(), key.source, key.name);
    match found {
        None => Err(StoreError::Validation(vec![FieldError::new(
            "entry",
            format!("no catalog entry {name}"),
        )])),
        Some((id, kind)) if entry_kind(&kind)? == EntryKind::A2aAgent => Ok(id),
        Some(_) => Err(StoreError::Validation(vec![FieldError::new(
            "entry",
            format!("{name} is not an A2A agent: an agent's address is an A2A entry"),
        )])),
    }
}

/// Changes the agent's address, its description or both on `conn`, and
/// records what of it is a change.
async fn change_agent(
    conn: &mut PgConnection,
    name: &AgentName,
    description: Option<&str>,
    entry: Option<Option<&EntryKey>>,
    ctx: &AuditContext,
) -> Result<Agent> {
    // Users, then agents, then entries.
    let id = lock_agent_user(conn, name).await?;
    sqlx::query("select id from agents where id = $1 for update")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    let mut agent = read_agent(conn, name).await?;
    let mut events = Vec::new();
    let now = OffsetDateTime::now_utc();
    if let Some(entry) = entry
        && entry != agent.entry.as_ref()
    {
        link(conn, id, entry).await?;
        let before = AgentRecord::from(&agent);
        agent.entry = entry.cloned();
        let event = if entry.is_some() {
            "agent.linked"
        } else {
            "agent.unlinked"
        };
        events.push(changed(ctx, event, &agent, Some(&before), now));
    }
    if let Some(description) = description
        && description != agent.description
    {
        sqlx::query("update agents set description = $2 where id = $1")
            .bind(id)
            .bind(description)
            .execute(&mut *conn)
            .await?;
        let before = AgentRecord::from(&agent);
        agent.description = description.to_owned();
        events.push(changed(ctx, "agent.updated", &agent, Some(&before), now));
    }
    if !events.is_empty() {
        record_many(conn, &events).await?;
        notify(conn, ChangeKind::Agents).await?;
    }
    Ok(agent)
}

/// Points the agent `id`, whose row is locked, at `entry`, or at nothing.
async fn link(conn: &mut PgConnection, id: Uuid, entry: Option<&EntryKey>) -> Result<()> {
    let entry_id = match entry {
        Some(key) => Some(lock_a2a_entry(conn, key).await?),
        None => None,
    };
    if let Some(entry_id) = entry_id {
        let holder: Option<String> =
            sqlx::query_scalar("select name from agents where entry_id = $1 and id <> $2")
                .bind(entry_id)
                .bind(id)
                .fetch_optional(&mut *conn)
                .await?;
        if let Some(holder) = holder {
            return Err(StoreError::Conflict(format!(
                "that entry is already the address of the agent {holder}"
            )));
        }
    }
    sqlx::query("update agents set entry_id = $2 where id = $1")
        .bind(id)
        .bind(entry_id)
        .execute(conn)
        .await
        .map_err(|e| {
            if is_unique_violation(&e) {
                StoreError::Conflict("that entry is already an agent's address".into())
            } else {
                e.into()
            }
        })?;
    Ok(())
}

/// The record of a change to `agent`, which is as it stands after it.
fn changed(
    ctx: &AuditContext,
    event: &'static str,
    agent: &Agent,
    before: Option<&AgentRecord>,
    now: OffsetDateTime,
) -> AuditEvent {
    let after = AgentRecord::from(agent);
    change_event(ctx, event, target(agent), before, Some(&after), now)
}

/// `agent` in a record: as [`Who`] names it.
fn target(agent: &Agent) -> Target {
    let who = Who {
        id: agent.id,
        name: agent.name.to_string(),
        agent: true,
    };
    who.target()
}

/// Records that `subject` got (`agent_access.granted`) or lost
/// (`agent_access.taken`) a level on the agent.
async fn record_access(
    conn: &mut PgConnection,
    ctx: &AuditContext,
    event: &'static str,
    agent: &AgentName,
    level: AgentLevel,
    subject: &Subject,
) -> Result<()> {
    let agent = read_agent(conn, agent).await?;
    let details = match subject {
        Subject::User(id) => {
            let known = who(conn, &[*id]).await?;
            let email = known.get(id).map(|who| &who.name);
            json!({ "level": level.as_str(), "person": id, "email": email })
        }
        Subject::Group(group) => json!({ "level": level.as_str(), "group": group }),
    };
    let event = ctx
        .event(event, Outcome::Success, OffsetDateTime::now_utc())
        .with_target(target(&agent))
        .with_details(details);
    record(conn, &event).await?;
    Ok(())
}

fn level(text: &str) -> Result<AgentLevel> {
    AgentLevel::parse(text).ok_or_else(|| bad_column("agent access level", text))
}

impl Store {
    /// Makes an agent: a user of kind `agent` and its `agents` row, in one
    /// transaction. `created_by` is the person who makes it, never an agent.
    /// Conflict when the name is taken.
    pub async fn create_agent(
        &self,
        name: &AgentName,
        description: &str,
        created_by: Uuid,
        ctx: &AuditContext,
    ) -> Result<Agent> {
        let mut errors = Vec::new();
        check_description(&mut errors, description);
        let mut tx = self.pool.begin().await?;
        match lock_users(&mut tx, &[created_by]).await?.get(&created_by) {
            None => errors.push(FieldError::new(
                "created_by",
                format!("no user {created_by}"),
            )),
            Some(true) => errors.push(FieldError::new(
                "created_by",
                "an agent can't make agents; a person does",
            )),
            Some(false) => {}
        }
        check(errors)?;
        // The user row's name is for people reading the table.
        let id: Uuid = sqlx::query_scalar(
            "insert into users (kind, email, name) values ('agent', '', $1) returning id",
        )
        .bind(name.as_str())
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query(
            "insert into agents (id, name, description, created_by) values ($1, $2, $3, $4)",
        )
        .bind(id)
        .bind(name.as_str())
        .bind(description)
        .bind(created_by)
        .execute(&mut *tx)
        .await
        .map_err(|e| {
            if is_unique_violation(&e) {
                StoreError::Conflict(format!("an agent named {name} already exists"))
            } else {
                e.into()
            }
        })?;
        notify(&mut tx, ChangeKind::Users).await?;
        notify(&mut tx, ChangeKind::Agents).await?;
        let agent = read_agent(&mut tx, name).await?;
        let now = OffsetDateTime::now_utc();
        let event = changed(ctx, "agent.created", &agent, None, now);
        record(&mut tx, &event).await?;
        tx.commit().await?;
        Ok(agent)
    }

    pub async fn agent(&self, name: &AgentName) -> Result<Agent> {
        let mut conn = self.pool.acquire().await?;
        read_agent(&mut conn, name).await
    }

    /// Every agent, by name.
    pub async fn list_agents(&self) -> Result<Vec<Agent>> {
        sqlx::query(concat!(select_agents!(), " order by a.name"))
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(from_row)
            .collect()
    }

    /// Changes the description, the A2A entry that is the agent's address
    /// ([`Store::set_agent_link`]) or both, in one transaction; `None` keeps
    /// one as it is. When either is refused, neither changes.
    pub async fn update_agent(
        &self,
        name: &AgentName,
        description: Option<&str>,
        entry: Option<Option<&EntryKey>>,
        ctx: &AuditContext,
    ) -> Result<Agent> {
        let mut errors = Vec::new();
        if let Some(d) = description {
            check_description(&mut errors, d);
        }
        check(errors)?;
        let mut tx = self.pool.begin().await?;
        let agent = change_agent(&mut tx, name, description, entry, ctx).await?;
        tx.commit().await?;
        Ok(agent)
    }

    /// Sets or clears the A2A catalog entry that is the agent's address.
    /// Validation on `entry` when it is not an A2A agent entry; Conflict when
    /// another agent has it.
    pub async fn set_agent_link(
        &self,
        name: &AgentName,
        entry: Option<&EntryKey>,
        ctx: &AuditContext,
    ) -> Result<Agent> {
        self.update_agent(name, None, Some(entry), ctx).await
    }

    /// Stops the agent, or lets it work again. Not offboarding, which is for
    /// people ([`Store::offboard`] refuses an agent).
    pub async fn set_agent_disabled(
        &self,
        name: &AgentName,
        disabled: bool,
        ctx: &AuditContext,
    ) -> Result<Agent> {
        let mut tx = self.pool.begin().await?;
        let id = lock_agent_user(&mut tx, name).await?;
        let mut agent = read_agent(&mut tx, name).await?;
        if agent.disabled == disabled {
            return Ok(agent);
        }
        sqlx::query("update users set disabled_at = case when $2 then now() end where id = $1")
            .bind(id)
            .bind(disabled)
            .execute(&mut *tx)
            .await?;
        let before = AgentRecord::from(&agent);
        agent.disabled = disabled;
        let event = disabling(disabled, "agent.disabled", "agent.enabled");
        let now = OffsetDateTime::now_utc();
        record(&mut tx, &changed(ctx, event, &agent, Some(&before), now)).await?;
        notify(&mut tx, ChangeKind::Users).await?;
        notify(&mut tx, ChangeKind::Agents).await?;
        tx.commit().await?;
        Ok(agent)
    }

    /// Gives `subject` the level on the agent; having it already is fine.
    /// Validation on `user` for an agent or an unknown user, on `group` for a
    /// name that is no group's, and on `granted_by` unless it is a person.
    pub async fn grant_access(
        &self,
        name: &AgentName,
        level: AgentLevel,
        subject: &Subject,
        granted_by: Uuid,
        ctx: &AuditContext,
    ) -> Result<()> {
        let mut errors = Vec::new();
        let mut people = vec![granted_by];
        match subject {
            Subject::User(user) => people.push(*user),
            Subject::Group(group) if !is_group_reference(group) => {
                errors.push(FieldError::new("group", GROUP_RULE));
            }
            Subject::Group(_) => {}
        }
        let mut tx = self.pool.begin().await?;
        // Users in ID order, then the agent.
        people.sort();
        people.dedup();
        let kinds = lock_users(&mut tx, &people).await?;
        match kinds.get(&granted_by) {
            None => errors.push(FieldError::new(
                "granted_by",
                format!("no user {granted_by}"),
            )),
            Some(true) => errors.push(FieldError::new(
                "granted_by",
                "an agent can't give access; a person does",
            )),
            Some(false) => {}
        }
        if let Subject::User(user) = subject {
            match kinds.get(user) {
                None => errors.push(FieldError::new("user", format!("no user {user}"))),
                Some(true) => errors.push(FieldError::new(
                    "user",
                    "an agent can't hold access to an agent",
                )),
                Some(false) => {}
            }
        }
        let agent: Uuid = sqlx::query_scalar("select id from agents where name = $1 for key share")
            .bind(name.as_str())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(StoreError::NotFound)?;
        check(errors)?;
        let (user, group) = match subject {
            Subject::User(user) => (Some(*user), None),
            Subject::Group(group) => (None, Some(group.as_str())),
        };
        let added = sqlx::query(
            "insert into agent_access (agent_id, level, user_id, group_name, granted_by) \
             values ($1, $2, $3, $4, $5) on conflict do nothing",
        )
        .bind(agent)
        .bind(level.as_str())
        .bind(user)
        .bind(group)
        .bind(granted_by)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if added > 0 {
            record_access(&mut tx, ctx, "agent_access.granted", name, level, subject).await?;
            notify(&mut tx, ChangeKind::Agents).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Takes the level from `subject`; not holding it is fine.
    pub async fn revoke_access(
        &self,
        name: &AgentName,
        level: AgentLevel,
        subject: &Subject,
        ctx: &AuditContext,
    ) -> Result<()> {
        let (user, group) = match subject {
            Subject::User(user) => (Some(*user), None),
            Subject::Group(group) => (None, Some(group.as_str())),
        };
        let mut tx = self.pool.begin().await?;
        let agent: Uuid = sqlx::query_scalar("select id from agents where name = $1 for key share")
            .bind(name.as_str())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(StoreError::NotFound)?;
        let removed = sqlx::query(
            "delete from agent_access where agent_id = $1 and level = $2 \
             and user_id is not distinct from $3 and group_name is not distinct from $4",
        )
        .bind(agent)
        .bind(level.as_str())
        .bind(user)
        .bind(group)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if removed > 0 {
            record_access(&mut tx, ctx, "agent_access.taken", name, level, subject).await?;
            notify(&mut tx, ChangeKind::Agents).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Everything the agent's access rows say, by level and subject.
    pub async fn agent_grants(&self, name: &AgentName) -> Result<Vec<AccessGrant>> {
        let agent: Uuid = sqlx::query_scalar("select id from agents where name = $1")
            .bind(name.as_str())
            .fetch_optional(&self.pool)
            .await?
            .ok_or(StoreError::NotFound)?;
        let rows: Vec<(String, Option<Uuid>, Option<String>)> = sqlx::query_as(
            "select level, user_id, group_name from agent_access where agent_id = $1",
        )
        .bind(agent)
        .fetch_all(&self.pool)
        .await?;
        let mut grants = rows
            .into_iter()
            .map(|(l, user, group)| grant(&l, user, group))
            .collect::<Result<Vec<_>>>()?;
        grants.sort();
        Ok(grants)
    }
}

/// One `agent_access` row as a grant.
fn grant(level_text: &str, user: Option<Uuid>, group: Option<String>) -> Result<AccessGrant> {
    let subject = match (user, group) {
        (Some(user), None) => Subject::User(user),
        (None, Some(group)) => Subject::Group(group),
        _ => return Err(bad_column("agent access subject", level_text)),
    };
    Ok(AccessGrant {
        level: level(level_text)?,
        subject,
    })
}

/// One `agent_access` row with its agent: ID, name, level, user, group.
type AccessRow = (Uuid, String, String, Option<Uuid>, Option<String>);

/// Every agent that has any access row, with its ID and its grants sorted,
/// in ID order: what the hooks' cache and offboarding read.
pub(crate) async fn grants_by_agent(
    conn: &mut PgConnection,
) -> Result<Vec<(Uuid, AgentName, Vec<AccessGrant>)>> {
    let rows: Vec<AccessRow> = sqlx::query_as(
        "select a.id, a.name, aa.level, aa.user_id, aa.group_name \
         from agent_access aa join agents a on a.id = aa.agent_id order by a.id",
    )
    .fetch_all(conn)
    .await?;
    let mut by_agent: Vec<(Uuid, AgentName, Vec<AccessGrant>)> = Vec::new();
    for (id, name, level, user, group) in rows {
        let grant = grant(&level, user, group)?;
        match by_agent.last_mut() {
            Some((last, _, grants)) if *last == id => grants.push(grant),
            _ => {
                let name = AgentName::parse(&name).map_err(|_| bad_column("agent name", &name))?;
                by_agent.push((id, name, vec![grant]));
            }
        }
    }
    for (_, _, grants) in &mut by_agent {
        grants.sort();
    }
    Ok(by_agent)
}
