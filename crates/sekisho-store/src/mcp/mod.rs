//! Remote MCP servers: what an environment's endpoint has, and each
//! person's connections to them.
//!
//! Lock order everywhere: the user's row before any connection row.

mod agents;
mod connections;
mod flows;
mod instructions;
mod links;
mod names;
mod quarantine;
mod servers;

pub use agents::{
    A2A_ID_LIFETIME, AgentCredential, Conversation, EnvAgent, IdsAdmitted, check_credential_header,
    check_credential_value,
};
pub use connections::{
    ConnectionInfo, ConnectionKey, ConnectionLock, Disconnected, IssuedBy, NewConnection,
    RevocationClient,
};
pub use flows::{ConnectFlow, RemoteServer};
pub use links::{CONNECT_LINK_LIFETIME, ConnectLink};
pub use names::{named, targets};
pub use quarantine::QuarantinedTargets;
pub use servers::{
    EnvServer, OAuthServerClient, RegisteredKind, ScopeCap, ServerSignIn, ServerState,
    effective_cap,
};

pub(crate) use agents::agents_in;
pub(crate) use connections::{connected_keys_in, forget_entries_of_source, forget_users, prune};
pub(crate) use quarantine::quarantined_in;
pub(crate) use servers::{env_servers_in, probe_candidates};
