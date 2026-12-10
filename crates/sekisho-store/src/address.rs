//! Where a provider's base URL may point (design section 9.3, as in Obot).
//!
//! The host is resolved when the provider is saved and every address it
//! resolves to is checked. agentgateway makes the connection, so this is a
//! save-time check only; plan 8's egress rules also block metadata addresses
//! from agentgateway.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

/// A lookup that takes longer counts as one that doesn't resolve.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);

/// A provider base URL as agentgateway v1.8.1 reads it: `url::Url::parse`,
/// then its host, port and path (`apply_base_url` in `types/local.rs`).
/// agentgateway refuses the whole config file if one `baseUrl` doesn't
/// parse, so the store checks with the same parser, the address check uses
/// the host agentgateway will connect to, and the renderer writes the URL
/// from these parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BaseUrl {
    pub tls: bool,
    /// Lowercased, punycoded, percent-decoded; an IPv4 address in any form
    /// agentgateway accepts (`0xa9.254.169.254`) is read as one.
    pub host: url::Host<String>,
    pub port: u16,
    /// Without a trailing `/`; empty for none.
    pub path: String,
}

impl BaseUrl {
    /// `host:port`, an IPv6 host in brackets.
    pub fn host_port(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

/// Why a base URL was refused. The messages never quote the URL: user info
/// is a credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BaseUrlError {
    /// Not `http://` or `https://` with a host.
    NotHttp,
    /// User info, a query or a fragment, which agentgateway refuses.
    Extras,
    /// Doesn't parse (a bad IP address, host or port), or holds a
    /// backslash, whitespace or a control character, which the parser
    /// silently reads differently from how an admin does.
    Unreadable,
}

impl BaseUrlError {
    pub fn message(self) -> &'static str {
        match self {
            BaseUrlError::NotHttp => "use an http:// or https:// URL with a host",
            BaseUrlError::Extras => "use a URL without user name, password, query or fragment",
            BaseUrlError::Unreadable => {
                "agentgateway can't read this URL: check the host and the port, and use / not \\"
            }
        }
    }
}

/// A base URL as a provider is saved with it: everything agentgateway
/// refuses is an error.
pub fn parse_base_url(raw: &str) -> Result<BaseUrl, BaseUrlError> {
    read_base_url(raw, false)
}

/// A base URL saved before the store refused user info, a query or a
/// fragment: those are dropped, as the renderer always did, and anything
/// agentgateway can't read is still an error.
pub fn read_saved_base_url(raw: &str) -> Result<BaseUrl, BaseUrlError> {
    read_base_url(raw, true)
}

fn read_base_url(raw: &str, drop_extras: bool) -> Result<BaseUrl, BaseUrlError> {
    if raw
        .chars()
        .any(|c| c == '\\' || c.is_whitespace() || c.is_control())
    {
        return Err(BaseUrlError::Unreadable);
    }
    let tls = if raw.starts_with("https://") {
        true
    } else if raw.starts_with("http://") {
        false
    } else {
        return Err(BaseUrlError::NotHttp);
    };
    let url = url::Url::parse(raw).map_err(|e| match e {
        url::ParseError::EmptyHost => BaseUrlError::NotHttp,
        _ => BaseUrlError::Unreadable,
    })?;
    if !drop_extras
        && (!url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some())
    {
        return Err(BaseUrlError::Extras);
    }
    let host = url.host().ok_or(BaseUrlError::NotHttp)?.to_owned();
    let port = url.port_or_known_default().ok_or(BaseUrlError::NotHttp)?;
    Ok(BaseUrl {
        tls,
        host,
        port,
        path: url.path().trim_end_matches('/').to_owned(),
    })
}

/// Checks every address `url`'s host resolves to:
/// - loopback and private network addresses need `allow_private`;
/// - link-local, unspecified and cloud metadata addresses are never allowed;
/// - IPv4-mapped IPv6 addresses count as IPv4;
/// - a host that doesn't resolve needs `allow_private`, since it may resolve
///   only on the gateway's network.
///
/// Errors name an address but never the URL or its host.
pub async fn check_destination(url: &BaseUrl, allow_private: bool) -> Result<(), String> {
    let addresses = lookup(&url.host, url.port).await;
    if addresses.is_empty() {
        return if allow_private {
            Ok(())
        } else {
            Err(
                "the host doesn't resolve from the Sekisho server; if it resolves only on \
                 the gateway's network, turn on allow_private_network"
                    .to_owned(),
            )
        };
    }
    judge(&addresses, allow_private)
}

