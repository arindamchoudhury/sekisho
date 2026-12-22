//! What an environment key may reach beyond what its environment lists
//! (D337, D338): kept with the key, checked when it is made and shown as the
//! API shows it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use sekisho_catalog::names::{EntryKind, EntryName, SourceName};
use sekisho_core::key_limits::{
    KeyLimits, MAX_TOOLS_HEADER, Reachable, reach, safe_tool_name, tools_header,
};
use sekisho_core::keys::EnvKeyId;
use sekisho_core::names::{AgentName, EnvName, ModelName};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::catalog::EntryKey;
use crate::environments::catalogs_in;
use crate::error::{FieldError, bad_column, check};
use crate::mcp::{EnvServer, env_servers_in};
use crate::{EnvKey, Result, Store, StoreError};

/// The limits a key is asked to have. `None` is no limit; an empty list is
/// nothing, never "all".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LimitsSpec {
    /// Models the environment lists.
    pub models: Option<Vec<ModelName>>,
    /// MCP servers and A2A agents the environment lists.
    pub entries: Option<Vec<EntryKey>>,
    /// Per MCP server, the server's own tool names.
    pub tools: Option<Vec<(EntryKey, Vec<String>)>>,
}

/// An entry a key lists, as the API shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LimitEntry {
    /// `mcp-servers/<source>/<name>` or `a2a-agents/<source>/<name>`; the
    /// entry's ID when the catalog no longer has it.
    pub entry: String,
    /// The catalog or the environment no longer has the entry: it matches
    /// nothing.
    pub removed: bool,
}

/// One server's tools in a key's list, as the API shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LimitTools {
    pub entry: String,
    pub tools: Vec<String>,
    pub removed: bool,
}

/// A key's limits as the API shows them; `None` is no limit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LimitsView {
    pub models: Option<Vec<String>>,
    pub entries: Option<Vec<LimitEntry>>,
    pub tools: Option<Vec<LimitTools>>,
}

/// The environment's models, in its order.
async fn env_models(conn: &mut PgConnection, environment: Uuid) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "select m.name from environment_models em join models m on m.id = em.model_id \
         where em.environment_id = $1 order by em.position",
    )
    .bind(environment)
    .fetch_all(conn)
    .await?)
}

/// The MCP servers and A2A agents the environment lists now: not gone from
/// their source, not quarantined.
async fn listed_entries(conn: &mut PgConnection, environment: Uuid) -> Result<Vec<EntryKey>> {
    Ok(catalogs_in(conn, &[environment])
        .await?
        .remove(&environment)
        .unwrap_or_default()
        .into_iter()
        .filter(|d| !d.removed && !d.quarantined)
        .filter(|d| matches!(d.key.kind, EntryKind::McpServer | EntryKind::A2aAgent))
        .map(|d| d.key)
        .collect())
}

/// The catalog's ID for each entry, `None` for one it doesn't have.
async fn entry_ids(conn: &mut PgConnection, keys: &[&EntryKey]) -> Result<Vec<Option<Uuid>>> {
    let mut ids = Vec::with_capacity(keys.len());
    for key in keys {
        ids.push(
            sqlx::query_scalar(
                "select e.id from catalog_entries e join catalog_sources s on s.id = e.source_id \
                 where e.kind = $1 and s.name = $2 and e.name = $3",
            )
            .bind(key.kind.as_str())
            .bind(key.source.as_str())
            .bind(key.name.as_str())
            .fetch_optional(&mut *conn)
            .await?,
        );
    }
    Ok(ids)
}

/// How many bytes of header the limits make for the servers the environment
/// lists now, with its own tool lists applied. An edit of the environment
/// can grow it: a server added brings its `<target>/*,` to a key that names
/// no servers, and a tool list dropped lets through the tools a key named
/// that it cut before. Environment edits are refused when they would take
/// a live key past the cap ([`over_cap`]).
pub(crate) fn header_size(limits: &KeyLimits, servers: &[EnvServer]) -> usize {
    let reachable: Vec<Reachable<'_>> = servers
        .iter()
        .map(|s| Reachable {
            target: &s.target,
            entry: s.entry_id,
            env_tools: s.tools.as_deref(),
        })
        .collect();
    tools_header(&reach(Some(limits), &reachable)).len()
}

