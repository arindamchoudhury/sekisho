//! What an environment key may reach beyond what its environment lists
//! (D337, D338): models, MCP servers and A2A agents, and the tools of an MCP
//! server. A limit only narrows: it never reaches what the environment
//! doesn't list.
//!
//! "No limit" and "nothing" are different: `None` is no limit, an empty list
//! reaches nothing. Every function here fails closed.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use uuid::Uuid;

use crate::names::ModelName;

/// The header the hook sends the gateway with what a caller's tools are
/// (`,*,`, or `,<target>/*,<target>/<tool>,…,`, or `,,`), which the inner MCP
/// route's `require` rule reads.
pub const TOOLS_HEADER: &str = "x-sekisho-mcp-tools";

/// The most the header may hold. A longer answer is refused, never cut: a
/// list that lost its end would narrow, or with a bug widen, silently.
pub const MAX_TOOLS_HEADER: usize = 64 * 1024;

/// Whether `name` may be written in a key's tool list and in the header: the
/// MCP specification's safe set, which holds neither `,` nor `/`.
pub fn safe_tool_name(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// What a key is limited to, as stored. `None` is no limit; `Some` of an
/// empty list is nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyLimits {
    /// The models the key may use, by name.
    pub models: Option<Vec<ModelName>>,
    /// The MCP servers and A2A agents the key may reach, by catalog entry ID.
    pub entries: Option<Vec<Uuid>>,
    /// Per MCP server entry, the tools the key may call (the server's own
    /// names). An entry that isn't a key here has no tool limit; one with an
    /// empty list reaches no tools.
    pub tools: Option<HashMap<Uuid, Vec<String>>>,
}

impl KeyLimits {
    /// No limit of any kind.
    pub fn is_unlimited(&self) -> bool {
        self.models.is_none() && self.entries.is_none() && self.tools.is_none()
    }

    /// Whether the key may use the model (not whether the environment lists
    /// it).
    pub fn allows_model(&self, model: &str) -> bool {
        self.models
            .as_ref()
            .is_none_or(|models| models.iter().any(|m| m.as_str() == model))
    }

    /// Whether the key may reach the entry (not whether the environment
    /// lists it).
    pub fn allows_entry(&self, entry: Uuid) -> bool {
        self.entries
            .as_ref()
            .is_none_or(|entries| entries.contains(&entry))
    }
}

/// The tools of one server a caller may call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tools {
    /// Whatever the environment lets through: every tool, and the server's
    /// prompts, resources and tasks.
    All,
    /// These tools only.
    Only(BTreeSet<String>),
}

/// What a caller reaches on the MCP endpoint, by server name on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reach {
    /// A session, or a key with no server or tool limit: the header is
    /// `,*,`.
    pub unlimited: bool,
    pub servers: BTreeMap<String, Tools>,
}

/// One server the caller could use now, before the key's limits.
#[derive(Clone, Copy, Debug)]
pub struct Reachable<'a> {
    /// Its name on the endpoint.
    pub target: &'a str,
    pub entry: Uuid,
    /// The environment's tool allow-list for it; `None` is every tool.
    pub env_tools: Option<&'a [String]>,
}

/// One server an agent could use now: the same, with the tools its default
/// and its approved, fresh grants give it there (D339, D340).
#[derive(Clone, Copy, Debug)]
pub struct AgentReachable<'a> {
    pub server: Reachable<'a>,
    /// `None` is none.
    pub tools: Option<&'a BTreeSet<String>>,
}

/// What a caller reaches: `limits` is `None` for a session, which is never
/// narrowed. A server whose effective tools come to none is left out.
pub fn reach(limits: Option<&KeyLimits>, servers: &[Reachable<'_>]) -> Reach {
    // A key limited in neither servers nor tools reaches what the
    // environment lists (its models are limited elsewhere).
    let Some(limits) = limits.filter(|l| l.entries.is_some() || l.tools.is_some()) else {
        return Reach {
            unlimited: true,
            servers: BTreeMap::new(),
        };
    };
    let mut reached = BTreeMap::new();
    for server in servers {
        if !limits.allows_entry(server.entry) {
            continue;
        }
        let tools = match limits.tools.as_ref().and_then(|t| t.get(&server.entry)) {
            // No tool list for this server: whatever the environment lets
            // through, which the gateway's own allow rules narrow.
            None => Tools::All,
            Some(wanted) => {
                let allowed: BTreeSet<String> = wanted
                    .iter()
                    // A name the header can't carry can only narrow.
                    .filter(|tool| safe_tool_name(tool))
                    .filter(|tool| {
                        server
                            .env_tools
                            .is_none_or(|env| env.iter().any(|e| e == *tool))
                    })
                    .cloned()
                    .collect();
                if allowed.is_empty() {
                    // Nothing in common: the server is not reached, never
                    // "all of it".
                    continue;
                }
                Tools::Only(allowed)
            }
        };
        reached.insert(server.target.to_owned(), tools);
    }
    Reach {
        unlimited: false,
        servers: reached,
    }
}

/// What an agent reaches (D339): never unlimited. On each server only the
/// tools in its own set, which the environment's allow-list and the key's
/// limits only narrow, and none when it has no set.
pub fn agent_reach(limits: Option<&KeyLimits>, servers: &[AgentReachable<'_>]) -> Reach {
    let mut reached = BTreeMap::new();
    for agent in servers {
        let server = &agent.server;
        if limits.is_some_and(|l| !l.allows_entry(server.entry)) {
            continue;
        }
        let wanted = limits
            .and_then(|l| l.tools.as_ref())
            .and_then(|t| t.get(&server.entry));
        let allowed: BTreeSet<String> = agent
            .tools
            .into_iter()
            .flatten()
            .filter(|tool| safe_tool_name(tool))
            .filter(|tool| {
                server
                    .env_tools
                    .is_none_or(|env| env.iter().any(|e| e == *tool))
            })
            .filter(|tool| wanted.is_none_or(|w| w.iter().any(|x| x == *tool)))
            .cloned()
            .collect();
        if !allowed.is_empty() {
            reached.insert(server.target.to_owned(), Tools::Only(allowed));
        }
    }
    Reach {
        unlimited: false,
        servers: reached,
    }
}

/// The header for `reach`. A name that isn't [`safe_tool_name`] is left out,
/// which can only narrow.
pub fn tools_header(reach: &Reach) -> String {
    if reach.unlimited {
        return ",*,".to_owned();
    }
    let mut header = String::from(",");
    for (target, tools) in &reach.servers {
        match tools {
            Tools::All => {
                header.push_str(target);
                header.push_str("/*,");
            }
            Tools::Only(names) => {
                for name in names.iter().filter(|n| safe_tool_name(n)) {
                    header.push_str(target);
                    header.push('/');
                    header.push_str(name);
                    header.push(',');
                }
            }
        }
    }
    if header == "," {
        header.push(',');
    }
    header
}
