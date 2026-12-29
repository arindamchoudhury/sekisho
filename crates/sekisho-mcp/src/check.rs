//! Checking connections (D289) and keeping the `instructions` of servers
//! whose entries say `instructions: keep` (D296, D297, D302).
//!
//! Sekisho asks a server itself, so it learns that a token stopped working
//! before the person's next call fails, instead of from that call. The
//! check runs in the background when a client starts a session with
//! Sekisho's own server or lists its tools; it never delays the answer.
//! The answer the person gets is the same either way, and the next session
//! shows what the check found: a server that no longer accepts the token
//! isn't listed, and the `connect` tool names it.
//!
//! Several replicas see the same requests. Each check is claimed by one of
//! them, in the same statement that records it ([`EVERY`]).

use std::time::Duration;

use http::header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue};
use sekisho_catalog::unicode;
use sekisho_core::names::EnvName;
use sekisho_core::secret::Secret;
use sekisho_hooks::mcp_guard::Caller;
use sekisho_outbound::is_own_address;
use sekisho_store::{EnvServer, ServerSignIn, StoreError};
use time::OffsetDateTime;
use tracing::{debug, warn};
use url::Url;

use crate::discovery::parse_challenge;
use crate::probe::{Asked, ask_with};
use crate::refusals::{connection_key, within_cap};
use crate::{McpState, Upstream, upstream_token};

/// A connection is checked, and a server's `instructions` read, at most this
/// often.
pub const EVERY: Duration = Duration::from_secs(10 * 60);

/// How long Sekisho waits for a server's answers to one check. A server
/// that is slow is not one that refused the token, so nothing changes.
pub const ASKS_FOR: Duration = Duration::from_secs(10);

/// The most `instructions` Sekisho keeps, in UTF-16 units (D302).
pub const INSTRUCTIONS_LIMIT: usize = 4096;

const INSUFFICIENT_SCOPE: &str = "insufficient_scope";

/// Called when Sekisho's server gets `initialize`, `server/discover` or
/// `tools/list`. Returns at once; the checks run in the background.
///
/// `personal` says whether the caller may use the person's own accounts: a
/// session does, a key does only with `personal_connections` (D272). Without
/// it, only servers that need no sign-in are read.
pub fn check_connections(s: &McpState, caller: &Caller, env: &EnvName, personal: bool) {
    let (s, caller, env) = (s.clone(), caller.clone(), env.clone());
    tokio::spawn(async move {
        if let Err(error) = check_now(&s, &caller, &env, personal).await {
            warn!(%error, "checking connections failed");
        }
    });
}

/// The checks [`check_connections`] starts, run to their end: for a test, or
/// a caller that wants to wait.
pub async fn check_now(
    s: &McpState,
    caller: &Caller,
    env: &EnvName,
    personal: bool,
) -> Result<(), StoreError> {
    let environment = s.store.get_environment(env).await?;
    let servers = s
        .store
        .env_servers(&[environment.id])
        .await?
        .remove(&environment.id)
        .and_then(Result::ok)
        .unwrap_or_default();
    let mut checks = tokio::task::JoinSet::new();
    for server in servers {
        let wanted = match server.sign_in {
            ServerSignIn::None => server.keep_instructions,
            ServerSignIn::OAuth | ServerSignIn::PersonalHeader { .. } => personal,
            ServerSignIn::Unknown | ServerSignIn::Unsupported(_) => false,
        };
        if !wanted {
            continue;
        }
        let (s, caller) = (s.clone(), caller.clone());
        checks.spawn(async move {
            if let Err(error) = check_one(&s, &caller, &server).await {
                warn!(%error, server = %server.target, "checking a connection failed");
            }
        });
    }
    while checks.join_next().await.is_some() {}
    Ok(())
}

/// What a server said, kept only when it is short and holds no hidden
/// characters: the text goes to the model, so it is treated as input.
pub fn acceptable(target: &str, text: &str) -> String {
    if text.encode_utf16().count() > INSTRUCTIONS_LIMIT {
        warn!(
            server = target,
            "a server's instructions are over the limit; none are kept"
        );
        return String::new();
    }
    // Instructions are always in the model's context, so the strict check
    // that refuses zero-width characters anywhere applies, as to a skill's.
    if !unicode::scan(text).critical.is_empty() || unicode::invisible(text).is_some() {
        warn!(
            server = target,
            "a server's instructions hold hidden characters; none are kept"
        );
        return String::new();
    }
    text.to_owned()
}

