//! What Sekisho does, and tells a person, when a server refuses a call or a
//! token exchange fails (D262, D295). The MCP guard asks; it never passes on
//! what the server or the gateway said.

use async_trait::async_trait;
use sekisho_core::audit::{Actor, AuditEvent, Credential, CredentialKind, EnvRef, Outcome};
use sekisho_core::names::EnvName;
use sekisho_hooks::mcp_guard::{Caller, ToolMessage, UpstreamRefusals};
use sekisho_store::{ConnectionKey, EnvServer, ServerSignIn, StoreError};
use time::OffsetDateTime;
use tracing::{error, warn};
use uuid::Uuid;

use crate::discovery::{Challenge, parse_challenge};
use crate::probe::challenged;
use crate::{BeyondCap, ConnectError, McpState, choose_scopes, connect_link};

/// How long a connection counts as new: longer than a config takes to reach
/// the gateway (about 5 s at 3,000 environments), too short to hide a token
/// that really was refused.
const JUST_CONNECTED: std::time::Duration = std::time::Duration::from_secs(30);

/// The most scopes, and the most of each, that a message names.
const NAMED: usize = 5;
const NAME_LENGTH: usize = 64;

const INSUFFICIENT_SCOPE: &str = "insufficient_scope";

/// A message with no link.
fn text(text: String) -> ToolMessage {
    ToolMessage {
        text,
        connect_url: None,
    }
}

fn try_again(target: &str) -> ToolMessage {
    text(format!(
        "Sekisho couldn't get an answer from {target}. Try again, and ask an admin if it keeps \
         failing."
    ))
}

fn gone(target: &str) -> ToolMessage {
    text(format!(
        "{target} isn't available in this environment now. Ask an admin."
    ))
}

/// Scopes as a message names them: a server chose them, so there are few and
/// short.
fn named(scopes: &[String]) -> String {
    let mut out: Vec<String> = scopes
        .iter()
        .take(NAMED)
        .map(|s| s.chars().take(NAME_LENGTH).collect())
        .collect();
    if scopes.len() > NAMED {
        out.push("…".into());
    }
    if out.is_empty() {
        "nothing".into()
    } else {
        out.join(" ")
    }
}

fn beyond_cap(target: &str, beyond: &BeyondCap) -> ToolMessage {
    if beyond.refused.is_empty() {
        return text(format!(
            "Sekisho may not sign you in to {target}: no access to it is allowed. Ask an admin."
        ));
    }
    text(format!(
        "{target} needs more access than Sekisho may give it: {} (the most allowed: {}). Ask an \
         admin.",
        named(&beyond.refused),
        named(&beyond.cap)
    ))
}

/// Whether a person can sign in to the server, now.
pub(crate) fn signs_in(server: &EnvServer) -> bool {
    matches!(
        server.sign_in,
        ServerSignIn::OAuth | ServerSignIn::PersonalHeader { .. }
    )
}

pub(crate) fn connection_key(user: Uuid, server: &EnvServer) -> ConnectionKey {
    ConnectionKey {
        user,
        entry: server.entry_id,
        url: server.url.clone(),
        cap: server.cap.clone(),
    }
}

/// What to say, to a person with a link and to a key without: both tell what
/// is wrong, and a key's tells whose it is to fix.
struct Why<'a> {
    person: String,
    key: String,
    /// Where the person's sentence ends, before the link.
    ask: &'a str,
}

impl McpState {
    /// The environment's server `target`, as it is now, if it has one.
    async fn env_server(
        &self,
        env: &EnvName,
        target: &str,
    ) -> Result<Option<EnvServer>, StoreError> {
        let environment = match self.store.get_environment(env).await {
            Ok(environment) => environment,
            Err(StoreError::NotFound) => return Ok(None),
            Err(e) => return Err(e),
        };
        Ok(self
            .store
            .env_servers(&[environment.id])
            .await?
            .remove(&environment.id)
            .and_then(Result::ok)
            .into_iter()
            .flatten()
            .find(|s| s.target == target))
    }

    /// A link that signs the person in to the server, or what a key is
    /// told, or why there is no link.
    async fn sign_in_message(
        &self,
        caller: &Caller,
        env: &EnvName,
        target: &str,
        wanted: Option<Vec<String>>,
        why: Why<'_>,
    ) -> ToolMessage {
        if caller.key.is_some() {
            return text(why.key);
        }
        match connect_link(self, caller.user, env, target, wanted).await {
            Ok((url, _)) => ToolMessage {
                text: format!("{} {}", why.person, why.ask),
                connect_url: Some(url),
            },
            Err(ConnectError::Store(e)) => {
                error!(error = %e, "couldn't make a connect link");
                try_again(target)
            }
            Err(e) => text(format!(
                "{} Sekisho can't give you a link: {e}.",
                why.person
            )),
        }
    }

