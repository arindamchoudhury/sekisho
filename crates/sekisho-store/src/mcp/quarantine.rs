//! What quarantine keeps out of each environment, by the names a caller
//! could use.
//!
//! The listed servers and agents leave quarantined entries out, so to the
//! auth cache one looks like an entry the environment never had. These names
//! are carried beside the lists so that the audit can say why a call was
//! refused. **No allow decision reads them.**

use std::collections::{HashMap, HashSet};

use sqlx::PgConnection;
use uuid::Uuid;

use super::{EnvAgent, EnvServer};
use crate::{EntryKey, Result};

/// What an environment would list but for quarantine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuarantinedTargets {
    /// Names on the MCP endpoint.
    pub mcp_servers: HashSet<String>,
    /// Names in the A2A routes.
    pub a2a_agents: HashSet<String>,
}

/// The names a caller could use for each held entry, given as
/// `(source, name)`: its name, or `<name>-<source>`, since it isn't listed
/// there is no telling which it went by (D257). `listed` is each listed
/// entry's `(name, target)`. A name that now means a listed entry, or
/// Sekisho's own target, is left out.
fn hidden_targets(listed: &[(&str, &str)], held: &[(String, String)]) -> HashSet<String> {
    let taken: HashSet<&str> = listed.iter().map(|(_, target)| *target).collect();
    let mut out = HashSet::new();
    for (source, name) in held {
        let long = format!("{name}-{source}");
        if !taken.contains(long.as_str()) {
            out.insert(long);
        }
        let bare = name.as_str();
        if bare != super::names::OWN
            && !taken.contains(bare)
            && !listed.iter().any(|(listed, _)| *listed == bare)
        {
            out.insert(name.clone());
        }
    }
    out
}

fn listed<'a>(entries: impl Iterator<Item = (&'a EntryKey, &'a str)>) -> Vec<(&'a str, &'a str)> {
    entries
        .map(|(entry, target)| (entry.name.as_str(), target))
        .collect()
}

/// The [`QuarantinedTargets`] of each environment that has any, beside the
/// servers and agents it lists. Where an environment's listed servers, or
/// agents, clash in name, it has none of that kind: nothing of that kind is
/// served there, for the clash.
///
/// An entry is held when it, or every toolkit that delivers it, is
/// quarantined, and lifting that would list it: applied, not removed, and
/// for a server a remote one. With nothing quarantined this reads next to
/// nothing, so it is cheap enough for every reload of the cache.
pub(crate) async fn quarantined_in(
    conn: &mut PgConnection,
    environments: &[Uuid],
    servers: &HashMap<Uuid, std::result::Result<Vec<EnvServer>, String>>,
    agents: &HashMap<Uuid, std::result::Result<Vec<EnvAgent>, String>>,
) -> Result<HashMap<Uuid, QuarantinedTargets>> {
    let rows: Vec<(Uuid, String, String, String)> = sqlx::query_as(
        "with held as ( \
           select id from catalog_entries where quarantined_at is not null \
           union \
           select m.entry_id from catalog_entries t \
             join catalog_toolkit_members m on m.revision_id = t.applied_revision_id \
             where t.quarantined_at is not null \
         ) \
         select g.environment_id, c.kind, s.name, c.name \
         from ( \
           select ee.environment_id, ee.entry_id, false as in_quarantined_toolkit \
           from environment_entries ee \
           where ee.environment_id = any($1) and ee.kind <> 'toolkit' \
             and ee.entry_id in (select id from held) \
           union all \
           select ee.environment_id, m.entry_id, t.quarantined_at is not null \
           from environment_entries ee \
           join catalog_entries t on t.id = ee.entry_id \
           join catalog_toolkit_members m on m.revision_id = t.applied_revision_id \
           where ee.environment_id = any($1) and ee.kind = 'toolkit' \
             and m.entry_id in (select id from held) \
         ) g \
         join catalog_entries c on c.id = g.entry_id \
         join catalog_sources s on s.id = c.source_id \
         join catalog_revisions r on r.id = c.applied_revision_id \
         where c.removed_at is null \
           and (c.kind = 'a2a_agent' \
             or (c.kind = 'mcp_server' and r.spec->'runtime'->>'type' = 'remote')) \
         group by g.environment_id, c.id, s.name \
         having c.quarantined_at is not null or bool_and(g.in_quarantined_toolkit)",
    )
    .bind(environments)
    .fetch_all(conn)
    .await?;
    // By environment: the (source, name) of held servers, and of held agents.
    type Held = (Vec<(String, String)>, Vec<(String, String)>);
    let mut held: HashMap<Uuid, Held> = HashMap::new();
    for (environment, kind, source, name) in rows {
        let (mcp, a2a) = held.entry(environment).or_default();
        if kind == "mcp_server" {
            mcp.push((source, name));
        } else {
            a2a.push((source, name));
        }
    }
    let mut out = HashMap::new();
    for (environment, (mcp, a2a)) in held {
        let mcp_servers = match servers.get(&environment) {
            Some(Ok(list)) => hidden_targets(
                &listed(list.iter().map(|s| (&s.entry, s.target.as_str()))),
                &mcp,
            ),
            _ => HashSet::new(),
        };
        let a2a_agents = match agents.get(&environment) {
            Some(Ok(list)) => hidden_targets(
                &listed(list.iter().map(|a| (&a.entry, a.target.as_str()))),
                &a2a,
            ),
            _ => HashSet::new(),
        };
        out.insert(
            environment,
            QuarantinedTargets {
                mcp_servers,
                a2a_agents,
            },
        );
    }
    Ok(out)
}