/// The headers a call to the server carries: the entry's fixed ones, and the
/// person's credential when there is one.
fn headers(server: &EnvServer, token: Option<&Secret>) -> Option<HeaderMap> {
    let mut headers = HeaderMap::new();
    for (name, value) in &server.fixed_headers {
        headers.insert(
            HeaderName::from_bytes(name.as_bytes()).ok()?,
            HeaderValue::from_str(value).ok()?,
        );
    }
    if let Some(token) = token {
        let (name, value) = match &server.sign_in {
            ServerSignIn::OAuth => (AUTHORIZATION, format!("Bearer {}", token.expose())),
            ServerSignIn::PersonalHeader { name, prefix } => (
                HeaderName::from_bytes(name.as_bytes()).ok()?,
                format!(
                    "{}{}",
                    prefix.as_deref().unwrap_or_default(),
                    token.expose()
                ),
            ),
            _ => return None,
        };
        let mut value = HeaderValue::from_str(&value).ok()?;
        value.set_sensitive(true);
        headers.insert(name, value);
    }
    Some(headers)
}

/// Whether Sekisho may connect to the address of `url`: not Sekisho's own,
/// and a private one only where the source allows it. Nothing is sent
/// before this holds.
pub(crate) async fn may_connect(s: &McpState, url: &Url, allow_private: bool) -> bool {
    let (Some(host), Some(port)) = (url.host(), url.port_or_known_default()) else {
        return false;
    };
    match sekisho_store::address::resolve_checked(&host.to_owned(), port, allow_private).await {
        Ok(found) => {
            let addresses: Vec<_> = found.iter().map(|a| a.ip()).collect();
            !is_own_address(url, &addresses, &s.own)
        }
        Err(_) => false,
    }
}

async fn check_one(s: &McpState, caller: &Caller, server: &EnvServer) -> Result<(), StoreError> {
    let now = OffsetDateTime::now_utc();
    let Some(remote) = s.store.remote_server(server.entry_id).await? else {
        return Ok(());
    };
    let Ok(url) = Url::parse(&server.url) else {
        return Ok(());
    };
    if server.sign_in == ServerSignIn::None {
        // A server that needs no sign-in is read once for everyone.
        if !s
            .store
            .claim_instructions_read(server.entry_id, &server.url, now, EVERY)
            .await?
        {
            return Ok(());
        }
        let Some(headers) = headers(server, None) else {
            return Ok(());
        };
        if !may_connect(s, &url, remote.allow_private).await {
            return Ok(());
        }
        let asked =
            tokio::time::timeout(s.asks_for, ask_with(s, &url, remote.allow_private, headers));
        if let Ok((Asked::Open, text)) = asked.await {
            let text = acceptable(&server.target, &text.unwrap_or_default());
            s.store
                .save_instructions(None, server.entry_id, &server.url, &text, now)
                .await?;
        }
        return Ok(());
    }

    let key = connection_key(caller.user, server);
    if !s.store.claim_connection_check(&key, now, EVERY).await? {
        return Ok(());
    }
    let token = match upstream_token(s, &key).await {
        Upstream::Token(token) => token,
        Upstream::NotConnected | Upstream::NeedsSignIn | Upstream::Unavailable => return Ok(()),
    };
    let Some(headers) = headers(server, Some(&token)) else {
        return Ok(());
    };
    if !may_connect(s, &url, remote.allow_private).await {
        debug!(server = %server.target, "a connection isn't checked at an address it may not use");
        return Ok(());
    }
    let asked = tokio::time::timeout(s.asks_for, ask_with(s, &url, remote.allow_private, headers));
    let Ok((asked, text)) = asked.await else {
        return Ok(());
    };
    match asked {
        Asked::Refused(_) => {
            s.signed_out(caller, server, None).await?;
        }
        Asked::Forbidden(www_authenticate) => {
            let challenge = www_authenticate
                .as_deref()
                .and_then(parse_challenge)
                .unwrap_or_default();
            if challenge.error.as_deref() == Some(INSUFFICIENT_SCOPE)
                && server.sign_in == ServerSignIn::OAuth
                && let Some(scopes) = challenge.scopes
                && within_cap(server, &scopes).is_ok()
            {
                s.store.want_scopes(&key, &scopes).await?;
            }
        }
        Asked::Open => {
            if server.keep_instructions {
                let text = acceptable(&server.target, &text.unwrap_or_default());
                s.store
                    .save_instructions(Some(caller.user), server.entry_id, &server.url, &text, now)
                    .await?;
            }
        }
        Asked::Unclear => {}
    }
    Ok(())
}