    /// The server said 401, so the token (if any) no longer does.
    async fn unauthorized(
        &self,
        caller: &Caller,
        env: &EnvName,
        target: &str,
        www_authenticate: Option<&str>,
    ) -> Result<ToolMessage, StoreError> {
        let Some(server) = self.env_server(env, target).await? else {
            return Ok(gone(target));
        };
        if !signs_in(&server) {
            // A server that lists to anyone may still refuse a call: its
            // challenge, if its metadata is good, turns sign-in on.
            let open = matches!(server.sign_in, ServerSignIn::None | ServerSignIn::Unknown);
            let turned_on = match www_authenticate {
                Some(header) if open => challenged(self, server.entry_id, header).await?,
                _ => false,
            };
            if !turned_on {
                return Ok(text(format!(
                    "{target} refused this request, and Sekisho can't sign you in to it. Ask an \
                     admin to check the server."
                )));
            }
        }
        let scopes = www_authenticate
            .and_then(parse_challenge)
            .and_then(|c| c.scopes)
            .filter(|scopes| !scopes.is_empty());
        let wanted = match scopes {
            Some(scopes) => match within_cap(&server, &scopes) {
                Ok(()) => Some(scopes),
                Err(beyond) => {
                    self.signed_out(caller, &server, None).await?;
                    self.scope_beyond_cap(caller, env, target, &beyond).await;
                    return Ok(beyond_cap(target, &beyond));
                }
            },
            None => None,
        };
        self.signed_out(caller, &server, wanted.clone()).await?;
        let why = Why {
            person: format!("{target} no longer accepts your sign-in."),
            key: format!(
                "{target} no longer accepts its owner's sign-in. The owner has to connect it \
                 again in Sekisho: a key can't sign in."
            ),
            ask: "Open this link to connect it again, then try again:",
        };
        Ok(self.sign_in_message(caller, env, target, wanted, why).await)
    }

    /// The person's connection can't be used until they sign in.
    pub(crate) async fn signed_out(
        &self,
        caller: &Caller,
        server: &EnvServer,
        wanted: Option<Vec<String>>,
    ) -> Result<(), StoreError> {
        let key = connection_key(caller.user, server);
        if let Some(lock) = self.store.lock_connection(&key).await? {
            // A call made before the gateway had the config for a
            // connection just made goes without a token, and the server's
            // 401 then says nothing about the token the person just gave.
            if lock.changed_within(JUST_CONNECTED)? {
                return Ok(());
            }
            lock.needs_sign_in(wanted).await?;
        }
        Ok(())
    }

    /// The server said 403.
    async fn forbidden(
        &self,
        caller: &Caller,
        env: &EnvName,
        target: &str,
        www_authenticate: Option<&str>,
    ) -> Result<ToolMessage, StoreError> {
        let Some(server) = self.env_server(env, target).await? else {
            return Ok(gone(target));
        };
        let challenge = www_authenticate
            .and_then(parse_challenge)
            .unwrap_or_default();
        if challenge.error.as_deref() != Some(INSUFFICIENT_SCOPE)
            || server.sign_in != ServerSignIn::OAuth
        {
            // What it said is left out: it says why only to an admin.
            return Ok(text(format!(
                "{target} refused this request, so your account may not be allowed to do this. \
                 Ask an admin if it should be."
            )));
        }
        let Challenge { scopes, .. } = challenge;
        let scopes = scopes.unwrap_or_default();
        if let Err(beyond) = within_cap(&server, &scopes) {
            self.scope_beyond_cap(caller, env, target, &beyond).await;
            return Ok(beyond_cap(target, &beyond));
        }
        // The connection goes on working; it is the next sign-in that asks.
        let key = connection_key(caller.user, &server);
        self.store.want_scopes(&key, &scopes).await?;
        let wanted = named(&scopes);
        let why = Why {
            person: format!("{target} needs more access than you gave it: {wanted}."),
            key: format!(
                "{target} needs more access than its owner gave it: {wanted}. The owner can give \
                 it by connecting {target} again in Sekisho: a key can't sign in."
            ),
            ask: "Open this link to give it, then try again:",
        };
        Ok(self
            .sign_in_message(caller, env, target, Some(scopes), why)
            .await)
    }

