//! Offboarding: one transaction that disables a person, ends their
//! sessions, revokes their keys and hands what they own (environments,
//! catalog entries, the sources they added and Git mode if they turned it
//! on) to a new owner.

use sekisho_catalog::names::SourceName;
use sekisho_core::agents::Subject;
use sekisho_core::audit::{AuditContext, listed};
use sekisho_core::keys::EnvKeyId;
use sekisho_core::names::{AgentName, EnvName};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use std::collections::BTreeSet;

use sekisho_core::agents::AgentLevel;

use crate::agents::grants_by_agent;
use crate::audit::change::{HandedOverRecord, change_event, entry_path, who};
use crate::audit::record_many;
use crate::audit_keys::{AuditKey, active_made_by};
use crate::catalog::{EntryKey, entry_kind, entry_name, source_name};
use crate::error::{FieldError, bad_column};
use crate::keys::about_keys;
use crate::notify::{ChangeKind, notify};
use crate::sessions::end_user_sessions;
use crate::users::{accesses, agent_cannot};
use crate::{Result, Store, StoreError};
use crate::{dex_tokens, setup_links};

/// What offboarding did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offboarded {
    /// For revoking the person's refresh token at Dex, after the commit.
    pub dex_subject: Option<String>,
    pub ended_sessions: u64,
    pub revoked_keys: Vec<EnvKeyId>,
    /// The agents' keys they made, revoked (D336), with their agents. Not
    /// the keys they own: those are `revoked_keys`.
    pub agent_keys: Vec<(EnvKeyId, AgentName)>,
    /// Each agent they held Run, Call or Manage on, and who else holds Run
    /// and Manage, by agent name.
    pub agents: Vec<AgentCover>,
    /// The environments handed to the new owner, by name.
    pub handed_over: Vec<EnvName>,
    /// The catalog entries handed to the new owner, by source, kind and
    /// name.
    pub handed_over_entries: Vec<EntryKey>,
    /// The catalog sources they added: entries a later sync finds are the
    /// new owner's.
    pub handed_over_sources: Vec<SourceName>,
    /// They turned Git mode on: environments it creates from now on are
    /// the new owner's.
    pub handed_over_git_mode: bool,
    /// The audit keys they made that still work (D383), by name, then ID.
    /// They are left alone, for an admin to replace.
    pub audit_keys_made: Vec<AuditKey>,
}

/// Who is left to Run and Manage an agent once the person who left is gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentCover {
    pub agent: AgentName,
    /// Who else holds Run: people and groups, sorted.
    pub run: Vec<Subject>,
    /// Who else holds Manage: people and groups, sorted.
    pub manage: Vec<Subject>,
    /// Nobody else holds Run or Manage: only admins do.
    pub admins_only: bool,
}

fn refuse(message: impl Into<String>) -> StoreError {
    StoreError::Validation(vec![FieldError::new("new_owner", message)])
}

