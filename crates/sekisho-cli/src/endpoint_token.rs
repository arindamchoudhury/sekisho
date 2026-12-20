//! The token `sekisho mcp` sends to an environment's MCP endpoint (D281).
//!
//! The endpoint takes only tokens issued for it, and environment keys. So an
//! environment key (`SEKISHO_KEY`) is sent as it is, and the CLI's own access
//! token (from the store, or from `sekisho run`'s proxy) is exchanged at
//! Sekisho (RFC 8693, with the endpoint as `resource`) for one that works on
//! that endpoint alone, in the same session, and expires no later. Nothing
//! is stored: the bridge keeps it in memory.

use std::fmt;
use std::path::Path;

use sekisho_core::delegated_token;
use serde::Deserialize;
use time::OffsetDateTime;

use crate::config::ServerUrl;
use crate::credentials::{Credential, Store};
use crate::login::CLIENT_ID;
use crate::output::CliError;
use crate::server::Server;
use crate::token::{self, Sources};

const GRANT: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
const ACCESS_TOKEN: &str = "urn:ietf:params:oauth:token-type:access_token";

/// A token for one MCP endpoint. Its value is never shown by `Debug`.
#[derive(Clone)]
pub struct EndpointToken {
    value: String,
    /// When it stops working; `None` for an environment key.
    pub expires_at: Option<OffsetDateTime>,
}

impl EndpointToken {
    pub fn new(value: String, expires_at: Option<OffsetDateTime>) -> Self {
        Self { value, expires_at }
    }

    /// What goes after `Bearer `.
    pub fn secret(&self) -> &str {
        &self.value
    }
}

impl fmt::Debug for EndpointToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EndpointToken")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct Exchanged {
    access_token: String,
    issued_token_type: String,
    expires_in: i64,
}

/// `SEKISHO_KEY` as it is; else the current CLI token, exchanged.
pub async fn for_endpoint(
    server: &Server,
    store: &dyn Store,
    sources: &Sources,
    lock: &Path,
    endpoint: &ServerUrl,
) -> Result<EndpointToken, CliError> {
    let access = match token::current(server, store, sources, lock).await? {
        Credential::Key(key) => return Ok(EndpointToken::new(key, None)),
        // Inside `sekisho run --as` the proxy holds a delegated token. The
        // endpoint takes it as it is, for the agent it is for (D342).
        Credential::Session(access) if delegated_token::is_delegated(&access) => {
            let ends = delegated_token::unverified_expiry(&access)
                .and_then(|exp| OffsetDateTime::from_unix_timestamp(exp).ok());
            return Ok(EndpointToken::new(access, ends));
        }
        Credential::Session(access) => access,
    };
    let asked_at = OffsetDateTime::now_utc();
    let answer = server
        .post_form::<Exchanged>(
            "/oauth/token",
            &[
                ("grant_type", GRANT),
                ("client_id", CLIENT_ID),
                ("subject_token", &access),
                ("subject_token_type", ACCESS_TOKEN),
                ("resource", endpoint.key()),
            ],
        )
        .await;
    let answer = match answer {
        Ok(answer) => answer,
        // RFC 8693: a subject token Sekisho won't take is `invalid_request`.
        Err(e) if matches!(e.code(), Some("invalid_request" | "invalid_grant")) => {
            return Err(CliError::not_signed_in(
                "your Sekisho session has ended (signed out, expired or revoked)",
            ));
        }
        Err(e) if e.code() == Some("invalid_target") => {
            return Err(CliError::error(
                "Sekisho won't give a token for this environment's MCP endpoint: \
                 you may no longer be allowed to use it",
            ));
        }
        Err(e) => return Err(e.into()),
    };
    if answer.issued_token_type != ACCESS_TOKEN {
        return Err(CliError::error(
            "Sekisho's exchange answered with a token the CLI doesn't know",
        ));
    }
    Ok(EndpointToken::new(
        answer.access_token,
        Some(asked_at + time::Duration::seconds(answer.expires_in)),
    ))
}