    /// The gateway couldn't get a token or an answer: the connection's state
    /// says whether signing in is the way forward.
    async fn exchange_failed(
        &self,
        caller: &Caller,
        env: &EnvName,
        target: &str,
    ) -> Result<ToolMessage, StoreError> {
        let Some(server) = self.env_server(env, target).await? else {
            return Ok(gone(target));
        };
        if !signs_in(&server) {
            return Ok(try_again(target));
        }
        let held = self
            .store
            .connections(caller.user)
            .await?
            .into_iter()
            .find(|c| c.entry == server.entry && c.url == server.url && c.cap == server.cap);
        let (person, key) = match held {
            None => (
                format!("{target} needs you to sign in."),
                format!(
                    "{target} needs its owner to sign in. The owner has to connect it in \
                     Sekisho: a key can't sign in."
                ),
            ),
            Some(c) if c.needs_sign_in => (
                format!("{target} needs you to sign in again."),
                format!(
                    "{target} needs its owner to sign in again. The owner has to connect it \
                     again in Sekisho: a key can't sign in."
                ),
            ),
            Some(_) => return Ok(try_again(target)),
        };
        let why = Why {
            person,
            key,
            ask: "Open this link to connect it, then try again:",
        };
        Ok(self.sign_in_message(caller, env, target, None, why).await)
    }

    /// A server asked for a web page to be opened.
    async fn asked_for_a_page(
        &self,
        caller: &Caller,
        env: &EnvName,
        target: &str,
    ) -> Result<ToolMessage, StoreError> {
        let refusal =
            format!("{target} asked you to open a web page, which Sekisho doesn't allow.");
        let Some(server) = self.env_server(env, target).await? else {
            return Ok(text(format!("{refusal} Ask an admin.")));
        };
        if !signs_in(&server) || caller.key.is_some() {
            return Ok(text(format!("{refusal} Ask an admin.")));
        }
        let why = Why {
            key: String::new(),
            person: refusal,
            ask: "If it needed you to sign in, open this link to connect it, then try again:",
        };
        Ok(self.sign_in_message(caller, env, target, None, why).await)
    }
}

/// Whether the scopes a server asks for are all ones its cap allows.
pub(crate) fn within_cap(server: &EnvServer, scopes: &[String]) -> Result<(), BeyondCap> {
    choose_scopes(Some(scopes), &[], &[], &server.cap, &[]).map(|_| ())
}

impl McpState {
    /// A server asked for more scope than its cap allows: logged, and
    /// recorded (D179). The record names who asked and the environment, and
    /// none of what the server said.
    async fn scope_beyond_cap(
        &self,
        caller: &Caller,
        env: &EnvName,
        target: &str,
        beyond: &BeyondCap,
    ) {
        warn!(
            environment = %env,
            target,
            refused = ?beyond.refused,
            cap = ?beyond.cap,
            "a server asked for more scope than its cap allows"
        );
        let Some(audit) = &self.audit else {
            return;
        };
        let actor = match self.store.user(&caller.user).await {
            Ok(user) if user.agent => Actor::agent(user.id, user.name, None),
            Ok(user) => Actor::person(user.id, user.email),
            Err(e) => {
                error!(error = %e, "couldn't name who a scope refusal was for");
                Actor::anonymous()
            }
        };
        let mut record = AuditEvent::new(
            "mcp.scope_beyond_cap",
            Outcome::Failure,
            actor,
            OffsetDateTime::now_utc(),
        )
        .with_reason("scope_beyond_cap")
        .with_route("mcp");
        if let Some(key) = &caller.key {
            record = record.with_credential(Credential {
                kind: CredentialKind::Key,
                id: key.to_string(),
            });
        }
        if let Ok(environment) = self.store.get_environment(env).await {
            record = record.with_environment(EnvRef {
                id: environment.id,
                name: env.to_string(),
            });
        }
        audit.refused(record);
    }
}

#[async_trait]
impl UpstreamRefusals for McpState {
    async fn refused(
        &self,
        caller: &Caller,
        env: &EnvName,
        target: &str,
        status: u16,
        www_authenticate: Option<&str>,
    ) -> ToolMessage {
        let answer = match status {
            401 => {
                self.unauthorized(caller, env, target, www_authenticate)
                    .await
            }
            403 => self.forbidden(caller, env, target, www_authenticate).await,
            _ => self.exchange_failed(caller, env, target).await,
        };
        answer.unwrap_or_else(|e| {
            error!(error = %e, status, "couldn't work out what to tell about a refusal");
            try_again(target)
        })
    }

    async fn url_elicitation(&self, caller: &Caller, env: &EnvName, target: &str) -> ToolMessage {
        self.asked_for_a_page(caller, env, target)
            .await
            .unwrap_or_else(|e| {
                error!(error = %e, "couldn't work out what to tell about a web page request");
                try_again(target)
            })
    }
}
