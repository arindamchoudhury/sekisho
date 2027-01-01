//! Agents start read-only (D339, D340, D346): what Sekisho's probes saw of
//! each MCP server's tools, and the tools each agent is granted beyond the
//! read-only default, one at a time.
//!
//! An agent key reaches, on a server that needs no sign-in, the tools that
//! the last probe saw as read-only and never as anything else (the ratchet),
//! and the tools of grants that the entry's owner or an admin approved and
//! that are fresh: the stored digest is the tool's digest now. For an A2A
//! agent the grant is for the literal `*` and is tied to the digest of the
//! entry's applied revision. Everything fails closed: a server never probed,
//! a tool that vanished, a definition that changed and a server that moved
//! reach nothing until it is probed or approved again.
//!
//! Annotations are a server's own hints, which the MCP specification says a
//! client must not trust. They set a default only; the grant and the owner's
//! approval are the control.
//!
//! Locks are taken as everywhere: users, then agents, then entries.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use sekisho_catalog::names::EntryKind;
use sekisho_core::audit::{AuditContext, AuditEvent, Outcome, Target, listed};
use sekisho_core::key_limits::{
    AgentReachable, KeyLimits, MAX_TOOLS_HEADER, Reachable, agent_reach, safe_tool_name,
    tools_header,
};
use sekisho_core::names::AgentName;
pub use sekisho_core::tool_defs::ToolDef;
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::audit::change::{GrantRecord, change_event, entry_path, who};
use crate::audit::{record, record_many};
use crate::catalog::{EntryKey, entry_kind, entry_name, source_name};
use crate::error::{FieldError, bad_column};
use crate::mcp::{ServerSignIn, probe_candidates};
use crate::notify::{ChangeKind, notify};
use crate::{Result, Store, StoreError};

/// How soon a server whose URL moved is probed again, whatever the usual
/// interval.
const MOVED_RETRY: Duration = Duration::seconds(60);

/// Where a grant is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantState {
    Requested,
    Approved,
    Refused,
}

impl GrantState {
    pub fn as_str(self) -> &'static str {
        match self {
            GrantState::Requested => "requested",
            GrantState::Approved => "approved",
            GrantState::Refused => "refused",
        }
    }

    fn parse(text: &str) -> Result<Self> {
        match text {
            "requested" => Ok(GrantState::Requested),
            "approved" => Ok(GrantState::Approved),
            "refused" => Ok(GrantState::Refused),
            other => Err(bad_column("grant state", other)),
        }
    }
}

/// One tool of a server (or `*` of an A2A agent) granted to an agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub id: Uuid,
    pub agent: AgentName,
    pub agent_id: Uuid,
    pub entry: EntryKey,
    pub entry_id: Uuid,
    /// The server's own name for the tool, or `*` for an A2A agent.
    pub tool: String,
    pub state: GrantState,
    pub requested_by: Uuid,
    pub requested_at: OffsetDateTime,
    pub approved_by: Option<Uuid>,
    pub approved_at: Option<OffsetDateTime>,
    /// Approved, but the definition is no longer the one approved (or the
    /// tool is gone): it reaches nothing until approved again.
    pub stale: bool,
    /// What the tool said it did when it was last probed, with control
    /// characters removed, for those who approve. Empty for `*`.
    pub description: String,
    /// The SHA-256, in hex, of the definition the grant is for as it is now:
    /// the tool'"'"'s, or the applied revision'"'"'s for `*`. Empty when unknown.
    pub digest: String,
}

/// What the answer to an approval or a refusal was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decided {
    Done(Box<Grant>),
    /// The caller is neither the entry's owner nor an admin.
    NotOwner,
    /// The caller asked for it, and is not an admin.
    OwnRequest,
    /// The approver named the definition they read, and it is not the one now
    /// stored.
    Changed,
}

/// A server a probe is due for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeTarget {
    pub entry_id: Uuid,
    pub entry: EntryKey,
    pub url: String,
    /// The headers the catalog fixes for it.
    pub headers: Vec<(String, String)>,
}

/// What the probes and the grants give agents, for the auth cache.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolAccess {
    /// By MCP entry: what the last successful probe found.
    pub probed: HashMap<Uuid, ProbedTools>,
    /// The A2A entries each agent holds a fresh `*` grant for: (agent, entry).
    pub a2a: HashMap<(Uuid, Uuid), GrantRef>,
}

/// What a call's record says of the grant it was made with (D365).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrantRef {
    pub id: Uuid,
    /// The SHA-256 of the definition approved, which is the one there now.
    pub digest: [u8; 32],
}

/// What a probe of one server found, for agents.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProbedTools {
    /// The URL the tools were read at.
    pub url: String,
    /// The tools every agent reaches: read-only now and never anything else.
    /// Each with the SHA-256 of its definition.
    pub read_only: BTreeMap<String, [u8; 32]>,
    /// By agent, the tools of its approved grants that are fresh.
    pub granted: HashMap<Uuid, BTreeMap<String, GrantRef>>,
}

impl ToolAccess {
    /// The tools an agent reaches on the server `entry` at `url`: the
    /// default and its fresh grants. None when the server was never probed
    /// or was probed at another URL.
    pub fn tools_of(&self, agent: Uuid, entry: Uuid, url: &str) -> BTreeSet<String> {
        let Some(probed) = self.probed.get(&entry).filter(|p| p.url == url) else {
            return BTreeSet::new();
        };
        let mut tools: BTreeSet<String> = probed.read_only.keys().cloned().collect();
        if let Some(granted) = probed.granted.get(&agent) {
            tools.extend(granted.keys().cloned());
        }
        tools
    }