/// An environment where some live key's tools would make a header past the
/// cap, with how many such keys.
pub(crate) struct Over {
    pub environment: String,
    pub keys: usize,
}

/// The environments, among `environments`, where keys that limit servers or
/// tools would make a header past the 64 KiB cap with what each lists now.
/// Revoked keys are left out; suspended and expired ones count, as they can
/// come back. An environment whose names clash lists no servers, and is
/// skipped: nothing is delivered for it.
pub(crate) async fn over_cap(conn: &mut PgConnection, environments: &[Uuid]) -> Result<Vec<Over>> {
    // The environment, its name, the key, its servers and its tool-limited servers.
    type LimitedKey = (Uuid, String, String, Option<Vec<Uuid>>, Option<Vec<Uuid>>);
    let keys: Vec<LimitedKey> = sqlx::query_as(
        "select k.environment_id, e.name, k.id, k.entries, k.tools_limited \
             from env_keys k join environments e on e.id = k.environment_id \
             where k.environment_id = any($1) and k.revoked_at is null \
             and (k.entries is not null or k.tools_limited is not null) \
             order by e.name, k.id",
    )
    .bind(environments)
    .fetch_all(&mut *conn)
    .await?;
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<&str> = keys.iter().map(|k| k.2.as_str()).collect();
    let rows: Vec<(String, Uuid, String)> = sqlx::query_as(
        "select key_id, entry_id, tool from env_key_tools where key_id = any($1) \
         order by key_id, entry_id, tool",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    let mut tools: HashMap<&str, BTreeMap<Uuid, Vec<String>>> = HashMap::new();
    for (key, entry, tool) in &rows {
        tools
            .entry(key.as_str())
            .or_default()
            .entry(*entry)
            .or_default()
            .push(tool.clone());
    }
    let mut env_ids: Vec<Uuid> = keys.iter().map(|k| k.0).collect();
    env_ids.sort();
    env_ids.dedup();
    let servers = env_servers_in(conn, &env_ids).await?;
    let mut over: Vec<Over> = Vec::new();
    for (environment, name, id, entries, limited) in &keys {
        let Some(Ok(listed)) = servers.get(environment).map(|r| r.as_ref()) else {
            continue;
        };
        let mut by_entry = tools.remove(id.as_str()).unwrap_or_default();
        let limits = KeyLimits {
            models: None,
            entries: entries.clone(),
            tools: limited.as_ref().map(|ids| {
                ids.iter()
                    .map(|e| (*e, by_entry.remove(e).unwrap_or_default()))
                    .collect()
            }),
        };
        if header_size(&limits, listed) > MAX_TOOLS_HEADER {
            match over.last_mut() {
                Some(o) if &o.environment == name => o.keys += 1,
                _ => over.push(Over {
                    environment: name.clone(),
                    keys: 1,
                }),
            }
        }
    }
    Ok(over)
}

/// The environments that list the entry, directly or through a toolkit's
/// applied version.
pub(crate) async fn environments_listing(
    conn: &mut PgConnection,
    entry: Uuid,
) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "select environment_id from environment_entries where entry_id = $1 \
         union \
         select ee.environment_id from environment_entries ee \
         join catalog_entries t on t.id = ee.entry_id \
         join catalog_toolkit_members m on m.revision_id = t.applied_revision_id \
         where ee.kind = 'toolkit' and m.entry_id = $1",
    )
    .bind(entry)
    .fetch_all(&mut *conn)
    .await?)
}

/// What an edit of an environment's servers or toolkits that would take a
/// live key's tools past the cap is told: how many keys, and the cap. It is
/// audited too. The edit is refused whole, never cut (D338).
pub(crate) fn refused(over: &[Over]) -> String {
    for o in over {
        tracing::warn!(
            target: "audit",
            action = "key_limits.refused",
            environment = %o.environment,
            keys = o.keys,
            limit = %MAX_TOOLS_HEADER,
            "an edit would take keys' lists of tools past the cap"
        );
    }
    let list: Vec<String> = over
        .iter()
        .map(|o| {
            format!(
                "{} key{} of {}",
                o.keys,
                if o.keys == 1 { "" } else { "s" },
                o.environment
            )
        })
        .collect();
    format!(
        "this would make the list of tools of {} more than the {} KiB a key's tools may \
         take; narrow those keys' tool lists or revoke them first",
        list.join(", "),
        MAX_TOOLS_HEADER / 1024
    )
}

