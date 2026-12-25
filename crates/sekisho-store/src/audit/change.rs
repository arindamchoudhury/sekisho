//! What an admin's change leaves in the audit store: who made it, whom or
//! what it is about, and the state before and after (D345, D377).
//!
//! The states are types of their own, made for the record. Each names its
//! fields one by one and never takes a whole row, so a column added later
//! isn't recorded by accident. None has a password, a hash, a ciphertext, a
//! key's or a link's token, a client secret or a connector's config, and
//! none says when something was last used or what it spent.
//!
//! A change is recorded in its own transaction (D358), except a connector's,
//! which lives at Dex: [`change_event`] makes that one for the writer. A call
//! that changes nothing records nothing.

use std::collections::HashMap;

use sekisho_core::audit::{AuditContext, AuditEvent, Outcome, Target, cut, listed, listed_within};
use serde::Serialize;
use serde_json::Value;
use sqlx::PgConnection;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use crate::Result;
use crate::agents::Agent;
use crate::audit::record;
use crate::budgets::{Budget, BudgetScope};
use crate::catalog::EntryKey;
use crate::key_limits::LimitsView;
use crate::keys::EnvKey;
use crate::tool_grants::{Grant, GrantState};
use crate::users::User;

/// The record of a change to `target`. `before` is `None` for what was made,
/// `after` for what is gone.
pub fn change_event<T: Serialize>(
    ctx: &AuditContext,
    event: &'static str,
    target: Target,
    before: Option<&T>,
    after: Option<&T>,
    now: OffsetDateTime,
) -> AuditEvent {
    let mut change = ctx.event(event, Outcome::Success, now).with_target(target);
    change.before = before.map(state);
    change.after = after.map(state);
    change
}

/// [`change_event`], written on `conn`, in the change's own transaction.
pub async fn record_change<T: Serialize>(
    conn: &mut PgConnection,
    ctx: &AuditContext,
    event: &'static str,
    target: Target,
    before: Option<&T>,
    after: Option<&T>,
    now: OffsetDateTime,
) -> Result<()> {
    let change = change_event(ctx, event, target, before, after, now);
    record(conn, &change).await?;
    Ok(())
}

/// The records below are structs of text, numbers and lists, which JSON
/// holds; anything else would be an empty state, never a lost change.
fn state<T: Serialize>(record: &T) -> Value {
    serde_json::to_value(record).unwrap_or(Value::Null)
}

/// A time as a record's JSON shows it.
pub(crate) fn at(time: OffsetDateTime) -> String {
    time.format(&Rfc3339).unwrap_or_else(|_| time.to_string())
}

/// An entry as people name it, such as `mcp-servers/tools/github`.
pub(crate) fn entry_path(entry: &EntryKey) -> String {
    format!(
        "{}/{}/{}",
        entry.kind.path_segment(),
        entry.source,
        entry.name
    )
}

/// How many bytes of JSON a person's identity provider groups take at most.
/// They can make someone an admin, so as many are kept as a state has room
/// for ([`super`]'s limit, 16 KiB) beside the longest name and email.
const IDP_GROUPS_MAX_BYTES: usize = 14_000;

/// How many bytes of JSON the groups that came, and those that went, take at
/// most in a record's `details`: both always fit.
pub(crate) const GROUPS_CHANGED_MAX_BYTES: usize = 1_536;

/// The longest email and name in a [`PersonRecord`], in characters: those of
/// a local account. An identity provider's have no limit of their own.
const PERSON_EMAIL_MAX: usize = 254;
const PERSON_NAME_MAX: usize = 100;

/// A person: their account and what decides their access. Their groups are
/// the identity provider's; the Sekisho groups they join or leave are
/// changes of their own.
#[derive(Clone, Debug, Serialize)]
pub struct PersonRecord {
    pub(crate) email: String,
    pub(crate) name: String,
    pub(crate) local: bool,
    pub(crate) admin: bool,
    pub(crate) disabled: bool,
    pub(crate) idp_groups: Value,
}

impl From<&User> for PersonRecord {
    fn from(user: &User) -> Self {
        Self {
            email: cut(&user.email, PERSON_EMAIL_MAX).to_owned(),
            name: cut(&user.name, PERSON_NAME_MAX).to_owned(),
            local: user.local,
            admin: user.admin,
            disabled: user.disabled_at.is_some(),
            idp_groups: listed_within(&user.idp_groups, IDP_GROUPS_MAX_BYTES),
        }
    }
}

/// A Sekisho group: how many are in it, never who.
#[derive(Clone, Debug, Serialize)]
pub struct GroupRecord {
    pub(crate) name: String,
    pub(crate) members: usize,
}

/// An environment key, a person's or an agent's: what it may do, never its
/// secret or the secret's hash.
#[derive(Clone, Debug, Serialize)]
pub struct KeyRecord {
    pub(crate) name: String,
    pub(crate) environment: String,
    pub(crate) expires_at: Option<String>,
    pub(crate) suspended: bool,
    pub(crate) suspended_by_admin: bool,
    pub(crate) revoked: bool,
    pub(crate) personal_connections: bool,
    /// What it is limited to; null is no limit, an empty list nothing.
    pub(crate) models: Option<Value>,
    pub(crate) entries: Option<Value>,
    /// `<entry>: <tool>` for each tool.
    pub(crate) tools: Option<Value>,
}

