//! Sekisho's sign-in. Sekisho is the OAuth 2.1 server for its own clients;
//! Dex, reached through [`dex`], is its only upstream identity provider.
//!
//! [`router`] serves RFC 8414 metadata, the signing keys, the authorisation
//! code flow with PKCE and the RFC 8628 device flow (every sign-in goes
//! through Dex), the approval an MCP client needs ([`consent`]), the token endpoint (codes, device codes and refresh tokens,
//! each refresh re-checked at Dex, and the CLI's exchange for one MCP
//! endpoint's token) and RFC 7009 revocation. [`sweep`]
//! re-checks the owners of environment keys, and the makers of agents' keys,
//! at Dex once a day. [`local`] runs local accounts: the first admin on
//! `/setup`, setup links, resets and `sekisho admin-link`.

pub mod cimd;
pub mod clients;
pub mod connect;
pub mod consent;
mod device;
pub mod dex;
mod exchange;
mod limits;
pub mod local;
mod oauth;
pub mod pages;
pub mod refusals;
mod registration;
pub mod revalidate;
pub mod sweep;
mod tokens;

use std::sync::Arc;

use axum::Router;
use axum::routing::{get, post};
use ipnet::IpNet;
use sekisho_core::secret_box::SecretBox;
use sekisho_hooks::cache::AuthCache;
use sekisho_store::Store;
use sekisho_store::audit::AuditWriter;
use time::OffsetDateTime;
use url::Url;

use crate::dex::Dex;

/// What the sign-in routes share.
#[derive(Clone)]
pub struct AuthState {
    pub store: Store,
    pub secret_box: SecretBox,
    pub dex: Arc<dyn Dex>,
    /// The hooks' cache: Sekisho's published signing keys.
    pub cache: Arc<AuthCache>,
    /// `SEKISHO_PUBLIC_URL`: the issuer, and where browsers reach Sekisho.
    pub public_url: Url,
    /// SHA-256 of `SEKISHO_BOOTSTRAP_TOKEN`, for `/setup`.
    pub bootstrap_sha256: [u8; 32],
    /// Held while a bootstrap token is checked, one at a time on this
    /// replica; a try while it is held is answered 429.
    pub bootstrap_check: Arc<tokio::sync::Mutex<()>>,
    pub clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync>,
    /// How long an access token lasts:
    /// [`ACCESS_TOKEN_LIFETIME`](sekisho_core::session_token::ACCESS_TOKEN_LIFETIME),
    /// shorter only in an end-to-end build.
    pub access_lifetime: time::Duration,
    /// What MCP clients' sign-ins share.
    pub mcp: Arc<McpSignIn>,
    /// People's connections to MCP servers.
    pub connections: sekisho_mcp::McpState,
    /// The servers a person can connect while approving an MCP client.
    pub consent_servers: Arc<dyn consent::ConsentServers>,
    /// Where refusals are recorded (D354).
    pub audit: AuditWriter,
}

/// One per replica: metadata documents, the limits on the sign-in routes and
/// the proxies whose `X-Forwarded-For` counts (D277).
pub struct McpSignIn {
    pub(crate) documents: cimd::Documents,
    pub(crate) limits: limits::Limits,
    pub(crate) trusted_proxies: Vec<IpNet>,
}

impl McpSignIn {
    /// `allow_local_documents` fetches metadata documents over plain HTTP
    /// and from this computer: tests only.
    pub fn new(trusted_proxies: Vec<IpNet>, allow_local_documents: bool) -> Self {
        Self {
            documents: cimd::Documents::new(allow_local_documents),
            limits: limits::Limits::default(),
            trusted_proxies,
        }
    }
}

impl AuthState {
    /// Sekisho's issuer: `SEKISHO_PUBLIC_URL` without a trailing slash. Every
    /// session token's `iss`, and the `iss` of every authorisation response.
    pub fn issuer(&self) -> String {
        self.public_url.as_str().trim_end_matches('/').to_owned()
    }

    /// The public URL of one of Sekisho's paths, such as `/oauth/token`.
    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{path}", self.issuer())
    }

    pub(crate) fn now(&self) -> OffsetDateTime {
        (self.clock)()
    }

    /// Whether browsers reach Sekisho over HTTPS, so its cookies are
    /// `Secure` and `__Host-` prefixed.
    pub(crate) fn https(&self) -> bool {
        self.public_url.scheme() == "https"
    }
}

/// The sign-in routes.
pub fn router(state: AuthState) -> Router {
    Router::new()
        .route(
            "/.well-known/oauth-authorization-server",
            get(oauth::metadata),
        )
        .route(
            "/.well-known/oauth-authorization-server/{*path}",
            get(oauth::metadata_at_path),
        )
        .route("/oauth/jwks", get(oauth::jwks))
        .route("/oauth/authorize", get(oauth::authorize))
        .route("/oauth/callback", get(oauth::callback))
        .route(
            "/oauth/consent/{id}",
            get(consent::page).post(consent::decide),
        )
        .route("/oauth/consent/{id}/connect", get(consent::connect))
        .route(
            "/oauth/device_authorization",
            post(device::device_authorization),
        )
        .route(
            "/oauth/device",
            get(device::form).post(device::confirmation),
        )
        .route("/oauth/device/confirm", post(device::decide))
        .route("/setup", get(local::setup_page).post(local::first_admin))
        .route(
            "/setup/{token}",
            get(local::link_page).post(local::set_link_password),
        )
        .route("/oauth/register", post(registration::register))
        .route("/oauth/mcp-client.json", get(connect::client_document))
        .route("/connect/callback", get(connect::callback))
        .route("/connect/{token}", get(connect::open))
        .route(
            "/connect/{token}/header",
            get(connect::header_form).post(connect::header_save),
        )
        .route("/oauth/token", post(tokens::token))
        .route("/oauth/revoke", post(tokens::revoke))
        .with_state(state)
}
