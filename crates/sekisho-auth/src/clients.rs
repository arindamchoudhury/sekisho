//! The OAuth clients Sekisho knows: its CLI, one per coding tool, clients
//! named by a metadata document ([`crate::cimd`]) and clients that
//! registered themselves ([`crate::registration`]). All are public. The web
//! UI's client comes with plan 7.

use std::net::{Ipv4Addr, Ipv6Addr};

use sekisho_store::StoreError;
use url::{Host, Url};

use crate::AuthState;

/// The CLI's client ID.
pub const CLI: &str = "sekisho-cli";

pub const AUTHORIZATION_CODE: &str = "authorization_code";
pub const REFRESH_TOKEN: &str = "refresh_token";
pub const DEVICE_CODE: &str = "urn:ietf:params:oauth:grant-type:device_code";
pub use crate::exchange::TOKEN_EXCHANGE;

/// How Sekisho knows a client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientKind {
    Cli,
    /// Pre-registered for a coding tool.
    Tool,
    MetadataDocument,
    Registered,
}

impl ClientKind {
    /// How the client registered, as an audit record says it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Tool => "tool",
            Self::MetadataDocument => "metadata_document",
            Self::Registered => "registered",
        }
    }
}

/// A public client (no secret: PKCE stands in for one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Client {
    pub id: String,
    /// Shown to people, for example on the device confirmation page.
    pub name: String,
    pub kind: ClientKind,
    /// As registered; empty for the CLI, which has its own rule.
    redirects: Vec<String>,
}

/// A coding tool's pre-registered client.
pub struct ToolClient {
    pub id: &'static str,
    pub name: &'static str,
    /// Exactly the tool's own, without ports.
    pub redirects: &'static [&'static str],
}

/// Read from each tool at its pin in `e2e/tools.Dockerfile`. Codex has none:
/// 0.169.0 appends an ID made from the server's URL to `/callback`, so no
/// address can be listed, and it registers itself.
pub const TOOL_CLIENTS: &[ToolClient] = &[
    // @anthropic-ai/claude-code 2.1.325, its MCP sign-in.
    ToolClient {
        id: "sekisho-claude-code",
        name: "Claude Code",
        redirects: &["http://localhost/callback"],
    },
    // @google/gemini-cli 0.68.0, REDIRECT_PATH.
    ToolClient {
        id: "sekisho-gemini-cli",
        name: "Gemini CLI",
        redirects: &["http://localhost/oauth/callback"],
    },
    // opencode-ai 1.19.5, its MCP callback server.
    ToolClient {
        id: "sekisho-opencode",
        name: "OpenCode",
        redirects: &["http://127.0.0.1/mcp/oauth/callback"],
    },
    // @github/copilot 1.0.112 is closed: github/copilot-cli issue 5391.
    ToolClient {
        id: "sekisho-copilot-cli",
        name: "GitHub Copilot CLI",
        redirects: &["http://127.0.0.1/"],
    },
    // @earendil-works/pi-coding-agent 1.5.2, its documented default.
    ToolClient {
        id: "sekisho-pi",
        name: "Pi",
        redirects: &["http://127.0.0.1/callback"],
    },
    // @qwen-code/qwen-code 0.27.3, OAUTH_REDIRECT_PATH.
    ToolClient {
        id: "sekisho-qwen-code",
        name: "Qwen Code",
        redirects: &["http://localhost/oauth/callback"],
    },
    // Kilo-Org/kilocode v7.8.28, mcp/oauth-provider.ts.
    ToolClient {
        id: "sekisho-kilo-cli",
        name: "Kilo CLI",
        redirects: &["http://127.0.0.1/mcp/oauth/callback"],
    },
];

/// Why a client couldn't be looked up.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The metadata document, or its host, isn't acceptable.
    #[error("{0}")]
    Refused(String),
    /// The metadata document couldn't be fetched now.
    #[error("{0}")]
    Unavailable(String),
}

impl Client {
    pub(crate) fn new(id: &str, name: &str, kind: ClientKind, redirects: Vec<String>) -> Self {
        Self {
            id: id.to_owned(),
            name: name.to_owned(),
            kind,
            redirects,
        }
    }

    pub fn allows(&self, grant: &str) -> bool {
        match grant {
            AUTHORIZATION_CODE | REFRESH_TOKEN => true,
            DEVICE_CODE | TOKEN_EXCHANGE => self.kind == ClientKind::Cli,
            _ => false,
        }
    }

