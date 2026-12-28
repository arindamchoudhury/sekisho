//! The `sekisho` server: the API for people and admins, sign-in, gateway
//! config publishing, agentgateway's hooks and catalog syncs (served by
//! `sekisho serve`).

pub mod alerts;
mod api;
pub mod app;
pub mod auth;
pub mod catalog;
pub mod config;
pub mod log;

pub use api::ApiError;
#[doc(hidden)]
pub use api::audited;
