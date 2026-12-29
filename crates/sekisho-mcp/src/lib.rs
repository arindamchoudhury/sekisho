//! Sekisho at remote MCP servers: finding how they sign people in, the
//! connections people make, and keeping them usable.

pub mod check;
pub mod clients;
mod connections;
pub mod discovery;
mod exchange;
pub mod flow;
mod http_client;
pub mod probe;
mod refusals;
pub mod scopes;
pub mod services;
pub mod tools;

use std::sync::Arc;
use std::time::Duration;

use sekisho_core::access::can_use;
use sekisho_core::audit::{AuditContext, Outcome, Target, URL_MAX, cut, listed};
use sekisho_core::names::EnvName;
use sekisho_core::secret_box::SecretBox;
use sekisho_outbound::{Outbound, OwnAddresses};
use sekisho_store::audit::AuditWriter;
use sekisho_store::{ConnectionInfo, EntryKey, EnvServer, ServerSignIn, Store, StoreError};
use serde_json::json;
use time::OffsetDateTime;
use url::Url;
use uuid::Uuid;

pub use connections::{Upstream, disconnect, revoke_retired, upstream_token};
pub use scopes::{BeyondCap, choose_scopes};

/// What everything here shares.
#[derive(Clone)]
pub struct McpState {
    pub store: Store,
    pub secret_box: SecretBox,
    pub outbound: Outbound,
    /// `SEKISHO_PUBLIC_URL`.
    pub public_url: Url,
    /// Where Sekisho itself answers: no server may be there.
    pub own: Arc<OwnAddresses>,
    /// How long a refresh of a connection may take; shorter in tests.
    pub refresh_timeout: Duration,
    /// How long a server has to answer one check; shorter in tests.
    pub asks_for: Duration,
    /// Where refusals and failed probes are recorded; nothing is without it.
    audit: Option<AuditWriter>,
    /// One dynamic registration at a time on this replica.
    registering: Arc<tokio::sync::Mutex<()>>,
}

impl McpState {
    pub fn new(
        store: Store,
        secret_box: SecretBox,
        outbound: Outbound,
        public_url: Url,
        own: Arc<OwnAddresses>,
    ) -> Self {
        Self {
            store,
            secret_box,
            outbound,
            public_url,
            own,
            refresh_timeout: connections::REFRESH_TIMEOUT,
            asks_for: check::ASKS_FOR,
            registering: Arc::default(),
            audit: None,
        }
    }

    /// The same, recording what it refuses (D359) and probes that fail.
    pub fn with_audit(mut self, audit: AuditWriter) -> Self {
        self.audit = Some(audit);
        self
    }

    /// The public URL of one of Sekisho's paths.
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.public_url.as_str().trim_end_matches('/'))
    }

    /// An environment's server for this entry, as it is now.
    pub async fn server_of(&self, env: Uuid, entry: Uuid) -> Result<EnvServer, ConnectError> {
        self.store
            .env_servers(&[env])
            .await?
            .remove(&env)
            .and_then(Result::ok)
            .into_iter()
            .flatten()
            .find(|s| s.entry_id == entry)
            .ok_or(ConnectError::NoSuchServer)
    }

    /// Records why a connection wasn't made (`account.connect_refused`).
    /// Sekisho's own failure is no refusal, and leaves no record.
    pub async fn connect_failed(&self, why: &ConnectError, about: About<'_>, ctx: &AuditContext) {
        let refused: &[String] = match why {
            ConnectError::BeyondCap(beyond) => &beyond.refused,
            _ => &[],
        };
        if let Some(reason) = why.reason() {
            self.record_refusal(reason, refused, about, ctx).await;
        }
    }

    /// Someone else opened the person's link.
    pub async fn wrong_person(&self, about: About<'_>, ctx: &AuditContext) {
        self.record_refusal("wrong_person", &[], about, ctx).await;
    }

    async fn record_refusal(
        &self,
        reason: &'static str,
        scopes: &[String],
        about: About<'_>,
        ctx: &AuditContext,
    ) {
        let Some(audit) = &self.audit else { return };
        let mut details = json!({});
        if let Some((server, url)) = about.server {
            details["server"] = format!("{}@{}", server.name, server.source).into();
            details["url"] = cut(url, URL_MAX).into();
        }
        if !scopes.is_empty() {
            details["scopes"] = listed(scopes);
        }
        let now = OffsetDateTime::now_utc();
        let mut event = ctx
            .event("account.connect_refused", Outcome::Failure, now)
            .with_reason(reason)
            .with_route("oauth")
            .with_details(details);
        if let Some(person) = about.person {
            // They are known whether or not their name can be read.
            let user = self.store.user(&person).await.ok();
            event = event.with_target(Target {
                kind: "person",
                id: Some(person.to_string()),
                name: user.map(|user| user.email),
            });
        }
        audit.refused(event);
    }
}

/// What a connection that wasn't made was about, as far as it is known.
#[derive(Clone, Copy, Debug, Default)]
pub struct About<'a> {
    /// Whose account it was for.
    pub person: Option<Uuid>,
    /// The server, and its URL.
    pub server: Option<(&'a EntryKey, &'a str)>,
}