    /// Why an agent reaches `tool` on the server `entry` at `url`, for the
    /// call's record: the grant it holds, and the definition's SHA-256. A tool
    /// in the read-only default has a definition and no grant.
    pub fn granted_by(
        &self,
        agent: Uuid,
        entry: Uuid,
        url: &str,
        tool: &str,
    ) -> (Option<Uuid>, Option<[u8; 32]>) {
        let Some(probed) = self.probed.get(&entry).filter(|p| p.url == url) else {
            return (None, None);
        };
        match probed.granted.get(&agent).and_then(|tools| tools.get(tool)) {
            Some(grant) => (Some(grant.id), Some(grant.digest)),
            None => (None, probed.read_only.get(tool).copied()),
        }
    }

    /// Whether the agent holds a fresh grant to call the A2A entry.
    pub fn may_call(&self, agent: Uuid, entry: Uuid) -> bool {
        self.a2a.contains_key(&(agent, entry))
    }
}

/// What is read of one grant: the columns and the staleness, with the tool's
/// description.
macro_rules! select_grants {
    () => {
        "select g.id, g.agent_id, a.name as agent, g.entry_id, e.kind, s.name as source, \
         e.name as entry, g.tool, g.state, g.requested_by, g.requested_at, g.approved_by, \
         g.approved_at, coalesce(t.description, '') as description, \
         coalesce(case when g.tool = '*' then r.digest else encode(t.digest, 'hex') end, '') \
              as digest, \
         (g.state = 'approved' and not coalesce(case when g.tool = '*' \
              then g.approved_digest = decode(r.digest, 'hex') \
              else t.present and t.digest = g.approved_digest end, false)) as stale \
         from agent_tool_grants g \
         join agents a on a.id = g.agent_id \
         join catalog_entries e on e.id = g.entry_id \
         join catalog_sources s on s.id = e.source_id \
         left join catalog_revisions r on r.id = e.applied_revision_id \
         left join mcp_tools t on t.entry_id = g.entry_id and t.tool = g.tool"
    };
}

fn grant_from_row(row: &PgRow) -> Result<Grant> {
    let agent: String = row.try_get("agent")?;
    let kind: String = row.try_get("kind")?;
    let source: String = row.try_get("source")?;
    let entry: String = row.try_get("entry")?;
    let state: String = row.try_get("state")?;
    Ok(Grant {
        id: row.try_get("id")?,
        agent: AgentName::parse(&agent).map_err(|_| bad_column("agent name", &agent))?,
        agent_id: row.try_get("agent_id")?,
        entry: EntryKey {
            kind: entry_kind(&kind)?,
            source: source_name(&source)?,
            name: entry_name(&entry)?,
        },
        entry_id: row.try_get("entry_id")?,
        tool: row.try_get("tool")?,
        state: GrantState::parse(&state)?,
        requested_by: row.try_get("requested_by")?,
        requested_at: row.try_get("requested_at")?,
        approved_by: row.try_get("approved_by")?,
        approved_at: row.try_get("approved_at")?,
        stale: row.try_get("stale")?,
        description: row.try_get("description")?,
        digest: row.try_get("digest")?,
    })
}

/// One grant, with its agent and entry looked up by ID.
async fn read_grant(
    conn: &mut PgConnection,
    agent: Uuid,
    entry: Uuid,
    tool: &str,
) -> Result<Grant> {
    find_grant(conn, agent, entry, tool)
        .await?
        .ok_or(StoreError::NotFound)
}

/// [`read_grant`], or `None` when nobody asked for that one.
async fn find_grant(
    conn: &mut PgConnection,
    agent: Uuid,
    entry: Uuid,
    tool: &str,
) -> Result<Option<Grant>> {
    let row = sqlx::query(concat!(
        select_grants!(),
        " where g.agent_id = $1 and g.entry_id = $2 and g.tool = $3"
    ))
    .bind(agent)
    .bind(entry)
    .bind(tool)
    .fetch_optional(conn)
    .await?;
    row.as_ref().map(grant_from_row).transpose()
}

/// The grants with these IDs, by agent and tool.
async fn grants_by_id(conn: &mut PgConnection, ids: &[Uuid]) -> Result<Vec<Grant>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(concat!(
        select_grants!(),
        " where g.id = any($1) order by a.name, g.tool"
    ))
    .bind(ids)
    .fetch_all(conn)
    .await?;
    rows.iter().map(grant_from_row).collect()
}

/// A change to a grant: its event, and the grant before and after, one of
/// which is there.
type GrantChange = (&'static str, Option<Grant>, Option<Grant>);

/// Records each change about the agent, naming the grant as the records of
/// the calls made with it do (D365).
async fn record_grants(
    conn: &mut PgConnection,
    ctx: &AuditContext,
    changes: Vec<GrantChange>,
    now: OffsetDateTime,
) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let requesters: Vec<Uuid> = changes
        .iter()
        .filter_map(|(_, before, after)| after.as_ref().or(before.as_ref()))
        .map(|grant| grant.requested_by)
        .collect();
    let known = who(conn, &requesters).await?;
    let events: Vec<AuditEvent> = changes
        .iter()
        .filter_map(|(event, before, after)| {
            let grant = after.as_ref().or(before.as_ref())?;
            let target = Target {
                kind: "agent",
                id: Some(grant.agent_id.to_string()),
                name: Some(grant.agent.to_string()),
            };
            let before = before.as_ref().map(GrantRecord::from);
            let after = after.as_ref().map(GrantRecord::from);
            let event = change_event(ctx, event, target, before.as_ref(), after.as_ref(), now);
            Some(event.with_details(json!({
                "grant_id": grant.id,
                "entry": entry_path(&grant.entry),
                "tool": grant.tool,
                "requested_by": grant.requested_by,
                "requester": known.get(&grant.requested_by).map(|who| &who.name),
            })))
        })
        .collect();
    record_many(conn, &events).await?;
    Ok(())
}

