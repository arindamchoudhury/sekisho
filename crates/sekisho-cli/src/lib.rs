//! The developer commands of the `sekisho` binary: signing in, tokens and,
//! from later tasks, delivery. The binary itself stays in `sekisho-server`.

pub mod act_as;
pub mod adapters;
pub mod commands;
pub mod config;
pub mod credentials;
pub mod endpoint_token;
pub mod install;
pub mod login;
pub mod mcp_bridge;
pub mod mcp_sign_in;
pub mod output;
pub mod run;
pub mod server;
pub mod token;