/// Why a person couldn't connect. The text is shown to them: it holds no
/// secret and nothing a server's answer said.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    /// Also for an environment they can't use.
    #[error("there is no such server in an environment you can use")]
    NoSuchServer,
    #[error("this server needs no connection")]
    NotNeeded,
    #[error("this sign-in has expired or was already used; start again")]
    Gone,
    #[error("this sign-in was started in another browser; start again")]
    OtherBrowser,
    #[error(
        "the server asks for more than Sekisho may: {} (allowed: {}). Ask an admin",
        .0.refused.join(" "),
        .0.cap.join(" ")
    )]
    BeyondCap(BeyondCap),
    #[error(
        "the admin's OAuth client is for {expected}, but the server now signs in at {found}. \
         Ask an admin to check the server and set the client again"
    )]
    OtherIssuer { expected: String, found: String },
    #[error("Sekisho has no OAuth client for this server. Ask an admin to add one")]
    NoClient,
    #[error("Sekisho can't sign in to this server: {0}")]
    Server(String),
    #[error("the answer didn't come from the server's authorization server; start again")]
    WrongAnswer,
    #[error("the server didn't give access")]
    Refused,
    #[error("a newer sign-in finished first; start again")]
    Superseded,
    #[error("Sekisho couldn't finish this step; try again")]
    Store(#[from] StoreError),
}

impl ConnectError {
    /// The audit record's reason (`sekisho_core::audit::REASONS`); none for
    /// Sekisho's own failure.
    pub fn reason(&self) -> Option<&'static str> {
        Some(match self {
            Self::NoSuchServer => "not_found",
            Self::NotNeeded => "not_needed",
            Self::Gone => "expired",
            Self::OtherBrowser => "other_browser",
            Self::BeyondCap(_) => "scope_beyond_cap",
            Self::OtherIssuer { .. } | Self::NoClient => "no_oauth_client",
            Self::Server(_) => "server_failed",
            Self::WrongAnswer => "wrong_issuer",
            Self::Refused => "server_refused",
            Self::Superseded => "superseded",
            Self::Store(_) => return None,
        })
    }
}

/// `env` and its endpoint's servers, when `user` may use it;
/// `NoSuchServer` otherwise, as for an environment that doesn't exist.
async fn usable_servers(
    s: &McpState,
    user: Uuid,
    env: &EnvName,
) -> Result<(sekisho_store::Environment, Vec<EnvServer>), ConnectError> {
    let person = match s.store.user(&user).await {
        Ok(person) => person,
        Err(StoreError::NotFound) => return Err(ConnectError::NoSuchServer),
        Err(e) => return Err(e.into()),
    };
    let environment = match s.store.get_environment(env).await {
        Ok(env) if can_use(&person.access(), &env.spec.access_groups) => env,
        Ok(_) | Err(StoreError::NotFound) => return Err(ConnectError::NoSuchServer),
        Err(e) => return Err(e.into()),
    };
    let servers = s
        .store
        .env_servers(&[environment.id])
        .await?
        .remove(&environment.id)
        .and_then(Result::ok)
        .unwrap_or_default();
    Ok((environment, servers))
}

/// Whether `held` has a working connection to `server` itself: the entry,
/// its URL and its scope cap together, not the URL alone, since two catalog
/// entries can name one URL.
pub fn is_connected(held: &[ConnectionInfo], server: &EnvServer) -> bool {
    held.iter().any(|c| {
        c.entry == server.entry && c.url == server.url && c.cap == server.cap && !c.needs_sign_in
    })
}

/// The servers on `env`'s endpoint that sign people in, by name on the
/// endpoint, each with `user`'s connection to it as it stands: none when
/// they haven't connected, or connected another URL or scope cap.
/// `NoSuchServer` for an environment they can't use.
pub async fn sign_ins(
    s: &McpState,
    user: Uuid,
    env: &EnvName,
) -> Result<Vec<(EnvServer, Option<ConnectionInfo>)>, ConnectError> {
    let (_, servers) = usable_servers(s, user, env).await?;
    let connections = s.store.connections(user).await?;
    let mut out: Vec<(EnvServer, Option<ConnectionInfo>)> = servers
        .into_iter()
        .filter(|server| {
            matches!(
                server.sign_in,
                ServerSignIn::OAuth | ServerSignIn::PersonalHeader { .. }
            )
        })
        .map(|server| {
            let connection = connections
                .iter()
                .find(|c| c.entry == server.entry && c.url == server.url && c.cap == server.cap)
                .cloned();
            (server, connection)
        })
        .collect();
    out.sort_by(|a, b| a.0.target.cmp(&b.0.target));
    Ok(out)
}

/// A one-time link that connects `target` in `env` for `user`, and when it
/// expires. `wanted` asks for those scopes, such as a challenge's.
pub async fn connect_link(
    s: &McpState,
    user: Uuid,
    env: &EnvName,
    target: &str,
    wanted: Option<Vec<String>>,
) -> Result<(Url, OffsetDateTime), ConnectError> {
    let (environment, servers) = usable_servers(s, user, env).await?;
    let server = servers
        .into_iter()
        .find(|server| server.target == target)
        .ok_or(ConnectError::NoSuchServer)?;
    if !matches!(
        server.sign_in,
        ServerSignIn::OAuth | ServerSignIn::PersonalHeader { .. }
    ) {
        return Err(ConnectError::NotNeeded);
    }
    let wanted = match wanted {
        Some(wanted) => wanted,
        None => s
            .store
            .connections(user)
            .await?
            .into_iter()
            .find(|c| c.entry == server.entry && c.url == server.url && c.cap == server.cap)
            .map(|c| c.wanted_scopes)
            .unwrap_or_default(),
    };
    let (token, expires_at) = s
        .store
        .create_connect_link(
            user,
            server.entry_id,
            environment.id,
            &wanted,
            OffsetDateTime::now_utc(),
        )
        .await?;
    let url = Url::parse(&s.url(&format!("/connect/{token}")))
        .map_err(|_| ConnectError::Server("Sekisho's public URL is not a URL".into()))?;
    Ok((url, expires_at))
}