/// The fresh part of `agent_tool_grants`: approved, and the digest approved
/// is the digest now.
macro_rules! fresh {
    () => {
        "g.state = 'approved' and coalesce(case when g.tool = '*' \
         then g.approved_digest = decode(r.digest, 'hex') \
         else t.present and t.digest = g.approved_digest end, false)"
    };
}

/// A digest column, which the table's check keeps at 32 bytes.
fn sha256(bytes: Vec<u8>) -> Result<[u8; 32]> {
    bytes
        .try_into()
        .map_err(|_| bad_column("definition digest", "not 32 bytes"))
}

/// Everything the auth cache holds of the probes and the grants.
pub(crate) async fn tool_access_in(conn: &mut PgConnection) -> Result<ToolAccess> {
    let mut access = ToolAccess::default();
    let probes: Vec<(Uuid, String)> =
        sqlx::query_as("select entry_id, url from mcp_tool_probes where url is not null")
            .fetch_all(&mut *conn)
            .await?;
    for (entry, url) in probes {
        access.probed.insert(
            entry,
            ProbedTools {
                url,
                ..ProbedTools::default()
            },
        );
    }
    let defaults: Vec<(Uuid, String, Vec<u8>)> = sqlx::query_as(
        "select entry_id, tool, digest from mcp_tools \
         where present and read_only and not ever_not_read_only",
    )
    .fetch_all(&mut *conn)
    .await?;
    for (entry, tool, digest) in defaults {
        if let Some(probed) = access.probed.get_mut(&entry) {
            probed.read_only.insert(tool, sha256(digest)?);
        }
    }
    let grants: Vec<(Uuid, Uuid, String, Uuid, Vec<u8>)> = sqlx::query_as(concat!(
        "select g.agent_id, g.entry_id, g.tool, g.id, g.approved_digest \
         from agent_tool_grants g \
         join catalog_entries e on e.id = g.entry_id \
         left join catalog_revisions r on r.id = e.applied_revision_id \
         left join mcp_tools t on t.entry_id = g.entry_id and t.tool = g.tool \
         where ",
        fresh!()
    ))
    .fetch_all(&mut *conn)
    .await?;
    for (agent, entry, tool, id, digest) in grants {
        let grant = GrantRef {
            id,
            digest: sha256(digest)?,
        };
        if tool == "*" {
            access.a2a.insert((agent, entry), grant);
        } else if let Some(probed) = access.probed.get_mut(&entry) {
            probed.granted.entry(agent).or_default().insert(tool, grant);
        }
    }
    Ok(access)
}

fn invalid(field: &str, message: impl Into<String>) -> StoreError {
    StoreError::Validation(vec![FieldError::new(field, message)])
}

/// The entry's ID, kind and owner, locked against a change.
async fn lock_entry(conn: &mut PgConnection, key: &EntryKey) -> Result<(Uuid, EntryKind, Uuid)> {
    let row: Option<(Uuid, String, Uuid)> = sqlx::query_as(
        "select e.id, e.kind, e.owner_id from catalog_entries e \
         join catalog_sources s on s.id = e.source_id \
         where e.kind = $1 and s.name = $2 and e.name = $3 for no key update of e",
    )
    .bind(key.kind.as_str())
    .bind(key.source.as_str())
    .bind(key.name.as_str())
    .fetch_optional(conn)
    .await?;
    let (id, kind, owner) = row.ok_or(StoreError::NotFound)?;
    Ok((id, entry_kind(&kind)?, owner))
}

/// The agent's ID and the entry its address is, if any.
async fn agent_of(conn: &mut PgConnection, name: &AgentName) -> Result<Uuid> {
    sqlx::query_scalar("select id from agents where name = $1")
        .bind(name.as_str())
        .fetch_optional(conn)
        .await?
        .ok_or(StoreError::NotFound)
}

/// The header the agent's live keys would carry if `extra` (an approved
/// tool) were granted: the longest, and the environment it is for.
async fn longest_header(
    conn: &mut PgConnection,
    agent: Uuid,
    access: &ToolAccess,
) -> Result<Option<(String, usize)>> {
    type KeyRow = (String, Uuid, String, Option<Vec<Uuid>>, Option<Vec<Uuid>>);
    let keys: Vec<KeyRow> = sqlx::query_as(
        "select k.id, k.environment_id, e.name, k.entries, k.tools_limited \
         from env_keys k join environments e on e.id = k.environment_id \
         where k.owner_id = $1 and k.revoked_at is null order by k.id",
    )
    .bind(agent)
    .fetch_all(&mut *conn)
    .await?;
    if keys.is_empty() {
        return Ok(None);
    }
    let ids: Vec<&str> = keys.iter().map(|k| k.0.as_str()).collect();
    let rows: Vec<(String, Uuid, String)> =
        sqlx::query_as("select key_id, entry_id, tool from env_key_tools where key_id = any($1)")
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await?;
    let mut limited: HashMap<&str, BTreeMap<Uuid, Vec<String>>> = HashMap::new();
    for (key, entry, tool) in &rows {
        limited
            .entry(key.as_str())
            .or_default()
            .entry(*entry)
            .or_default()
            .push(tool.clone());
    }
    let mut env_ids: Vec<Uuid> = keys.iter().map(|k| k.1).collect();
    env_ids.sort();
    env_ids.dedup();
    let servers = crate::mcp::env_servers_in(conn, &env_ids).await?;
    let mut longest: Option<(String, usize)> = None;
    for (id, environment, name, entries, tools_limited) in &keys {
        let Some(Ok(listed)) = servers.get(environment).map(|r| r.as_ref()) else {
            continue;
        };
        let mut by_entry = limited.remove(id.as_str()).unwrap_or_default();
        let limits = KeyLimits {
            models: None,
            entries: entries.clone(),
            tools: tools_limited.as_ref().map(|ids| {
                ids.iter()
                    .map(|e| (*e, by_entry.remove(e).unwrap_or_default()))
                    .collect()
            }),
        };
        let sets: Vec<(&crate::mcp::EnvServer, BTreeSet<String>)> = listed
            .iter()
            .filter(|s| s.sign_in == ServerSignIn::None)
            .map(|s| (s, access.tools_of(agent, s.entry_id, &s.url)))
            .collect();
        let reachable: Vec<AgentReachable<'_>> = sets
            .iter()
            .map(|(s, tools)| AgentReachable {
                server: Reachable {
                    target: &s.target,
                    entry: s.entry_id,
                    env_tools: s.tools.as_deref(),
                },
                tools: Some(tools),
            })
            .collect();
        let size = tools_header(&agent_reach(Some(&limits), &reachable)).len();
        if longest.as_ref().is_none_or(|(_, n)| size > *n) {
            longest = Some((name.clone(), size));
        }
    }
    Ok(longest)
}