    /// Whether its sign-ins name the one MCP endpoint they are for.
    pub fn needs_resource(&self) -> bool {
        self.kind != ClientKind::Cli
    }

    pub fn redirects(&self) -> &[String] {
        &self.redirects
    }

    /// Whether the client may be sent to `uri`; `extra_hosts` are the
    /// `https` hosts an admin allowed.
    pub fn redirect_allowed(&self, uri: &str, extra_hosts: &[String]) -> bool {
        if self.kind == ClientKind::Cli {
            return cli_redirect(uri);
        }
        let Some(asked) = usable_redirect(uri) else {
            return false;
        };
        if asked.scheme() == "https" {
            let host = asked.host_str().unwrap_or_default();
            return extra_hosts.iter().any(|h| h.eq_ignore_ascii_case(host))
                && self.redirects.iter().any(|r| r == uri);
        }
        self.redirects.iter().any(|registered| {
            let Some(registered) = usable_redirect(registered) else {
                return false;
            };
            let mut asked = asked.clone();
            // Registered without a port: any port (RFC 8252 section 7.3).
            if registered.port().is_none() && asked.set_port(None).is_err() {
                return false;
            }
            asked == registered
        })
    }
}

/// `uri` parsed, when it has a form any MCP client's redirect may take:
/// `http` on a loopback host, or `https`; written as it will be sent back;
/// no user information or fragment.
pub(crate) fn usable_redirect(uri: &str) -> Option<Url> {
    let url = Url::parse(uri).ok()?;
    let written = url.as_str() == uri || url.as_str().strip_suffix('/') == Some(uri);
    let allowed = match url.scheme() {
        "https" => url.host().is_some(),
        "http" => is_loopback(&url),
        _ => false,
    };
    (written
        && allowed
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip == Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(ip)) => ip == Ipv6Addr::LOCALHOST,
        Some(Host::Domain(name)) => name == "localhost",
        None => false,
    }
}

/// The CLI's stricter rule: `http`, a loopback IP literal and an explicit
/// port; no user information, query or fragment. Never `localhost`, which a
/// hosts file can point anywhere.
fn cli_redirect(uri: &str) -> bool {
    let Ok(url) = Url::parse(uri) else {
        return false;
    };
    url.as_str() == uri
        && url.scheme() == "http"
        && is_loopback(&url)
        && !matches!(url.host(), Some(Host::Domain(_)))
        && url.port().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
}

/// The client with this ID that needs no lookup: the CLI or a tool's.
pub fn built_in(id: &str) -> Option<Client> {
    if id == CLI {
        return Some(Client::new(CLI, "Sekisho CLI", ClientKind::Cli, Vec::new()));
    }
    let tool = TOOL_CLIENTS.iter().find(|t| t.id == id)?;
    let redirects = tool.redirects.iter().map(|r| (*r).to_owned()).collect();
    Some(Client::new(tool.id, tool.name, ClientKind::Tool, redirects))
}

/// How the client with this ID registered, which the ID alone tells: nothing
/// is fetched, and a client that is gone still has a kind.
pub fn kind_of(id: &str) -> ClientKind {
    match built_in(id) {
        Some(client) => client.kind,
        None if id.contains("://") => ClientKind::MetadataDocument,
        None => ClientKind::Registered,
    }
}