/// Checks the limits against what the environment lists, and what a header
/// for them would weigh. The limits as stored, or every field that is wrong.
pub(crate) async fn resolve(
    conn: &mut PgConnection,
    environment: Uuid,
    environment_name: &EnvName,
    spec: &LimitsSpec,
) -> Result<KeyLimits> {
    let mut errors = Vec::new();

    let mut models: Option<Vec<ModelName>> = None;
    if let Some(wanted) = &spec.models {
        let listed = env_models(conn, environment).await?;
        let mut kept: Vec<ModelName> = Vec::new();
        for (i, model) in wanted.iter().enumerate() {
            if !listed.iter().any(|m| m == model.as_str()) {
                errors.push(FieldError::new(
                    format!("limits.models[{i}]"),
                    format!("{model} is not a model {environment_name} lists"),
                ));
            } else if !kept.contains(model) {
                kept.push(model.clone());
            }
        }
        models = Some(kept);
    }

    let listed = if spec.entries.is_some() || spec.tools.is_some() {
        listed_entries(conn, environment).await?
    } else {
        Vec::new()
    };

    let mut entries: Option<Vec<Uuid>> = None;
    let mut entry_keys: Vec<&EntryKey> = Vec::new();
    if let Some(wanted) = &spec.entries {
        let mut kept = Vec::new();
        for (i, key) in wanted.iter().enumerate() {
            if !listed.contains(key) {
                errors.push(FieldError::new(
                    format!("limits.entries[{i}]"),
                    format!(
                        "{}/{}/{} is not an MCP server or A2A agent {environment_name} lists",
                        key.kind.path_segment(),
                        key.source,
                        key.name
                    ),
                ));
            } else if !entry_keys.contains(&key) {
                entry_keys.push(key);
                kept.push(key);
            }
        }
        let ids = entry_ids(conn, &kept).await?;
        entries = Some(ids.into_iter().flatten().collect());
    }

    let mut tools: BTreeMap<Uuid, BTreeSet<String>> = BTreeMap::new();
    if let Some(wanted) = &spec.tools {
        for (key, names) in wanted {
            let field = format!(
                "limits.tools[{}/{}/{}]",
                key.kind.path_segment(),
                key.source,
                key.name
            );
            if key.kind != EntryKind::McpServer || !listed.contains(key) {
                errors.push(FieldError::new(
                    field,
                    format!(
                        "{}/{}/{} is not an MCP server {environment_name} lists",
                        key.kind.path_segment(),
                        key.source,
                        key.name
                    ),
                ));
                continue;
            }
            if spec.entries.is_some() && !entry_keys.contains(&key) {
                errors.push(FieldError::new(
                    field,
                    "this server is not among the key's entries, so no tool of it could be called",
                ));
                continue;
            }
            let mut ok = true;
            for (j, name) in names.iter().enumerate() {
                if !safe_tool_name(name) {
                    errors.push(FieldError::new(
                        format!("{field}.tools[{j}]"),
                        "must be 1 to 128 letters, digits, `_`, `.` or `-`",
                    ));
                    ok = false;
                }
            }
            if !ok {
                continue;
            }
            let Some(id) = entry_ids(conn, &[key]).await?.pop().flatten() else {
                errors.push(FieldError::new(field, "the catalog has no such server"));
                continue;
            };
            tools.entry(id).or_default().extend(names.iter().cloned());
        }
    }
    check(errors)?;

    let limits = KeyLimits {
        models,
        entries,
        tools: (!tools.is_empty()).then(|| {
            tools
                .into_iter()
                .map(|(id, t)| (id, t.into_iter().collect()))
                .collect()
        }),
    };

    // The most a header for these limits can weigh, with every server of the
    // environment: refuse, never cut (D338).
    if limits.entries.is_some() || limits.tools.is_some() {
        let servers = env_servers_in(conn, &[environment])
            .await?
            .remove(&environment)
            .and_then(|r| r.ok())
            .unwrap_or_default();
        if header_size(&limits, &servers) > MAX_TOOLS_HEADER {
            tracing::warn!(
                target: "audit",
                action = "key_limits.refused",
                environment = %environment_name,
                limit = %MAX_TOOLS_HEADER,
                "a key's limits would make a list of tools past the cap"
            );
            return Err(StoreError::Validation(vec![
                FieldError::new(
                    "limits.tools",
                    format!(
                        "the lists name more than the {} KiB a key's tools may take",
                        MAX_TOOLS_HEADER / 1024
                    ),
                )
                .coded("key_limits"),
            ]));
        }
    }
    Ok(limits)
}