impl Store {
    /// Claims the probes that are due: the servers of environments that need
    /// no sign-in, not probed in `every` (or, once their URL moved, in a
    /// minute). One replica probes a server at a time.
    pub async fn claim_tool_probes(
        &self,
        now: OffsetDateTime,
        every: Duration,
    ) -> Result<Vec<ProbeTarget>> {
        let mut tx = self.pool.begin().await?;
        let mut candidates: BTreeMap<Uuid, ProbeTarget> = BTreeMap::new();
        for server in probe_candidates(&mut tx).await? {
            if server.sign_in != ServerSignIn::None {
                continue;
            }
            candidates.entry(server.entry_id).or_insert(ProbeTarget {
                entry_id: server.entry_id,
                entry: server.entry,
                url: server.url,
                headers: server.fixed_headers,
            });
        }
        let mut due = Vec::new();
        for target in candidates.into_values() {
            let claimed: Option<Uuid> = sqlx::query_scalar(
                "insert into mcp_tool_probes as p (entry_id, claimed_at) values ($1, $2) \
                 on conflict (entry_id) do update set claimed_at = $2 \
                 where p.claimed_at <= $2 - $3::float8 * interval '1 second' \
                    or (p.url is not null and p.url <> $4 and p.claimed_at <= $2 - least($5::float8 * power(2::float8, p.failures::float8), $3::float8) * interval '1 second') \
                 returning entry_id",
            )
            .bind(target.entry_id)
            .bind(now)
            .bind(every.as_seconds_f64())
            .bind(&target.url)
            .bind(MOVED_RETRY.as_seconds_f64())
            .fetch_optional(&mut *tx)
            .await?;
            if claimed.is_some() {
                due.push(target);
            }
        }
        tx.commit().await?;
        Ok(due)
    }