/// Resolves `host` for a connection Sekisho makes itself (catalog syncs,
/// registries, agent cards), and answers every address only if each passes
/// [`check_destination`]'s rules. The caller connects to these addresses
/// and nowhere else, so DNS can't move the connection after the check. A
/// host that doesn't resolve is refused even with `allow_private`, since
/// nothing else would resolve it.
pub async fn resolve_checked(
    host: &url::Host,
    port: u16,
    allow_private: bool,
) -> Result<Vec<SocketAddr>, String> {
    let addresses = lookup(host, port).await;
    if addresses.is_empty() {
        return Err("the host doesn't resolve from the Sekisho server".to_owned());
    }
    judge(&addresses, allow_private)?;
    Ok(addresses
        .into_iter()
        .map(|ip| SocketAddr::new(as_ipv4_if_mapped(ip), port))
        .collect())
}

/// The host's addresses: itself when it is one; empty when the lookup
/// fails or times out.
async fn lookup(host: &url::Host, port: u16) -> Vec<IpAddr> {
    match host {
        url::Host::Ipv4(ip) => vec![IpAddr::V4(*ip)],
        url::Host::Ipv6(ip) => vec![IpAddr::V6(*ip)],
        url::Host::Domain(host) => {
            match tokio::time::timeout(
                LOOKUP_TIMEOUT,
                tokio::net::lookup_host((host.as_str(), port)),
            )
            .await
            {
                Ok(Ok(found)) => {
                    let mut seen = Vec::new();
                    for ip in found.map(|a| a.ip()) {
                        if !seen.contains(&ip) {
                            seen.push(ip);
                        }
                    }
                    seen
                }
                Ok(Err(_)) | Err(_) => Vec::new(),
            }
        }
    }
}

