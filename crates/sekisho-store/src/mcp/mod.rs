//! Remote MCP servers: what an environment's endpoint has, and each
//! person's connections to them.
//!
//! Lock order everywhere: the user's row before any connection row.

mod connections;
mod flows;
mod links;
mod names;
mod servers;

pub use connections::{
    ConnectionInfo, ConnectionKey, ConnectionLock, Disconnected, IssuedBy, NewConnection,
    RevocationClient,
};
pub use flows::{ConnectFlow, RemoteServer};
pub use links::{CONNECT_LINK_LIFETIME, ConnectLink};
pub use names::targets;
pub use servers::{
    EnvServer, OAuthServerClient, RegisteredKind, ScopeCap, ServerSignIn, ServerState,
    effective_cap,
};

pub(crate) use connections::{connected_keys_in, forget_entries_of_source, forget_users, prune};
pub(crate) use servers::env_servers_in;