    /// Notes that a probe of the entry's server failed, which makes a server
    /// that moved wait longer before it is asked again (twice as long each
    /// time, up to the usual interval).
    pub async fn probe_failed(&self, entry: Uuid, _now: OffsetDateTime) -> Result<()> {
        sqlx::query(
            "update mcp_tool_probes set failures = least(failures + 1, 20) where entry_id = $1",
        )
        .bind(entry)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Keeps what a successful probe of the entry's server at `url` found,
    /// all of it or (on an error) none. A tool seen not read-only stays out
    /// of the default for good; one the server no longer lists is kept and
    /// reached by no one. An approved grant whose tool changed or vanished,
    /// or whose server moved, stops working.
    ///
    /// A tool whose stored digest is an earlier release's (issue #73) and that
    /// is unchanged as far as that release looked keeps its approvals, which
    /// are moved to the digest it has now. One that was away doesn't: what
    /// that release didn't look at could have changed at any time since.
    ///
    /// Each such grant is recorded, and the tools first seen as read-only,
    /// all in one record: a server that renames its tools can't make one for
    /// each.
    pub async fn record_probe(
        &self,
        entry: Uuid,
        url: &str,
        tools: &[ToolDef],
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<()> {
        let mut seen: BTreeMap<&str, &ToolDef> = BTreeMap::new();
        for tool in tools {
            if seen.insert(tool.name.as_str(), tool).is_some() {
                return Err(invalid(
                    "tools",
                    format!("the server lists {:?} twice", tool.name),
                ));
            }
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query("select 1 from catalog_entries where id = $1 for no key update")
            .bind(entry)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(StoreError::NotFound)?;
        let probe: Option<Option<String>> =
            sqlx::query_scalar("select url from mcp_tool_probes where entry_id = $1 for update")
                .bind(entry)
                .fetch_optional(&mut *tx)
                .await?;
        let moved = probe.flatten().is_some_and(|before| before != url);
        let old: Vec<(String, Vec<u8>, bool, bool, bool)> = sqlx::query_as(
            "select tool, digest, read_only, ever_not_read_only, present from mcp_tools \
             where entry_id = $1 for update",
        )
        .bind(entry)
        .fetch_all(&mut *tx)
        .await?;
        let old: HashMap<String, (Vec<u8>, bool, bool, bool)> = old
            .into_iter()
            .map(|(t, d, r, e, p)| (t, (d, r, e, p)))
            .collect();

        let mut changed = moved;
        let mut write: Vec<&ToolDef> = Vec::new();
        let mut carried: Vec<&ToolDef> = Vec::new();
        let mut unchanged: Vec<&str> = Vec::new();
        let mut first_read_only: Vec<String> = Vec::new();
        for (name, tool) in &seen {
            match old.get(*name) {
                None => {
                    if tool.read_only {
                        first_read_only.push((*name).to_owned());
                    }
                    write.push(tool);
                }
                Some((digest, read_only, ever, present)) => {
                    if *present && digest.as_slice() == tool.digest_before.as_slice() {
                        carried.push(tool);
                    }
                    if digest.as_slice() != tool.digest.as_slice()
                        || *read_only != tool.read_only
                        || (!tool.read_only && !*ever)
                        || !*present
                    {
                        write.push(tool);
                    } else {
                        unchanged.push(name);
                    }
                }
            }
        }
        let vanished: Vec<&str> = old
            .iter()
            .filter(|(name, (.., present))| *present && !seen.contains_key(name.as_str()))
            .map(|(name, _)| name.as_str())
            .collect();
        changed |= !write.is_empty() || !vanished.is_empty();
        // The approvals as they are before any of that is written.
        let mut approved: HashMap<Uuid, Grant> = HashMap::new();
        if changed {
            let rows = sqlx::query(concat!(
                select_grants!(),
                " where g.entry_id = $1 and g.state = 'approved'"
            ))
            .bind(entry)
            .fetch_all(&mut *tx)
            .await?;
            for row in &rows {
                let grant = grant_from_row(row)?;
                approved.insert(grant.id, grant);
            }
        }

        if !write.is_empty() {
            let names: Vec<&str> = write.iter().map(|t| t.name.as_str()).collect();
            let digests: Vec<&[u8]> = write.iter().map(|t| t.digest.as_slice()).collect();
            let read_only: Vec<bool> = write.iter().map(|t| t.read_only).collect();
            let ever: Vec<bool> = write.iter().map(|t| !t.read_only).collect();
            let descriptions: Vec<&str> = write.iter().map(|t| t.description.as_str()).collect();
            sqlx::query(
                "insert into mcp_tools as m (entry_id, tool, digest, read_only, ever_not_read_only, \
                 present, description, first_seen_at, seen_at) \
                 select $1, n, d, r, e, true, x, $7, $7 \
                 from unnest($2::text[], $3::bytea[], $4::bool[], $5::bool[], $6::text[]) \
                      as u (n, d, r, e, x) \
                 on conflict (entry_id, tool) do update set digest = excluded.digest, \
                 read_only = excluded.read_only, \
                 ever_not_read_only = m.ever_not_read_only or excluded.ever_not_read_only, \
                 present = true, description = excluded.description, seen_at = excluded.seen_at",
            )
            .bind(entry)
            .bind(&names)
            .bind(&digests)
            .bind(&read_only)
            .bind(&ever)
            .bind(&descriptions)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        if !carried.is_empty() {
            let names: Vec<&str> = carried.iter().map(|t| t.name.as_str()).collect();
            let before: Vec<&[u8]> = carried.iter().map(|t| t.digest_before.as_slice()).collect();
            let digests: Vec<&[u8]> = carried.iter().map(|t| t.digest.as_slice()).collect();
            sqlx::query(
                "update agent_tool_grants g set approved_digest = u.d \
                 from unnest($2::text[], $3::bytea[], $4::bytea[]) as u (n, b, d) \
                 where g.entry_id = $1 and g.state = 'approved' and g.tool = u.n \
                 and g.approved_digest = u.b",
            )
            .bind(entry)
            .bind(&names)
            .bind(&before)
            .bind(&digests)
            .execute(&mut *tx)
            .await?;
        }
        if !unchanged.is_empty() {
            sqlx::query("update mcp_tools set seen_at = $3 where entry_id = $1 and tool = any($2)")
                .bind(entry)
                .bind(&unchanged)
                .bind(now)
                .execute(&mut *tx)
                .await?;
        }
        if !vanished.is_empty() {
            sqlx::query(
                "update mcp_tools set present = false where entry_id = $1 and tool = any($2)",
            )
            .bind(entry)
            .bind(&vanished)
            .execute(&mut *tx)
            .await?;
        }
        // A server that moved is another server as far as an approval goes:
        // the owner approved the tools of the one they saw.
        if moved {
            sqlx::query(
                "update agent_tool_grants set state = 'requested', approved_by = null, \
                 approved_at = null, approved_digest = null \
                 where entry_id = $1 and state = 'approved' and tool <> '*'",
            )
            .bind(entry)
            .execute(&mut *tx)
            .await?;
        }
        // The grants this ended: fresh until now, or taken back because the
        // server moved. And those it moved to another format of digest.
        let moved_on: BTreeSet<&str> = carried.iter().map(|t| t.name.as_str()).collect();
        let mut ended = Vec::new();
        let ids: Vec<Uuid> = approved.keys().copied().collect();
        for after in grants_by_id(&mut tx, &ids).await? {
            let before = approved.remove(&after.id);
            if before
                .as_ref()
                .is_some_and(|b| b.state != after.state || (after.stale && !b.stale))
            {
                ended.push(("tool_grant.stale", before, Some(after)));
            } else if !after.stale && moved_on.contains(after.tool.as_str()) {
                ended.push(("tool_grant.carried_over", before, Some(after)));
            }
        }
        record_grants(&mut tx, ctx, ended, now).await?;
        if !first_read_only.is_empty() {
            let (kind, source, name): (String, String, String) = sqlx::query_as(
                "select e.kind, s.name, e.name from catalog_entries e \
                 join catalog_sources s on s.id = e.source_id where e.id = $1",
            )
            .bind(entry)
            .fetch_one(&mut *tx)
            .await?;
            let key = EntryKey {
                kind: entry_kind(&kind)?,
                source: source_name(&source)?,
                name: entry_name(&name)?,
            };
            let event = ctx
                .event("tool.first_seen_read_only", Outcome::Success, now)
                .with_target(Target {
                    kind: "mcp_server",
                    id: Some(entry.to_string()),
                    name: Some(name),
                })
                .with_details(json!({
                    "entry": entry_path(&key),
                    "tools": listed(&first_read_only),
                    "count": first_read_only.len(),
                }));
            record(&mut tx, &event).await?;
        }
        sqlx::query(
            "insert into mcp_tool_probes (entry_id, url, claimed_at, probed_at) \
             values ($1, $2, $3, $3) on conflict (entry_id) do update \
             set url = $2, probed_at = $3, failures = 0, \
             claimed_at = greatest(mcp_tool_probes.claimed_at, $3)",
        )
        .bind(entry)
        .bind(url)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        if changed {
            notify(&mut tx, ChangeKind::Agents).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// `tools` of the MCP server (or `*` of the A2A agent) `entry`, asked for
    /// `agent` by `by`. A tool must have been seen by a probe and be there
    /// now, must not be in the read-only default already, and can't be `*`
    /// of a server. An A2A agent takes `*` only, and one that is another
    /// agent's address is refused: agents hold no Call. A tool already
    /// requested or approved stays as it is; one refused is requested
    /// again.
    pub async fn request_grants(
        &self,
        agent: &AgentName,
        entry: &EntryKey,
        tools: &[String],
        by: Uuid,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<Vec<Grant>> {
        let mut errors = Vec::new();
        if tools.is_empty() {
            errors.push(FieldError::new("tools", "name at least one tool"));
        }
        let mut tx = self.pool.begin().await?;
        let agent_id = agent_of(&mut tx, agent).await?;
        let (entry_id, kind, _) = lock_entry(&mut tx, entry).await?;
        let wanted: BTreeSet<&str> = tools.iter().map(String::as_str).collect();
        match kind {
            EntryKind::A2aAgent => {
                if wanted != BTreeSet::from(["*"]) {
                    errors.push(FieldError::new(
                        "tools",
                        "an A2A agent is granted whole: use [\"*\"]",
                    ));
                }
                let linked: bool =
                    sqlx::query_scalar("select exists (select 1 from agents where entry_id = $1)")
                        .bind(entry_id)
                        .fetch_one(&mut *tx)
                        .await?;
                if linked {
                    errors.push(FieldError::new(
                        "entry",
                        "this is the address of a Sekisho agent, which agents don't call",
                    ));
                }
            }
            EntryKind::McpServer => {
                let rows: Vec<(String, bool, bool, bool)> = sqlx::query_as(
                    "select tool, present, read_only, ever_not_read_only from mcp_tools \
                     where entry_id = $1 and tool = any($2)",
                )
                .bind(entry_id)
                .bind(tools)
                .fetch_all(&mut *tx)
                .await?;
                let found: HashMap<&str, (bool, bool, bool)> = rows
                    .iter()
                    .map(|(t, p, r, e)| (t.as_str(), (*p, *r, *e)))
                    .collect();
                for tool in &wanted {
                    if !safe_tool_name(tool) {
                        errors.push(FieldError::new(
                            "tools",
                            format!("{tool:?} is not a tool name Sekisho can carry"),
                        ));
                        continue;
                    }
                    match found.get(tool) {
                        None => errors.push(FieldError::new(
                            "tools",
                            format!("{tool:?} was not seen on the server by a probe"),
                        )),
                        Some((false, ..)) => errors.push(FieldError::new(
                            "tools",
                            format!("{tool:?} is not on the server now"),
                        )),
                        Some((true, true, false)) => errors.push(FieldError::new(
                            "tools",
                            format!("{tool:?} is read-only: agents reach it without a grant"),
                        )),
                        Some(_) => {}
                    }
                }
            }
            _ => errors.push(FieldError::new(
                "entry",
                "grants are for MCP servers and A2A agents",
            )),
        }
        if !errors.is_empty() {
            return Err(StoreError::Validation(errors));
        }
        let mut made: Vec<GrantChange> = Vec::new();
        let mut grants = Vec::new();
        for tool in &wanted {
            let before = find_grant(&mut tx, agent_id, entry_id, tool).await?;
            // An approval that went stale asks for a new one.
            let renewed = sqlx::query(
                "update agent_tool_grants g set state = 'requested', approved_by = null, \
                 approved_at = null, approved_digest = null, requested_by = $4, requested_at = $5 \
                 where g.agent_id = $1 and g.entry_id = $2 and g.tool = $3 and g.state = 'approved' \
                 and g.approved_digest is distinct from (case when g.tool = '*' \
                    then (select decode(r.digest, 'hex') from catalog_entries e \
                          join catalog_revisions r on r.id = e.applied_revision_id \
                          where e.id = g.entry_id) \
                    else (select t.digest from mcp_tools t where t.entry_id = g.entry_id \
                          and t.tool = g.tool and t.present) end)",
            )
            .bind(agent_id)
            .bind(entry_id)
            .bind(tool)
            .bind(by)
            .bind(now)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            let wrote = renewed
                + sqlx::query(
                    "insert into agent_tool_grants as g \
                 (agent_id, entry_id, tool, requested_by, requested_at, state) \
                 values ($1, $2, $3, $4, $5, 'requested') \
                 on conflict (agent_id, entry_id, tool) do update \
                 set state = 'requested', requested_by = $4, requested_at = $5 \
                 where g.state = 'refused'",
                )
                .bind(agent_id)
                .bind(entry_id)
                .bind(tool)
                .bind(by)
                .bind(now)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            let grant = read_grant(&mut tx, agent_id, entry_id, tool).await?;
            if wrote > 0 {
                made.push(("tool_grant.requested", before, Some(grant.clone())));
            }
            grants.push(grant);
        }
        record_grants(&mut tx, ctx, made, now).await?;
        tx.commit().await?;
        Ok(grants)
    }

    /// The owner of the entry or an admin (`by_admin`) approves the grant:
    /// it stores the definition as it is now, a tool's digest or an A2A
    /// agent's applied revision, and holds only for that. Whoever asked for
    /// it can't approve it, unless they are an admin. Approving again an
    /// approved grant that went stale renews it. A grant for a tool that
    /// isn't on the server now, or that would make an agent key's tool list
    /// past the cap, is refused.
    #[allow(clippy::too_many_arguments)]
    pub async fn approve_grant(
        &self,
        agent: &AgentName,
        entry: &EntryKey,
        tool: &str,
        by: Uuid,
        by_admin: bool,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<Decided> {
        self.approve_grant_seen(agent, entry, tool, by, by_admin, None, now, ctx)
            .await
    }

    /// [`Store::approve_grant`] that names the definition the approver read:
    /// the hex digest the listing showed. If the tool is another by now,
    /// nothing is approved and the answer is [`Decided::Changed`]. Without a
    /// name, the definition now stored is approved.
    #[allow(clippy::too_many_arguments)]
    pub async fn approve_grant_seen(
        &self,
        agent: &AgentName,
        entry: &EntryKey,
        tool: &str,
        by: Uuid,
        by_admin: bool,
        seen: Option<&str>,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<Decided> {
        let mut tx = self.pool.begin().await?;
        let agent_id = agent_of(&mut tx, agent).await?;
        let (entry_id, kind, owner) = lock_entry(&mut tx, entry).await?;
        let row: Option<(Uuid, String, Option<Vec<u8>>)> = sqlx::query_as(
            "select requested_by, state, approved_digest from agent_tool_grants \
             where agent_id = $1 and entry_id = $2 and tool = $3 for update",
        )
        .bind(agent_id)
        .bind(entry_id)
        .bind(tool)
        .fetch_optional(&mut *tx)
        .await?;
        let (requested_by, state, approved_digest) = row.ok_or(StoreError::NotFound)?;
        if !by_admin && owner != by {
            return Ok(Decided::NotOwner);
        }
        if !by_admin && requested_by == by {
            return Ok(Decided::OwnRequest);
        }
        let digest: Option<Vec<u8>> = if kind == EntryKind::A2aAgent {
            sqlx::query_scalar(
                "select decode(r.digest, 'hex') from catalog_entries e \
                 join catalog_revisions r on r.id = e.applied_revision_id where e.id = $1",
            )
            .bind(entry_id)
            .fetch_optional(&mut *tx)
            .await?
        } else {
            sqlx::query_scalar(
                "select digest from mcp_tools where entry_id = $1 and tool = $2 and present",
            )
            .bind(entry_id)
            .bind(tool)
            .fetch_optional(&mut *tx)
            .await?
        };
        let digest = digest.ok_or_else(|| {
            invalid(
                "tool",
                format!("{tool:?} is not on the server as far as a probe saw"),
            )
        })?;
        if let Some(seen) = seen {
            if seen.len() != 64 || !seen.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid("digest", "a digest is 64 hexadecimal digits"));
            }
            if !seen.eq_ignore_ascii_case(&to_hex(&digest)) {
                return Ok(Decided::Changed);
            }
        }
        let before = read_grant(&mut tx, agent_id, entry_id, tool).await?;
        // Already approved for this definition: nothing to change or say.
        if state == "approved" && approved_digest.as_deref() == Some(digest.as_slice()) {
            return Ok(Decided::Done(Box::new(before)));
        }
        sqlx::query(
            "update agent_tool_grants set state = 'approved', approved_by = $4, \
             approved_at = $5, approved_digest = $6 \
             where agent_id = $1 and entry_id = $2 and tool = $3",
        )
        .bind(agent_id)
        .bind(entry_id)
        .bind(tool)
        .bind(by)
        .bind(now)
        .bind(&digest)
        .execute(&mut *tx)
        .await?;
        let access = tool_access_in(&mut tx).await?;
        if let Some((environment, size)) = longest_header(&mut tx, agent_id, &access).await?
            && size > MAX_TOOLS_HEADER
        {
            return Err(StoreError::Validation(vec![
                FieldError::new(
                    "tool",
                    format!(
                        "this would make the tool list of a key of this agent in {environment} \
                         {size} bytes, past the {MAX_TOOLS_HEADER} allowed; narrow the key's \
                         tools first"
                    ),
                )
                .coded("key_limits"),
            ]));
        }
        let grant = read_grant(&mut tx, agent_id, entry_id, tool).await?;
        let change = ("tool_grant.approved", Some(before), Some(grant.clone()));
        record_grants(&mut tx, ctx, vec![change], now).await?;
        notify(&mut tx, ChangeKind::Agents).await?;
        tx.commit().await?;
        Ok(Decided::Done(Box::new(grant)))
    }

    /// The owner of the entry or an admin refuses the grant. A grant that
    /// was approved stops working.
    pub async fn refuse_grant(
        &self,
        agent: &AgentName,
        entry: &EntryKey,
        tool: &str,
        by: Uuid,
        by_admin: bool,
        ctx: &AuditContext,
    ) -> Result<Decided> {
        let mut tx = self.pool.begin().await?;
        let agent_id = agent_of(&mut tx, agent).await?;
        let (entry_id, _, owner) = lock_entry(&mut tx, entry).await?;
        // The entry's lock keeps the grant as it is read.
        let before = read_grant(&mut tx, agent_id, entry_id, tool).await?;
        if !by_admin && owner != by {
            return Ok(Decided::NotOwner);
        }
        if before.state == GrantState::Refused {
            return Ok(Decided::Done(Box::new(before)));
        }
        sqlx::query(
            "update agent_tool_grants set state = 'refused', approved_by = null, \
             approved_at = null, approved_digest = null \
             where agent_id = $1 and entry_id = $2 and tool = $3",
        )
        .bind(agent_id)
        .bind(entry_id)
        .bind(tool)
        .execute(&mut *tx)
        .await?;
        let grant = read_grant(&mut tx, agent_id, entry_id, tool).await?;
        if before.state == GrantState::Approved {
            notify(&mut tx, ChangeKind::Agents).await?;
        }
        let change = ("tool_grant.refused", Some(before), Some(grant.clone()));
        record_grants(&mut tx, ctx, vec![change], OffsetDateTime::now_utc()).await?;
        tx.commit().await?;
        Ok(Decided::Done(Box::new(grant)))
    }

    /// Takes the grant away, whatever state it is in.
    pub async fn revoke_grant(
        &self,
        agent: &AgentName,
        entry: &EntryKey,
        tool: &str,
        ctx: &AuditContext,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let agent_id = agent_of(&mut tx, agent).await?;
        let (entry_id, ..) = lock_entry(&mut tx, entry).await?;
        let grant = read_grant(&mut tx, agent_id, entry_id, tool).await?;
        sqlx::query("delete from agent_tool_grants where id = $1")
            .bind(grant.id)
            .execute(&mut *tx)
            .await?;
        if grant.state == GrantState::Approved {
            notify(&mut tx, ChangeKind::Agents).await?;
        }
        let change = ("tool_grant.revoked", Some(grant), None);
        record_grants(&mut tx, ctx, vec![change], OffsetDateTime::now_utc()).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Every grant of the agent, in every state, by entry and tool.
    pub async fn grants(&self, agent: &AgentName) -> Result<Vec<Grant>> {
        let mut conn = self.pool.acquire().await?;
        let agent_id = agent_of(&mut conn, agent).await?;
        let rows = sqlx::query(concat!(
            select_grants!(),
            " where g.agent_id = $1 order by s.name, e.name, g.tool"
        ))
        .bind(agent_id)
        .fetch_all(&mut *conn)
        .await?;
        rows.iter().map(grant_from_row).collect()
    }

    /// The grants waiting for a decision on entries `owner` owns, or on all
    /// entries when `owner` is `None` (an admin), oldest first: those asked
    /// for, and those approved for a definition that changed since, while the
    /// tool is there to be approved again.
    pub async fn pending_grants(&self, owner: Option<Uuid>) -> Result<Vec<Grant>> {
        let rows = sqlx::query(concat!(
            select_grants!(),
            " where (g.state = 'requested' or (g.state = 'approved' \
                  and case when g.tool = '*' \
                      then g.approved_digest is distinct from decode(r.digest, 'hex') \
                      else t.present and t.digest <> g.approved_digest end)) \
             and ($1::uuid is null or e.owner_id = $1) \
             order by g.requested_at, a.name, s.name, e.name, g.tool"
        ))
        .bind(owner)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(grant_from_row).collect()
    }

    /// What the probes saw of the entry's tools, for approvers and tests:
    /// the tool, whether it is read-only now, ever was not, and is present.
    pub async fn probed_tools(&self, entry: Uuid) -> Result<Vec<ProbedTool>> {
        let rows: Vec<(String, bool, bool, bool, String)> = sqlx::query_as(
            "select tool, read_only, ever_not_read_only, present, description from mcp_tools \
             where entry_id = $1 order by tool",
        )
        .bind(entry)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(
                |(name, read_only, ever_not_read_only, present, description)| ProbedTool {
                    name,
                    read_only,
                    ever_not_read_only,
                    present,
                    description,
                },
            )
            .collect())
    }

    /// The tools in the read-only default and the grants that are fresh, as
    /// the hooks' cache reads them.
    pub async fn tool_access(&self) -> Result<ToolAccess> {
        let mut conn = self.pool.acquire().await?;
        tool_access_in(&mut conn).await
    }

    /// The owner of the entry.
    pub async fn entry_owner(&self, entry: &EntryKey) -> Result<Uuid> {
        let mut conn = self.pool.acquire().await?;
        let (_, _, owner) = lock_entry_read(&mut conn, entry).await?;
        Ok(owner)
    }
}

/// One tool of a server as a probe saw it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbedTool {
    pub name: String,
    pub read_only: bool,
    pub ever_not_read_only: bool,
    pub present: bool,
    pub description: String,
}

/// [`lock_entry`] without the lock.
async fn lock_entry_read(
    conn: &mut PgConnection,
    key: &EntryKey,
) -> Result<(Uuid, EntryKind, Uuid)> {
    let row: Option<(Uuid, String, Uuid)> = sqlx::query_as(
        "select e.id, e.kind, e.owner_id from catalog_entries e \
         join catalog_sources s on s.id = e.source_id \
         where e.kind = $1 and s.name = $2 and e.name = $3",
    )
    .bind(key.kind.as_str())
    .bind(key.source.as_str())
    .bind(key.name.as_str())
    .fetch_optional(conn)
    .await?;
    let (id, kind, owner) = row.ok_or(StoreError::NotFound)?;
    Ok((id, entry_kind(&kind)?, owner))
}

/// Records the approved `*` grants on the A2A entry `entry` that were fresh
/// for the revision `old`, the one in use until now, and aren't for the one
/// in use now. A grant that was already stale is not named again.
pub(crate) async fn record_a2a_gone_stale(
    conn: &mut PgConnection,
    entry: Uuid,
    old: Uuid,
    ctx: &AuditContext,
) -> Result<()> {
    let gone: Vec<(Uuid, String)> = sqlx::query_as(
        "select g.id, was.digest from agent_tool_grants g \
         join catalog_entries e on e.id = g.entry_id \
         join catalog_revisions was on was.id = $2 \
         left join catalog_revisions now on now.id = e.applied_revision_id \
         where g.entry_id = $1 and g.tool = '*' and g.state = 'approved' \
         and g.approved_digest = decode(was.digest, 'hex') \
         and g.approved_digest is distinct from decode(now.digest, 'hex')",
    )
    .bind(entry)
    .bind(old)
    .fetch_all(&mut *conn)
    .await?;
    let was: HashMap<Uuid, String> = gone.into_iter().collect();
    let ids: Vec<Uuid> = was.keys().copied().collect();
    let changes = grants_by_id(conn, &ids)
        .await?
        .into_iter()
        .map(|after| {
            let before = Grant {
                stale: false,
                digest: was.get(&after.id).cloned().unwrap_or_default(),
                ..after.clone()
            };
            ("tool_grant.stale", Some(before), Some(after))
        })
        .collect();
    record_grants(conn, ctx, changes, OffsetDateTime::now_utc()).await
}

fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}
