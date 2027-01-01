//! agentgateway's hooks, served by Sekisho: key, session and environment
//! checks (`extAuthz`), spend charging (rate limit) and stream guarding
//! (`ext_proc`). All of them read from the [`cache::AuthCache`].

pub mod a2a;
pub mod a2a_guard;
pub mod authz;
pub mod cache;
pub mod calls;
pub mod context;
pub mod credential;
pub mod drain;
pub mod elicitation;
pub mod extproc;
pub mod fields;
pub mod instructions;
pub mod key_uses;
pub mod mcp_guard;
pub mod ratelimit;
pub mod session_binding;
pub mod tally;
pub mod tokens;