/// Refuses the lot if any address is one that can't be used, or private
/// without `allow_private`. Errors name an address, never the host.
fn judge(addresses: &[IpAddr], allow_private: bool) -> Result<(), String> {
    let classes: Vec<(IpAddr, Class)> = addresses
        .iter()
        .map(|ip| {
            let ip = as_ipv4_if_mapped(*ip);
            (ip, classify(ip))
        })
        .collect();
    if let Some((ip, Class::Never(what))) = classes
        .iter()
        .find(|(_, class)| matches!(class, Class::Never(_)))
    {
        return Err(format!("{ip} is {what}, which can't be used"));
    }
    if !allow_private
        && let Some((ip, Class::Private(what))) = classes
            .iter()
            .find(|(_, class)| matches!(class, Class::Private(_)))
    {
        return Err(format!("{ip} is {what}, which needs allow_private_network"));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Public,
    /// Allowed with `allow_private_network`.
    Private(&'static str),
    /// Never allowed.
    Never(&'static str),
}

const METADATA: &str = "a cloud metadata address";
const LINK_LOCAL: &str = "a link-local address";
const UNSPECIFIED: &str = "an unspecified address";
const LOOPBACK: &str = "a loopback address";
const PRIVATE: &str = "a private network address";

/// AWS, Azure and GCP's instance metadata (169.254.169.254), Alibaba Cloud's
/// (100.100.100.200) and Azure's wire server (168.63.129.16).
const METADATA_V4: [Ipv4Addr; 3] = [
    Ipv4Addr::new(169, 254, 169, 254),
    Ipv4Addr::new(100, 100, 100, 200),
    Ipv4Addr::new(168, 63, 129, 16),
];
/// AWS's IPv6 instance metadata.
const METADATA_V6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254);

fn as_ipv4_if_mapped(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

/// Metadata addresses are checked first: two of them sit inside ranges that
/// are otherwise private (100.64.0.0/10, fc00::/7).
fn classify(ip: IpAddr) -> Class {
    match ip {
        IpAddr::V4(a) => {
            let [first, second, ..] = a.octets();
            if METADATA_V4.contains(&a) {
                Class::Never(METADATA)
            } else if a.is_unspecified() {
                Class::Never(UNSPECIFIED)
            } else if a.is_link_local() {
                Class::Never(LINK_LOCAL)
            } else if a.is_loopback() {
                Class::Private(LOOPBACK)
            } else if a.is_private() || (first == 100 && (second & 0xc0) == 64) {
                Class::Private(PRIVATE) // with 100.64.0.0/10, carrier-grade NAT
            } else {
                Class::Public
            }
        }
        IpAddr::V6(a) => {
            let first = a.segments()[0];
            if a == METADATA_V6 {
                Class::Never(METADATA)
            } else if a.is_unspecified() {
                Class::Never(UNSPECIFIED)
            } else if (first & 0xffc0) == 0xfe80 {
                Class::Never(LINK_LOCAL)
            } else if a.is_loopback() {
                Class::Private(LOOPBACK)
            } else if (first & 0xfe00) == 0xfc00 {
                Class::Private(PRIVATE) // fc00::/7, unique local
            } else {
                Class::Public
            }
        }
    }
}

/// Where Sekisho itself answers, which no MCP server or agent may be.
#[derive(Clone, Debug, Default)]
pub struct OwnAddresses {
    /// Sekisho's public and gateway URLs.
    pub urls: Vec<url::Url>,
    /// Its internal targets (services, hooks, rate limit, the gateway
    /// listener), each by name and by every address it resolves to.
    pub internal: Vec<(String, u16)>,
}

impl OwnAddresses {
    /// Adds the addresses each target resolves to now. One that doesn't
    /// resolve is still matched by name.
    pub async fn resolve(urls: Vec<url::Url>, targets: Vec<(String, u16)>) -> Self {
        let mut internal = Vec::new();
        for (host, port) in targets {
            if let Ok(found) = tokio::net::lookup_host((host.as_str(), port)).await {
                internal.extend(found.map(|a| (a.ip().to_canonical().to_string(), port)));
            }
            internal.push((host, port));
        }
        Self { urls, internal }
    }
}

/// Same origin as one of `urls`, or the same host or resolved address and
/// port as an internal target.
pub fn is_own_address(url: &url::Url, resolved: &[IpAddr], own: &OwnAddresses) -> bool {
    if own.urls.iter().any(|u| u.origin() == url.origin()) {
        return true;
    }
    let Some(port) = url.port_or_known_default() else {
        return false;
    };
    // A URL writes an IPv6 host in brackets; a target may or may not.
    let bare = |host: &str| host.trim_matches(['[', ']']).to_ascii_lowercase();
    let host = bare(url.host_str().unwrap_or_default());
    own.internal.iter().any(|(target, target_port)| {
        let target = bare(target);
        *target_port == port
            && (target == host
                || target.parse::<IpAddr>().is_ok_and(|t| {
                    resolved
                        .iter()
                        .any(|r| r.to_canonical() == t.to_canonical())
                }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_unresolvable_host_is_explained_in_one_sentence() {
        let url = parse_base_url("https://nowhere.invalid/v1").unwrap();
        let why = check_destination(&url, false).await.unwrap_err();
        assert!(!why.contains("  "), "{why:?}");
        assert!(why.contains("only on the gateway's network"), "{why}");
    }

    #[tokio::test]
    async fn resolving_answers_only_checked_addresses() {
        use std::net::SocketAddr;
        let v4 = |a, b, c, d| url::Host::Ipv4(Ipv4Addr::new(a, b, c, d));
        let loopback: SocketAddr = "127.0.0.1:8443".parse().unwrap();
        assert_eq!(
            resolve_checked(&v4(127, 0, 0, 1), 8443, true)
                .await
                .unwrap(),
            [loopback]
        );
        let refused = resolve_checked(&v4(127, 0, 0, 1), 8443, false)
            .await
            .unwrap_err();
        assert!(refused.contains("needs allow_private_network"), "{refused}");
        let metadata = resolve_checked(&v4(169, 254, 169, 254), 80, true)
            .await
            .unwrap_err();
        assert!(metadata.contains("metadata"), "{metadata}");
        let mapped = url::Host::Ipv6("::ffff:169.254.169.254".parse().unwrap());
        assert!(resolve_checked(&mapped, 80, true).await.is_err());
        // Sekisho connects itself, so a host it can't resolve is refused
        // even with allow_private_network, unlike a provider's base URL.
        let nowhere = url::Host::Domain("sekisho-test.invalid".to_owned());
        let err = resolve_checked(&nowhere, 443, true).await.unwrap_err();
        assert!(err.contains("doesn't resolve"), "{err}");
    }

    #[test]
    fn base_urls_are_read_as_agentgateway_reads_them() {
        let ok = |url: &str| parse_base_url(url).map(|b| (b.host_port(), b.path, b.tls));
        let read = |host_port: &str, path: &str, tls: bool| {
            Ok((host_port.to_owned(), path.to_owned(), tls))
        };
        assert_eq!(ok("http://mock:8000/v1"), read("mock:8000", "/v1", false));
        assert_eq!(ok("https://example.com"), read("example.com:443", "", true));
        assert_eq!(ok("http://example.com/"), read("example.com:80", "", false));
        assert_eq!(ok("http://[::1]:8000"), read("[::1]:8000", "", false));
        assert_eq!(
            ok("http://Ollama.LAN:11434/v1/"),
            read("ollama.lan:11434", "/v1", false)
        );
        // The forms that hide an address: decoded as agentgateway decodes them.
        assert_eq!(
            ok("http://0xa9.254.169.254/v1"),
            read("169.254.169.254:80", "/v1", false)
        );
        assert_eq!(
            ok("http://%31%36%39.254.169.254/v1"),
            read("169.254.169.254:80", "/v1", false)
        );
        for (url, error) in [
            ("http://u:p@10.1.2.3:9/x", BaseUrlError::Extras),
            ("http://203.0.113.10?@169.254.169.254", BaseUrlError::Extras),
            ("http://h#@169.254.169.254", BaseUrlError::Extras),
            ("http://h/v1?", BaseUrlError::Extras),
            (r"http://169.254.169.254\x.com/v1", BaseUrlError::Unreadable),
            ("http://h x/v1", BaseUrlError::Unreadable),
            ("http://10.0.0.256/v1", BaseUrlError::Unreadable),
            ("http://foo|bar:8000/v1", BaseUrlError::Unreadable),
            ("http://xn--a.com/v1", BaseUrlError::Unreadable),
            ("http://h:abc", BaseUrlError::Unreadable),
            // agentgateway can't read a second colon either.
            ("http://ollama:11434:11434/v1", BaseUrlError::Unreadable),
            ("http://h:99999", BaseUrlError::Unreadable),
            ("http://[::1", BaseUrlError::Unreadable),
            ("http://", BaseUrlError::NotHttp),
            ("ftp://h", BaseUrlError::NotHttp),
            ("mock:8000", BaseUrlError::NotHttp),
        ] {
            assert_eq!(parse_base_url(url), Err(error), "{url}");
        }
        // Rows saved before the store refused the extras: dropped when read.
        let saved = read_saved_base_url("https://u:p@h.example/v1?x=1#f").unwrap();
        assert_eq!(
            (saved.host_port(), saved.path),
            ("h.example:443".into(), "/v1".into())
        );
        assert_eq!(
            read_saved_base_url("http://10.0.0.256/v1"),
            Err(BaseUrlError::Unreadable)
        );
    }

    #[test]
    fn addresses_are_classified() {
        let class = |s: &str| classify(s.parse().unwrap());
        assert_eq!(class("203.0.113.10"), Class::Public);
        assert_eq!(class("100.63.255.255"), Class::Public);
        assert_eq!(class("100.128.0.0"), Class::Public);
        assert_eq!(class("100.64.0.0"), Class::Private(PRIVATE));
        assert_eq!(class("100.127.255.255"), Class::Private(PRIVATE));
        assert_eq!(class("172.31.255.255"), Class::Private(PRIVATE));
        assert_eq!(class("172.32.0.0"), Class::Public);
        assert_eq!(class("127.1.2.3"), Class::Private(LOOPBACK));
        assert_eq!(class("169.254.0.1"), Class::Never(LINK_LOCAL));
        assert_eq!(class("100.100.100.200"), Class::Never(METADATA));
        assert_eq!(class("::"), Class::Never(UNSPECIFIED));
        assert_eq!(class("fd00:ec2::254"), Class::Never(METADATA));
        assert_eq!(class("fd00:ec2::253"), Class::Private(PRIVATE));
        assert_eq!(class("febf::1"), Class::Never(LINK_LOCAL));
        assert_eq!(class("fec0::1"), Class::Public);
        assert_eq!(class("2001:db8::1"), Class::Public);
        assert_eq!(
            classify(as_ipv4_if_mapped("::ffff:127.0.0.1".parse().unwrap())),
            Class::Private(LOOPBACK)
        );
    }
}