/// Writes the checked limits to the key, which was just made.
pub(crate) async fn write(
    conn: &mut PgConnection,
    key: &EnvKeyId,
    limits: &KeyLimits,
) -> Result<()> {
    if limits.is_unlimited() {
        return Ok(());
    }
    let models: Option<Vec<String>> = limits
        .models
        .as_ref()
        .map(|m| m.iter().map(|m| m.as_str().to_owned()).collect());
    let limited: Option<Vec<Uuid>> = limits.tools.as_ref().map(|t| {
        t.keys()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    });
    sqlx::query("update env_keys set models = $2, entries = $3, tools_limited = $4 where id = $1")
        .bind(key.as_str())
        .bind(&models)
        .bind(&limits.entries)
        .bind(&limited)
        .execute(&mut *conn)
        .await?;
    for (entry, names) in limits.tools.iter().flatten() {
        sqlx::query(
            "insert into env_key_tools (key_id, entry_id, tool) \
             select $1, $2, unnest($3::text[]) on conflict do nothing",
        )
        .bind(key.as_str())
        .bind(entry)
        .bind(names)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Copies one key's limits to another (a rotation's new key).
pub(crate) async fn copy(conn: &mut PgConnection, from: &EnvKeyId, to: &EnvKeyId) -> Result<()> {
    sqlx::query(
        "update env_keys n set models = o.models, entries = o.entries, \
         tools_limited = o.tools_limited from env_keys o where o.id = $1 and n.id = $2",
    )
    .bind(from.as_str())
    .bind(to.as_str())
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "insert into env_key_tools (key_id, entry_id, tool) \
         select $2, entry_id, tool from env_key_tools where key_id = $1",
    )
    .bind(from.as_str())
    .bind(to.as_str())
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The limits' columns, as a key row holds them.
pub(crate) fn from_columns(
    models: Option<Vec<String>>,
    entries: Option<Vec<Uuid>>,
    tools_limited: Option<Vec<Uuid>>,
) -> Result<KeyLimits> {
    let models = models
        .map(|list| {
            list.iter()
                .map(|m| ModelName::parse(m).map_err(|_| bad_column("key model", m)))
                .collect::<Result<Vec<_>>>()
        })
        .transpose()?;
    Ok(KeyLimits {
        models,
        entries,
        tools: tools_limited.map(|ids| ids.into_iter().map(|id| (id, Vec::new())).collect()),
    })
}

/// Fills in the tool lists of the keys that have any.
pub(crate) async fn fill_tools<'a>(
    conn: &mut PgConnection,
    keys: impl Iterator<Item = &'a mut EnvKey>,
) -> Result<()> {
    let mut keys: Vec<&mut EnvKey> = keys.filter(|k| k.limits.tools.is_some()).collect();
    if keys.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = keys.iter().map(|k| k.id.as_str().to_owned()).collect();
    let rows: Vec<(String, Uuid, String)> = sqlx::query_as(
        "select key_id, entry_id, tool from env_key_tools where key_id = any($1) \
         order by key_id, entry_id, tool",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    let at: HashMap<&str, usize> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    for (key, entry, tool) in &rows {
        if let Some(&i) = at.get(key.as_str())
            && let Some(list) = keys[i].limits.tools.as_mut().and_then(|t| t.get_mut(entry))
        {
            list.push(tool.clone());
        }
    }
    Ok(())
}

impl Store {
    /// [`Store::create_key_with`] with limits (D337). The limits are checked
    /// against the environment's models, servers and agents, and the header
    /// they could ever make against the 64 KiB cap.
    pub async fn create_key_limited(
        &self,
        environment: &EnvName,
        owner: Uuid,
        name: &str,
        expires_at: Option<OffsetDateTime>,
        personal_connections: bool,
        limits: &LimitsSpec,
    ) -> Result<(EnvKey, String)> {
        self.create_key_inner(
            environment,
            owner,
            name,
            expires_at,
            personal_connections,
            limits,
        )
        .await
    }

    /// An agent's key with limits: [`Store::create_agent_key`] and
    /// [`Store::create_key_limited`].
    pub async fn create_agent_key_limited(
        &self,
        agent: &AgentName,
        environment: &EnvName,
        creator: Uuid,
        name: &str,
        expires_at: OffsetDateTime,
        limits: &LimitsSpec,
    ) -> Result<(EnvKey, String)> {
        self.create_agent_key_inner(agent, environment, creator, name, expires_at, limits)
            .await
    }

    /// Each key's limits as the API shows them, in order.
    pub async fn limits_views(&self, keys: &[EnvKey]) -> Result<Vec<LimitsView>> {
        let mut conn = self.pool.acquire().await?;
        let mut views = Vec::with_capacity(keys.len());
        // What each environment lists now, read once.
        let mut listed: HashMap<EnvName, Vec<EntryKey>> = HashMap::new();
        for key in keys {
            if key.limits.entries.is_none() && key.limits.tools.is_none() {
                continue;
            }
            if listed.contains_key(&key.environment) {
                continue;
            }
            let id: Option<Uuid> =
                sqlx::query_scalar("select id from environments where name = $1")
                    .bind(key.environment.as_str())
                    .fetch_optional(&mut *conn)
                    .await?;
            let now = match id {
                Some(id) => listed_entries(&mut conn, id).await?,
                None => Vec::new(),
            };
            listed.insert(key.environment.clone(), now);
        }
        // How each entry the keys name is addressed.
        let mut wanted: BTreeSet<Uuid> = BTreeSet::new();
        for key in keys {
            wanted.extend(key.limits.entries.iter().flatten());
            wanted.extend(key.limits.tools.iter().flat_map(|t| t.keys()));
        }
        let wanted: Vec<Uuid> = wanted.into_iter().collect();
        let rows: Vec<(Uuid, String, String, String, Option<OffsetDateTime>)> = sqlx::query_as(
            "select e.id, e.kind, s.name, e.name, e.removed_at from catalog_entries e \
             join catalog_sources s on s.id = e.source_id where e.id = any($1)",
        )
        .bind(&wanted)
        .fetch_all(&mut *conn)
        .await?;
        let mut known: HashMap<Uuid, (EntryKey, bool)> = HashMap::new();
        for (id, kind, source, name, removed_at) in rows {
            let key = EntryKey {
                kind: EntryKind::parse(&kind).ok_or_else(|| bad_column("entry kind", &kind))?,
                source: SourceName::parse(&source).map_err(|_| bad_column("source", &source))?,
                name: EntryName::parse(&name).map_err(|_| bad_column("entry name", &name))?,
            };
            known.insert(id, (key, removed_at.is_some()));
        }
        for key in keys {
            let now = listed.get(&key.environment);
            let shown = |id: &Uuid| -> (String, bool) {
                match known.get(id) {
                    Some((entry, gone)) => (
                        format!(
                            "{}/{}/{}",
                            entry.kind.path_segment(),
                            entry.source,
                            entry.name
                        ),
                        *gone || !now.is_some_and(|l| l.contains(entry)),
                    ),
                    None => (id.to_string(), true),
                }
            };
            views.push(LimitsView {
                models: key
                    .limits
                    .models
                    .as_ref()
                    .map(|m| m.iter().map(|m| m.as_str().to_owned()).collect()),
                entries: key.limits.entries.as_ref().map(|ids| {
                    ids.iter()
                        .map(|id| {
                            let (entry, removed) = shown(id);
                            LimitEntry { entry, removed }
                        })
                        .collect()
                }),
                tools: key.limits.tools.as_ref().map(|tools| {
                    let mut list: Vec<LimitTools> = tools
                        .iter()
                        .map(|(id, names)| {
                            let (entry, removed) = shown(id);
                            let mut names = names.clone();
                            names.sort();
                            LimitTools {
                                entry,
                                tools: names,
                                removed,
                            }
                        })
                        .collect();
                    list.sort_by(|a, b| a.entry.cmp(&b.entry));
                    list
                }),
            });
        }
        Ok(views)
    }
}
