//! Who may Run, Call and Manage an agent (D335).

use std::collections::BTreeSet;

use time::Duration;
use uuid::Uuid;

use crate::access::{Access, can_use, is_admin};

/// The longest an agent's key lives, from the day it is made (D336).
pub const AGENT_KEY_MAX_LIFE: Duration = Duration::days(90);

/// How long a key rotated away from still works, at most (D336).
pub const ROTATION_OVERLAP: Duration = Duration::hours(24);

/// What a person may do with an agent: Run it (use it, with keys of their
/// own making), Call it (reach it through its A2A address) or Manage it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AgentLevel {
    Run,
    Call,
    Manage,
}

impl AgentLevel {
    pub const ALL: [AgentLevel; 3] = [AgentLevel::Run, AgentLevel::Call, AgentLevel::Manage];

    /// As stored and as the API spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            AgentLevel::Run => "run",
            AgentLevel::Call => "call",
            AgentLevel::Manage => "manage",
        }
    }

    /// Exactly `run`, `call` or `manage`.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.as_str() == s)
    }
}

/// Who a grant is to.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Subject {
    /// One person.
    User(Uuid),
    /// Everyone in a Sekisho group, or in an identity provider's group named
    /// `<connector>/<group>` ([`crate::access::idp_group`]).
    Group(String),
}

/// One row of an agent's access: `subject` holds `level`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccessGrant {
    pub level: AgentLevel,
    pub subject: Subject,
}

/// The levels `person` holds on an agent with these grants.
///
/// Nobody who is disabled, or whom the identity provider refused, holds
/// anything, an admin included. An admin otherwise holds all three. Anyone
/// else holds the levels granted to them, or to a group they are in.
///
/// For people only: an agent principal holds no access to agents (D334), and
/// the caller must not ask for one.
pub fn held(
    grants: &[AccessGrant],
    person: Uuid,
    access: &Access,
    admin: bool,
) -> BTreeSet<AgentLevel> {
    // Disabled and refused people hold nothing, whatever else is true of
    // them: `can_use` refuses them the same way.
    if access.disabled || access.idp_refused {
        return BTreeSet::new();
    }
    if admin {
        return AgentLevel::ALL.into_iter().collect();
    }
    grants
        .iter()
        .filter(|g| match &g.subject {
            Subject::User(user) => *user == person,
            Subject::Group(group) => access.groups.contains(group),
        })
        .map(|g| g.level)
        .collect()
}

/// Whether the person who made an agent's key may still have it work
/// (D336): they are a person (an agent never makes keys, whatever it holds),
/// may use the key's environment, and hold Run on the agent, an admin
/// (marked, or in one of `admin_groups`) included. The hooks, the server's
/// machine routes and the key list all judge this one way.
///
/// `grants` are the agent's; `access` and `admin_marked` the creator's.
pub fn creator_keeps_key(
    grants: &[AccessGrant],
    creator: Uuid,
    creator_is_agent: bool,
    access: &Access,
    admin_marked: bool,
    admin_groups: &[String],
    environment_groups: &[String],
) -> bool {
    !creator_is_agent
        && can_use(access, environment_groups)
        && held(
            grants,
            creator,
            access,
            is_admin(admin_marked, access, admin_groups),
        )
        .contains(&AgentLevel::Run)
}