impl Store {
    /// Offboards `user`: disables them, ends their sessions (`offboarded`),
    /// revokes every key of theirs not yet revoked, and hands their
    /// environments and catalog entries to `new_owner`. All or nothing.
    ///
    /// Refused (`Validation` on `new_owner`) when they own environments or
    /// entries and no new owner is named, or the new owner is the person,
    /// unknown or disabled.
    pub async fn offboard(
        &self,
        user: &Uuid,
        new_owner: Option<Uuid>,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<Offboarded> {
        let mut tx = self.pool.begin().await?;
        // Users are locked before environments and keys everywhere, in ID
        // order, so concurrent saves and offboardings can't deadlock.
        let mut named = vec![*user];
        named.extend(new_owner.filter(|n| n != user));
        let people: Vec<(Uuid, Option<String>, bool, bool)> = sqlx::query_as(
            "select id, dex_subject, disabled_at is not null, kind = 'agent' from users \
             where id = any($1) order by id for update",
        )
        .bind(&named)
        .fetch_all(&mut *tx)
        .await?;
        let this = people
            .iter()
            .find(|p| p.0 == *user)
            .ok_or(StoreError::NotFound)?;
        if this.3 {
            // Disabling is how an agent is stopped; offboarding names new
            // owners and ends sessions, which are for people.
            return Err(StoreError::Validation(vec![FieldError::new(
                "user",
                "an agent can't be offboarded; disable it instead",
            )]));
        }
        let dex_subject = this.1.clone();
        let owned: Vec<String> =
            sqlx::query_scalar("select name from environments where owner_id = $1 order by name")
                .bind(user)
                .fetch_all(&mut *tx)
                .await?;
        // Users, then sources, then entries, as the catalog locks them.
        let added_sources: Vec<String> = sqlx::query_scalar(
            "select name from catalog_sources where added_by = $1 order by name for update",
        )
        .bind(user)
        .fetch_all(&mut *tx)
        .await?;
        let added_sources = added_sources
            .iter()
            .map(|n| source_name(n))
            .collect::<Result<Vec<_>>>()?;
        let git_mode: bool =
            sqlx::query_scalar("select exists (select 1 from git_mode where enabled_by = $1)")
                .bind(user)
                .fetch_one(&mut *tx)
                .await?;
        let owned_entries: Vec<(String, String, String)> = sqlx::query_as(
            "select e.kind, s.name, e.name from catalog_entries e \
             join catalog_sources s on s.id = e.source_id \
             where e.owner_id = $1 order by s.name, e.kind, e.name for update of e",
        )
        .bind(user)
        .fetch_all(&mut *tx)
        .await?;
        let handed_entries = owned_entries
            .iter()
            .map(|(kind, source, name)| {
                Ok(EntryKey {
                    kind: entry_kind(kind)?,
                    source: source_name(source)?,
                    name: entry_name(name)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        match new_owner {
            None if !owned.is_empty()
                || !handed_entries.is_empty()
                || !added_sources.is_empty()
                || git_mode =>
            {
                let mut what = Vec::new();
                if !owned.is_empty() {
                    what.push(format!("environments {}", owned.join(", ")));
                }
                if !handed_entries.is_empty() {
                    let entries: Vec<String> = handed_entries
                        .iter()
                        .map(|k| format!("{}/{}/{}", k.kind.path_segment(), k.source, k.name))
                        .collect();
                    what.push(format!("catalog entries {}", entries.join(", ")));
                }
                if !added_sources.is_empty() {
                    let names: Vec<&str> = added_sources.iter().map(SourceName::as_str).collect();
                    what.push(format!("catalog sources {}", names.join(", ")));
                }
                if git_mode {
                    what.push("Git mode".to_owned());
                }
                return Err(refuse(format!(
                    "they own {}; name a new owner for them",
                    what.join(" and ")
                )));
            }
            None => {}
            Some(n) if n == *user => {
                return Err(refuse("must be someone other than the person offboarded"));
            }
            Some(n) => match people.iter().find(|p| p.0 == n) {
                None => return Err(refuse(format!("no user {n}"))),
                Some((_, _, _, true)) => {
                    return Err(StoreError::Validation(vec![agent_cannot(
                        "new_owner",
                        "be the new owner of what a person owned",
                    )]));
                }
                Some((_, _, true, false)) => return Err(refuse(format!("{n} is disabled"))),
                Some(_) => {}
            },
        }

        let covers = agent_covers(&mut tx, user).await?;
        let was_disabled = this.2;
        sqlx::query("update users set disabled_at = coalesce(disabled_at, $2) where id = $1")
            .bind(user)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        let ended_sessions = end_user_sessions(&mut tx, user, "offboarded", now, ctx).await?;
        // After the sessions, as everywhere: their Dex token goes too.
        dex_tokens::delete_in(&mut tx, user).await?;
        setup_links::delete_unused_in(&mut tx, user).await?;
        crate::mcp::forget_users(&mut tx, &[*user], "offboarded", ctx, now).await?;
        let revoked: Vec<String> = sqlx::query_scalar(
            "update env_keys set revoked_at = $2 where owner_id = $1 and revoked_at is null \
             returning id",
        )
        .bind(user)
        .bind(now)
        .fetch_all(&mut *tx)
        .await?;
        // The agents' keys they made: revoked for good (D336), so a person
        // who returns doesn't revive the copy of a secret they made.
        let agent_keys: Vec<(String, String)> = sqlx::query_as(
            "update env_keys k set revoked_at = $2 from agents a \
             where k.created_by = $1 and k.revoked_at is null and a.id = k.owner_id \
             returning k.id, a.name",
        )
        .bind(user)
        .bind(now)
        .fetch_all(&mut *tx)
        .await?;
        let audit_keys_made = active_made_by(&mut tx, user, now).await?;
        let mut handed: Vec<String> = match new_owner {
            Some(n) => {
                sqlx::query_scalar(
                    "update environments set owner_id = $2, updated_at = now() \
                     where owner_id = $1 returning name",
                )
                .bind(user)
                .bind(n)
                .fetch_all(&mut *tx)
                .await?
            }
            None => Vec::new(),
        };
        handed.sort();
        if let Some(n) = new_owner
            && !handed_entries.is_empty()
        {
            sqlx::query("update catalog_entries set owner_id = $2 where owner_id = $1")
                .bind(user)
                .bind(n)
                .execute(&mut *tx)
                .await?;
            notify(&mut tx, ChangeKind::Catalog).await?;
        }
        if let Some(n) = new_owner
            && (!added_sources.is_empty() || git_mode)
        {
            sqlx::query("update catalog_sources set added_by = $2 where added_by = $1")
                .bind(user)
                .bind(n)
                .execute(&mut *tx)
                .await?;
            sqlx::query("update git_mode set enabled_by = $2 where enabled_by = $1")
                .bind(user)
                .bind(n)
                .execute(&mut *tx)
                .await?;
            notify(&mut tx, ChangeKind::Catalog).await?;
        }
        notify(&mut tx, ChangeKind::Users).await?;
        if !revoked.is_empty() || !agent_keys.is_empty() {
            notify(&mut tx, ChangeKind::Keys).await?;
        }
        if !handed.is_empty() {
            notify(&mut tx, ChangeKind::Environments).await?;
        }
        let ids: Vec<String> = revoked
            .iter()
            .chain(agent_keys.iter().map(|(id, _)| id))
            .cloned()
            .collect();
        let keys = about_keys(&mut tx, &ids).await?;
        let mut events: Vec<_> = keys
            .iter()
            .map(|key| key.revoked(ctx, "offboarded", now))
            .collect();
        // Everything they owned went to the new owner, or they owned nothing.
        let entries: Vec<String> = handed_entries.iter().map(entry_path).collect();
        let sources: Vec<String> = added_sources.iter().map(ToString::to_string).collect();
        let handed_any =
            !handed.is_empty() || !entries.is_empty() || !sources.is_empty() || git_mode;
        if !was_disabled || ended_sessions > 0 || !events.is_empty() || handed_any {
            let after = HandedOverRecord {
                environments: listed(&handed),
                entries: listed(&entries),
                sources: listed(&sources),
                git_mode,
            };
            let known = who(&mut tx, &named).await?;
            let person = known.get(user).ok_or(StoreError::NotFound)?;
            let new_owner = new_owner.and_then(|id| known.get(&id));
            let event = change_event(
                ctx,
                "user.offboarded",
                person.target(),
                None,
                Some(&after),
                now,
            )
            .with_details(json!({
                "new_owner": new_owner.map(|who| who.id),
                "new_owner_email": new_owner.map(|who| &who.name),
                "environments": handed.len(),
                "entries": entries.len(),
                "sources": sources.len(),
                "revoked_keys": revoked.len(),
                "revoked_agent_keys": agent_keys.len(),
                "audit_keys_made": audit_keys_made.len(),
                "ended_sessions": ended_sessions,
            }));
            events.push(event);
        }
        record_many(&mut tx, &events).await?;
        tx.commit().await?;
        let mut agent_keys = agent_keys
            .into_iter()
            .map(|(key, agent)| {
                let id = EnvKeyId::parse(&key).ok_or_else(|| bad_column("key id", &key))?;
                let name =
                    AgentName::parse(&agent).map_err(|_| bad_column("agent name", &agent))?;
                Ok((id, name))
            })
            .collect::<Result<Vec<_>>>()?;
        agent_keys.sort_by(|a, b| (a.1.as_str(), a.0.as_str()).cmp(&(b.1.as_str(), b.0.as_str())));
        Ok(Offboarded {
            dex_subject,
            ended_sessions,
            agent_keys,
            agents: covers,
            revoked_keys: revoked
                .iter()
                .map(|id| EnvKeyId::parse(id).ok_or_else(|| bad_column("key id", id)))
                .collect::<Result<_>>()?,
            handed_over: handed
                .iter()
                .map(|n| EnvName::parse(n).map_err(|_| bad_column("environment name", n)))
                .collect::<Result<_>>()?,
            handed_over_entries: if new_owner.is_some() {
                handed_entries
            } else {
                Vec::new()
            },
            handed_over_sources: if new_owner.is_some() {
                added_sources
            } else {
                Vec::new()
            },
            handed_over_git_mode: new_owner.is_some() && git_mode,
            audit_keys_made,
        })
    }
}

/// The agents `user` holds a level on, directly or through a group they are
/// in, and who else holds Run and Manage on each once their own grants are
/// gone. Read before they are disabled: it is their groups that count, not
/// whether they still hold anything.
async fn agent_covers(conn: &mut PgConnection, user: &Uuid) -> Result<Vec<AgentCover>> {
    let groups = accesses(conn, &[*user])
        .await?
        .remove(user)
        .map(|a| a.groups)
        .unwrap_or_default();
    let is_theirs = |subject: &Subject| match subject {
        Subject::User(id) => id == user,
        Subject::Group(group) => groups.contains(group),
    };
    let mut covers = Vec::new();
    for (_, agent, grants) in grants_by_agent(conn).await? {
        if !grants.iter().any(|g| is_theirs(&g.subject)) {
            continue;
        }
        let others = |level: AgentLevel| -> Vec<Subject> {
            let held: BTreeSet<Subject> = grants
                .iter()
                .filter(|g| g.level == level && g.subject != Subject::User(*user))
                .map(|g| g.subject.clone())
                .collect();
            held.into_iter().collect()
        };
        let (run, manage) = (others(AgentLevel::Run), others(AgentLevel::Manage));
        covers.push(AgentCover {
            agent,
            admins_only: run.is_empty() && manage.is_empty(),
            run,
            manage,
        });
    }
    covers.sort_by(|a, b| a.agent.as_str().cmp(b.agent.as_str()));
    Ok(covers)
}