impl KeyRecord {
    pub(crate) fn new(key: &EnvKey, limits: &LimitsView) -> Self {
        let entries = limits.entries.as_ref().map(|entries| {
            let paths: Vec<String> = entries.iter().map(|e| e.entry.clone()).collect();
            listed(&paths)
        });
        let tools = limits.tools.as_ref().map(|servers| {
            let mut tools: Vec<String> = Vec::new();
            for server in servers {
                if server.tools.is_empty() {
                    tools.push(format!("{}: no tool", server.entry));
                }
                for tool in &server.tools {
                    tools.push(format!("{}: {tool}", server.entry));
                }
            }
            listed(&tools)
        });
        Self {
            name: key.name.clone(),
            environment: key.environment.to_string(),
            expires_at: key.expires_at.map(at),
            suspended: key.suspended,
            suspended_by_admin: key.suspended_by_admin,
            revoked: key.revoked_at.is_some(),
            personal_connections: key.personal_connections,
            models: limits.models.as_ref().map(|models| listed(models)),
            entries,
            tools,
        }
    }
}

/// An agent.
#[derive(Clone, Debug, Serialize)]
pub struct AgentRecord {
    pub(crate) name: String,
    pub(crate) description: String,
    /// The A2A entry that is its address, by its path.
    pub(crate) entry: Option<String>,
    pub(crate) disabled: bool,
    pub(crate) created_by: Uuid,
}

impl From<&Agent> for AgentRecord {
    fn from(agent: &Agent) -> Self {
        Self {
            name: agent.name.to_string(),
            description: agent.description.clone(),
            entry: agent.entry.as_ref().map(entry_path),
            disabled: agent.disabled,
            created_by: agent.created_by,
        }
    }
}

/// A tool granted to an agent, or asked for.
#[derive(Clone, Debug, Serialize)]
pub struct GrantRecord {
    pub(crate) state: &'static str,
    /// Approved for a definition the tool no longer has.
    pub(crate) stale: bool,
    pub(crate) requested_by: Uuid,
    pub(crate) approved_by: Option<Uuid>,
    /// The definition the tool has at that moment: its SHA-256.
    definition_sha256: String,
}

impl From<&Grant> for GrantRecord {
    fn from(grant: &Grant) -> Self {
        Self {
            state: grant.state.as_str(),
            stale: grant.state == GrantState::Approved && grant.stale,
            requested_by: grant.requested_by,
            approved_by: grant.approved_by,
            definition_sha256: grant.digest.clone(),
        }
    }
}

/// A budget: its limit, never what was spent.
#[derive(Clone, Debug, Serialize)]
pub struct BudgetRecord {
    pub(crate) name: String,
    pub(crate) scope: &'static str,
    pub(crate) environment: Option<String>,
    pub(crate) key: Option<String>,
    pub(crate) person: Option<Uuid>,
    pub(crate) limit_micro_usd: i64,
    pub(crate) window: &'static str,
    pub(crate) calendar: bool,
}

impl From<&Budget> for BudgetRecord {
    fn from(budget: &Budget) -> Self {
        let (scope, environment, key, person) = match &budget.scope {
            BudgetScope::Environment(name) => ("environment", Some(name.to_string()), None, None),
            BudgetScope::Key(id) => ("key", None, Some(id.to_string()), None),
            BudgetScope::Person {
                person,
                environment,
            } => (
                "person",
                environment.as_ref().map(ToString::to_string),
                None,
                Some(*person),
            ),
        };
        Self {
            name: budget.name.clone(),
            scope,
            environment,
            key,
            person,
            limit_micro_usd: budget.limit.0,
            window: budget.window.kind.as_str(),
            calendar: budget.window.calendar,
        }
    }
}

/// An identity provider's connector at Dex, without its config, which holds
/// its secrets.
#[derive(Clone, Debug, Serialize)]
pub struct ConnectorRecord {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
}

/// A key that signs session tokens: neither half of it.
#[derive(Clone, Debug, Serialize)]
pub struct SigningKeyRecord {
    pub(crate) kid: String,
    pub(crate) alg: String,
    pub(crate) signs_from: String,
}

/// What offboarding handed to the new owner.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct HandedOverRecord {
    pub environments: Value,
    pub entries: Value,
    pub sources: Value,
    pub git_mode: bool,
}

/// A person or an agent, named as records name them: by email or by name.
#[derive(Clone, Debug)]
pub(crate) struct Who {
    pub id: Uuid,
    pub name: String,
    pub agent: bool,
}

impl Who {
    pub fn target(&self) -> Target {
        Target {
            kind: if self.agent { "agent" } else { "person" },
            id: Some(self.id.to_string()),
            name: Some(self.name.clone()),
        }
    }
}

impl From<&User> for Who {
    fn from(user: &User) -> Self {
        let name = if user.agent { &user.name } else { &user.email };
        Self {
            id: user.id,
            name: name.clone(),
            agent: user.agent,
        }
    }
}

/// The people and agents with these IDs; one that isn't there is left out.
pub(crate) async fn who(conn: &mut PgConnection, ids: &[Uuid]) -> Result<HashMap<Uuid, Who>> {
    let rows: Vec<(Uuid, String, String, bool)> =
        sqlx::query_as("select id, email, name, kind = 'agent' from users where id = any($1)")
            .bind(ids)
            .fetch_all(conn)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(id, email, name, agent)| {
            let name = if agent { name } else { email };
            (id, Who { id, name, agent })
        })
        .collect())
}