/// The client with this ID. A URL is a metadata document's, which is
/// fetched or taken from the cache.
pub async fn resolve(state: &AuthState, id: &str) -> Result<Option<Client>, ClientError> {
    if let Some(client) = built_in(id) {
        return Ok(Some(client));
    }
    if id.contains("://") {
        let hosts = state.store.mcp_settings().await?.metadata_document_hosts;
        let document = state
            .mcp
            .documents
            .client(id, hosts.as_deref(), state.now())
            .await?;
        return Ok(Some(document));
    }
    Ok(state
        .store
        .oauth_client(id)
        .await?
        .map(|c| Client::new(&c.id, &c.name, ClientKind::Registered, c.redirect_uris)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registered(uris: &[&str]) -> Client {
        let uris = uris.iter().map(|u| (*u).to_owned()).collect();
        Client::new("id", "Tool", ClientKind::Registered, uris)
    }

    #[test]
    fn the_cli_has_every_grant_and_other_clients_no_device_flow_or_exchange() {
        let cli = built_in(CLI).unwrap();
        for grant in [
            AUTHORIZATION_CODE,
            REFRESH_TOKEN,
            DEVICE_CODE,
            TOKEN_EXCHANGE,
        ] {
            assert!(cli.allows(grant), "{grant}");
        }
        assert!(!cli.allows("client_credentials"));
        assert!(!cli.needs_resource());
        let tool = built_in("sekisho-claude-code").unwrap();
        assert!(tool.allows(AUTHORIZATION_CODE) && tool.allows(REFRESH_TOKEN));
        assert!(!tool.allows(DEVICE_CODE));
        assert!(!tool.allows(TOKEN_EXCHANGE));
        assert!(tool.needs_resource());
        assert!(built_in("other").is_none());
        assert!(built_in("").is_none());
    }

    #[test]
    fn only_loopback_literals_with_a_port_for_the_cli() {
        let cli = built_in(CLI).unwrap();
        for ok in [
            "http://127.0.0.1:43123/callback",
            "http://127.0.0.1:9/",
            "http://[::1]:9/cb",
            "http://127.0.0.1:65535/a/b",
        ] {
            assert!(cli.redirect_allowed(ok, &[]), "{ok}");
        }
        for refused in [
            "http://localhost:8000/cb",
            "https://127.0.0.1:9/cb",
            "https://127.0.0.1/cb",
            "http://127.0.0.1.evil.com/cb",
            "http://user@127.0.0.1:9/cb",
            "http://user:pw@127.0.0.1:9/cb",
            "http://127.0.0.1:9/cb#x",
            "http://127.0.0.1:9/cb#",
            "http://127.0.0.1:9/cb?x=1",
            "http://127.0.0.1:9/cb?",
            "http://10.0.0.1:9/cb",
            "http://127.0.0.2:9/cb",
            "http://127.1:9/cb",
            "http://0x7f000001:9/cb",
            "http://127.0.0.1/cb",
            "http://127.0.0.1:80/cb",
            "http://127.0.0.1:9",
            "HTTP://127.0.0.1:9/cb",
            "http://127.0.0.1:9\\@evil.com/cb",
            "http://[::ffff:127.0.0.1]:9/cb",
            "//127.0.0.1:9/cb",
            "/cb",
            "",
        ] {
            assert!(!cli.redirect_allowed(refused, &[]), "{refused}");
        }
    }

    #[test]
    fn a_registered_loopback_uri_without_a_port_matches_any_port() {
        let client = registered(&["http://localhost/cb", "myapp://cb"]);
        for ok in [
            "http://localhost:1/cb",
            "http://localhost/cb",
            "http://localhost:65535/cb",
        ] {
            assert!(client.redirect_allowed(ok, &[]), "{ok}");
        }
        for refused in [
            "http://localhost:1/other",
            "http://localhost:1/cb/",
            "http://localhost:1/cb?x=1",
            "http://127.0.0.1:1/cb",
            "http://[::1]:1/cb",
            "http://localhost.evil.com/cb",
            "http://user@localhost:1/cb",
            "http://localhost:1/cb#x",
            "https://localhost:1/cb",
            "myapp://cb",
        ] {
            assert!(!client.redirect_allowed(refused, &[]), "{refused}");
        }
        // Registered with a port: that port only.
        let fixed = registered(&["http://127.0.0.1:7/cb"]);
        assert!(fixed.redirect_allowed("http://127.0.0.1:7/cb", &[]));
        assert!(!fixed.redirect_allowed("http://127.0.0.1:8/cb", &[]));
    }

    #[test]
    fn https_needs_an_allowed_host_and_an_exact_match() {
        let client = registered(&["https://ide.example.com/cb"]);
        let allowed = ["IDE.example.com".to_owned()];
        assert!(client.redirect_allowed("https://ide.example.com/cb", &allowed));
        assert!(!client.redirect_allowed("https://ide.example.com/cb", &[]));
        for refused in [
            "https://ide.example.com:8443/cb",
            "https://ide.example.com/other",
            "https://other.example.com/cb",
        ] {
            assert!(!client.redirect_allowed(refused, &allowed), "{refused}");
        }
    }

    #[test]
    fn each_tool_address_matches_on_any_port_and_no_other_path_does() {
        assert_eq!(TOOL_CLIENTS.len(), 7);
        for tool in TOOL_CLIENTS {
            let client = built_in(tool.id).unwrap();
            for uri in tool.redirects {
                let mut url = Url::parse(uri).unwrap();
                url.set_port(Some(51234)).unwrap();
                assert!(client.redirect_allowed(url.as_str(), &[]), "{url}");
                url.set_path("/elsewhere");
                assert!(!client.redirect_allowed(url.as_str(), &[]), "{url}");
            }
        }
    }
}
