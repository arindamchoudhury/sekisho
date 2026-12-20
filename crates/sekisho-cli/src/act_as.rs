//! Acting as an agent (D342): `sekisho token --as <agent>` and
//! `sekisho run --as <agent>`.
//!
//! The person's session token is exchanged at Sekisho (RFC 8693, with
//! `agent` and `environment`) for a delegated token that works for one agent
//! in one environment for up to an hour, never past the session. Sekisho
//! gives it only to a person who holds Run on the agent. The agent's rules
//! apply to what it does, never the person's wider ones.
//!
//! Nothing is stored: `token --as` prints one, `run --as` keeps it in the
//! proxy's memory and asks for a new one a few minutes before it ends. The
//! token's value is never shown by `Debug` and never printed by `run`.

use std::fmt;
use std::sync::Arc;

use sekisho_core::delegated_token;
use sekisho_core::names::{AgentName, EnvName};
use serde::Deserialize;
use time::OffsetDateTime;
use tokio::sync::Mutex;

use crate::login::CLIENT_ID;
use crate::output::{CliError, Exit};
use crate::run::TokenFn;
use crate::server::Server;
use crate::token::REUSE_MARGIN;

const GRANT: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
const ACCESS_TOKEN: &str = "urn:ietf:params:oauth:token-type:access_token";

/// A token for one agent in one environment.
#[derive(Clone)]
pub struct Delegated {
    value: String,
    pub expires_at: OffsetDateTime,
}

impl Delegated {
    /// What goes after `Bearer `.
    pub fn secret(&self) -> &str {
        &self.value
    }
}

impl fmt::Debug for Delegated {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Delegated")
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

/// The agent and environment as the server reads them.
pub fn names(agent: &str, env: &str) -> Result<(String, String), CliError> {
    let agent = AgentName::parse(agent)
        .map_err(|e| CliError::usage(format!("{agent:?} isn't an agent name: {e}")))?;
    let env = EnvName::parse(env)
        .map_err(|e| CliError::usage(format!("{env:?} isn't an environment name: {e}")))?;
    Ok((agent.to_string(), env.to_string()))
}

/// Exchanges the person's session `access` token for a delegated one.
pub async fn exchange(
    server: &Server,
    access: &str,
    agent: &str,
    env: &str,
) -> Result<Delegated, CliError> {
    if delegated_token::is_delegated(access) {
        return Err(CliError::usage(
            "this token is already for an agent: acting as an agent needs your own sign-in",
        ));
    }
    let asked_at = OffsetDateTime::now_utc();
    let answer = server
        .post_form::<Exchanged>(
            "/oauth/token",
            &[
                ("grant_type", GRANT),
                ("client_id", CLIENT_ID),
                ("subject_token", access),
                ("subject_token_type", ACCESS_TOKEN),
                ("agent", agent),
                ("environment", env),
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
        // One answer for every refusal, so it tells nothing about which
        // agents exist: Sekisho's own words.
        Err(e) if e.code() == Some("invalid_target") => {
            return Err(CliError::new(Exit::Refused, e.to_string()));
        }
        Err(e) => return Err(e.into()),
    };
    if answer.issued_token_type != ACCESS_TOKEN || answer.expires_in <= 0 {
        return Err(CliError::error(
            "Sekisho's exchange answered with a token the CLI doesn't know",
        ));
    }
    Ok(Delegated {
        value: answer.access_token,
        expires_at: asked_at + time::Duration::seconds(answer.expires_in),
    })
}

/// A [`TokenFn`] that gives the delegated token for `agent` in `env`, from
/// memory until `REUSE_MARGIN` before it ends, then from a new exchange of
/// whatever session token `sessions` gives. A refusal stays the tool's 401
/// or 403 with Sekisho's words, as for any token the run can't get.
pub fn token_fn(server: Server, sessions: TokenFn, agent: String, env: String) -> TokenFn {
    let held: Arc<Mutex<Option<Delegated>>> = Arc::new(Mutex::new(None));
    Arc::new(move || {
        let (server, sessions, agent, env, held) = (
            server.clone(),
            Arc::clone(&sessions),
            agent.clone(),
            env.clone(),
            Arc::clone(&held),
        );
        Box::pin(async move {
            let mut held = held.lock().await;
            if let Some(d) = held.as_ref()
                && d.expires_at - REUSE_MARGIN > OffsetDateTime::now_utc()
            {
                return Ok(d.secret().to_owned());
            }
            let access = sessions().await?;
            let fresh = exchange(&server, &access, &agent, &env).await?;
            let secret = fresh.secret().to_owned();
            *held = Some(fresh);
            Ok(secret)
        })
    })
}
