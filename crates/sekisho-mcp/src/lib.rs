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

use sekisho_core::access::can_use;
use sekisho_core::names::EnvName;
use sekisho_core::secret_box::SecretBox;
use sekisho_outbound::{Outbound, OwnAddresses};
use sekisho_store::{EnvServer, ServerSignIn, Store, StoreError};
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
            registering: Arc::default(),
        }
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

/// A one-time link that connects `target` in `env` for `user`, and when it
/// expires. `wanted` asks for those scopes, such as a challenge's.
pub async fn connect_link(
    s: &McpState,
    user: Uuid,
    env: &EnvName,
    target: &str,
    wanted: Option<Vec<String>>,
) -> Result<(Url, OffsetDateTime), ConnectError> {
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
    let server = s
        .store
        .env_servers(&[environment.id])
        .await?
        .remove(&environment.id)
        .and_then(Result::ok)
        .into_iter()
        .flatten()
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
            .find(|c| c.url == server.url && c.cap == server.cap)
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
