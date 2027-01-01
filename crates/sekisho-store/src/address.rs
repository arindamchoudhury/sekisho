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
/// - link-local, unspecified, reserved, multicast, Teredo and cloud metadata
///   addresses are never allowed;
/// - IPv4-mapped IPv6 addresses count as IPv4, and an address that carries an
///   IPv4 one through NAT64 (`64:ff9b::/96`) or 6to4 as that one;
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

/// Why [`resolve_checked`] answers no address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddressError {
    /// The lookup failed or found nothing, which doesn't say where the host is.
    Unresolved,
    /// Which address can't be used, and why.
    Refused(String),
}

impl std::fmt::Display for AddressError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            AddressError::Unresolved => "the host doesn't resolve from the Sekisho server",
            AddressError::Refused(why) => why,
        })
    }
}

impl From<AddressError> for String {
    fn from(error: AddressError) -> Self {
        error.to_string()
    }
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
) -> Result<Vec<SocketAddr>, AddressError> {
    let addresses = lookup(host, port).await;
    if addresses.is_empty() {
        return Err(AddressError::Unresolved);
    }
    judge(&addresses, allow_private).map_err(AddressError::Refused)?;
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
const MULTICAST: &str = "a multicast address";
const RESERVED: &str = "a reserved address";
const TEREDO: &str = "a Teredo tunnel address";

/// AWS, Azure and GCP's instance metadata (169.254.169.254), Alibaba Cloud's
/// (100.100.100.200) and Azure's wire server (168.63.129.16).
const METADATA_V4: [Ipv4Addr; 3] = [
    Ipv4Addr::new(169, 254, 169, 254),
    Ipv4Addr::new(100, 100, 100, 200),
    Ipv4Addr::new(168, 63, 129, 16),
];
/// Instance metadata over IPv6: AWS, AWS EKS Pod Identity, Google Cloud,
/// Oracle Cloud, Akamai (Linode) and Scaleway.
const METADATA_V6: [Ipv6Addr; 6] = [
    Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254),
    Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x23),
    Ipv6Addr::new(0xfd20, 0xce, 0, 0, 0, 0, 0, 0x254),
    Ipv6Addr::new(0xfd00, 0xc1, 0, 0, 0, 0, 0xa9fe, 0xa9fe),
    Ipv6Addr::new(0xfd00, 0xa9fe, 0xa9fe, 0, 0, 0, 0, 1),
    Ipv6Addr::new(0xfd00, 0x42, 0, 0, 0, 0, 0, 0x42),
];

/// The address to connect to. Only the mapped form becomes IPv4: an
/// IPv6-only network reaches an IPv4 host at its NAT64 address alone, so
/// [`classify`] judges the address inside that one and nothing replaces it.
fn as_ipv4_if_mapped(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

/// Metadata addresses are checked first: some sit inside ranges that are
/// otherwise private (100.64.0.0/10, fc00::/7). An address in no range here
/// is public, the documentation ranges too.
fn classify(ip: IpAddr) -> Class {
    match ip {
        IpAddr::V4(a) => {
            let [first, second, third, _] = a.octets();
            if METADATA_V4.contains(&a) {
                Class::Never(METADATA)
            } else if a.is_unspecified() {
                Class::Never(UNSPECIFIED)
            } else if a.is_link_local() {
                Class::Never(LINK_LOCAL)
            } else if first == 0 || a.is_broadcast() {
                Class::Never(RESERVED) // 0.0.0.0/8 and 255.255.255.255
            } else if a.is_multicast() {
                Class::Never(MULTICAST) // 224.0.0.0/4
            } else if a.is_loopback() {
                Class::Private(LOOPBACK)
            } else if a.is_private()
                || (first == 100 && (second & 0xc0) == 64)
                || (first, second, third) == (192, 0, 0)
                || (first == 198 && (second & 0xfe) == 18)
                || first >= 240
            {
                // With 100.64.0.0/10, carrier-grade NAT, and three ranges that
                // Google Cloud allows as private subnets: 192.0.0.0/24,
                // 198.18.0.0/15 and 240.0.0.0/4.
                Class::Private(PRIVATE)
            } else {
                Class::Public
            }
        }
        IpAddr::V6(a) => {
            let segments = a.segments();
            let first = segments[0];
            // The IPv4 address that starts at 16-bit segment `at`.
            let inside = |at: usize| {
                let [a, b] = segments[at].to_be_bytes();
                let [c, d] = segments[at + 1].to_be_bytes();
                classify(IpAddr::V4(Ipv4Addr::new(a, b, c, d)))
            };
            if METADATA_V6.contains(&a) {
                Class::Never(METADATA)
            } else if a.is_unspecified() {
                Class::Never(UNSPECIFIED)
            } else if (first & 0xffc0) == 0xfe80 {
                Class::Never(LINK_LOCAL)
            } else if a.is_loopback() {
                Class::Private(LOOPBACK)
            } else if a.is_multicast() {
                Class::Never(MULTICAST) // ff00::/8
            } else if segments[..2] == [0x2001, 0] {
                Class::Never(TEREDO) // 2001::/32
            } else if (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfec0 {
                Class::Private(PRIVATE) // fc00::/7, unique local; fec0::/10, site-local
            } else if segments[..3] == [0x64, 0xff9b, 1] {
                // 64:ff9b:1::/48, a network's own NAT64 (RFC 8215), usually to
                // private IPv4. RFC 6052 puts the IPv4 address in one of four
                // places, for a prefix of 96, 48, 56 or 64 bits, and only that
                // network knows which. So all four are read, but only for the
                // two classes that must never pass: the zeros or the prefix,
                // read by mistake, often look reserved or multicast. Byte 8
                // is skipped: it must be zero, but not every translator
                // checks.
                let bytes = a.octets();
                [
                    [12, 13, 14, 15],
                    [6, 7, 9, 10],
                    [7, 9, 10, 11],
                    [9, 10, 11, 12],
                ]
                .map(|at| classify(IpAddr::V4(at.map(|i: usize| bytes[i]).into())))
                .into_iter()
                .find(|class| matches!(class, Class::Never(METADATA | LINK_LOCAL)))
                .unwrap_or(Class::Private(PRIVATE))
            } else if segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] || segments[..6] == [0; 6] {
                inside(6) // 64:ff9b::/96, NAT64; ::/96, IPv4-compatible
            } else if first == 0x2002 {
                inside(1) // 2002::/16, 6to4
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
            .unwrap_err()
            .to_string();
        assert!(refused.contains("needs allow_private_network"), "{refused}");
        let metadata = resolve_checked(&v4(169, 254, 169, 254), 80, true)
            .await
            .unwrap_err()
            .to_string();
        assert!(metadata.contains("metadata"), "{metadata}");
        let mapped = url::Host::Ipv6("::ffff:169.254.169.254".parse().unwrap());
        assert!(resolve_checked(&mapped, 80, true).await.is_err());
        // Judged by the IPv4 address inside it, but never replaced by it:
        // an IPv6-only network reaches only the NAT64 address.
        let v6 = |s: &str| url::Host::Ipv6(s.parse().unwrap());
        let nat64: SocketAddr = "[64:ff9b::cb00:710a]:443".parse().unwrap();
        assert_eq!(
            resolve_checked(&v6("64:ff9b::cb00:710a"), 443, false)
                .await
                .unwrap(),
            [nat64]
        );
        let private = resolve_checked(&v6("64:ff9b::10.1.2.3"), 443, false)
            .await
            .unwrap_err()
            .to_string();
        assert!(private.contains("needs allow_private_network"), "{private}");
        let metadata = resolve_checked(&v6("64:ff9b::169.254.169.254"), 80, true)
            .await
            .unwrap_err()
            .to_string();
        assert!(metadata.contains("can't be used"), "{metadata}");
        // Of all the forms that hold an IPv4 address, only the mapped one
        // becomes it.
        for (asked, answered) in [
            ("::1", "[::1]:443"),
            ("::10.1.2.3", "[::10.1.2.3]:443"),
            ("2002:a01:203::", "[2002:a01:203::]:443"),
            ("64:ff9b:1:a01:2:300::", "[64:ff9b:1:a01:2:300::]:443"),
            ("::ffff:127.0.0.1", "127.0.0.1:443"),
        ] {
            let answered: SocketAddr = answered.parse().unwrap();
            assert_eq!(
                resolve_checked(&v6(asked), 443, true).await,
                Ok(vec![answered]),
                "{asked}"
            );
        }
        // Sekisho connects itself, so a host it can't resolve is refused
        // even with allow_private_network, unlike a provider's base URL.
        let nowhere = url::Host::Domain("sekisho-test.invalid".to_owned());
        let err = resolve_checked(&nowhere, 443, true).await.unwrap_err();
        assert_eq!(err, AddressError::Unresolved);
    }

    #[test]
    fn every_address_of_a_host_must_pass() {
        let ips =
            |all: &[&str]| -> Vec<IpAddr> { all.iter().map(|a| a.parse().unwrap()).collect() };
        let private = ips(&["203.0.113.10", "10.1.2.3"]);
        let refused = judge(&private, false).unwrap_err();
        assert!(refused.contains("10.1.2.3"), "{refused}");
        assert_eq!(judge(&private, true), Ok(()));
        let metadata = ips(&["203.0.113.10", "10.1.2.3", "169.254.169.254"]);
        let refused = judge(&metadata, true).unwrap_err();
        assert!(refused.contains("169.254.169.254"), "{refused}");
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
        assert_eq!(class("fec0::1"), Class::Private(PRIVATE));
        assert_eq!(class("2001:db8::1"), Class::Public);
        assert_eq!(
            classify(as_ipv4_if_mapped("::ffff:127.0.0.1".parse().unwrap())),
            Class::Private(LOOPBACK)
        );

        // The first and last address of each range, and its neighbours.
        let rows = [
            ("0.0.0.0", Class::Never(UNSPECIFIED)),
            ("0.0.0.1", Class::Never(RESERVED)),
            ("0.255.255.255", Class::Never(RESERVED)),
            ("1.0.0.0", Class::Public),
            ("191.255.255.255", Class::Public),
            ("192.0.0.0", Class::Private(PRIVATE)),
            ("192.0.0.255", Class::Private(PRIVATE)),
            ("192.0.1.0", Class::Public),
            ("198.17.255.255", Class::Public),
            ("198.18.0.0", Class::Private(PRIVATE)),
            ("198.19.255.255", Class::Private(PRIVATE)),
            ("198.20.0.0", Class::Public),
            ("223.255.255.255", Class::Public),
            ("224.0.0.0", Class::Never(MULTICAST)),
            ("239.255.255.255", Class::Never(MULTICAST)),
            ("240.0.0.0", Class::Private(PRIVATE)),
            ("255.255.255.254", Class::Private(PRIVATE)),
            ("255.255.255.255", Class::Never(RESERVED)),
            // Metadata beside its private neighbours.
            ("fd00:ec2::22", Class::Private(PRIVATE)),
            ("fd00:ec2::23", Class::Never(METADATA)),
            ("fd00:ec2::24", Class::Private(PRIVATE)),
            ("fd20:ce::253", Class::Private(PRIVATE)),
            ("fd20:ce::254", Class::Never(METADATA)),
            ("fd20:ce::255", Class::Private(PRIVATE)),
            ("fd00:c1::a9fe:a9fe", Class::Never(METADATA)),
            ("fd00:c1::a9fe:a9ff", Class::Private(PRIVATE)),
            ("fd00:a9fe:a9fe::1", Class::Never(METADATA)),
            ("fd00:a9fe:a9fe::2", Class::Private(PRIVATE)),
            ("fd00:42::42", Class::Never(METADATA)),
            ("fd00:42::43", Class::Private(PRIVATE)),
            // fc00::/7.
            ("fbff:ffff:ffff:ffff:ffff:ffff:ffff:ffff", Class::Public),
            ("fc00::", Class::Private(PRIVATE)),
            (
                "fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                Class::Private(PRIVATE),
            ),
            ("fe00::", Class::Public),
            // fec0::/10, between link-local and multicast.
            (
                "febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                Class::Never(LINK_LOCAL),
            ),
            ("fec0::", Class::Private(PRIVATE)),
            (
                "feff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                Class::Private(PRIVATE),
            ),
            ("ff00::", Class::Never(MULTICAST)),
            (
                "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                Class::Never(MULTICAST),
            ),
            // Teredo, 2001::/32.
            ("2000:ffff:ffff:ffff:ffff:ffff:ffff:ffff", Class::Public),
            ("2001::", Class::Never(TEREDO)),
            ("2001:0:ffff:ffff:ffff:ffff:ffff:ffff", Class::Never(TEREDO)),
            ("2001:1::", Class::Public),
            // The documentation ranges stay public.
            ("192.0.2.1", Class::Public),
            ("198.51.100.1", Class::Public),
            ("3fff::1", Class::Public),
            // A network's own NAT64, 64:ff9b:1::/48: its first and last address,
            // and its neighbours.
            ("64:ff9b:0:ffff:ffff:ffff:ffff:ffff", Class::Public),
            ("64:ff9b:1::", Class::Private(PRIVATE)),
            (
                "64:ff9b:1:ffff:ffff:ffff:ffff:ffff",
                Class::Private(PRIVATE),
            ),
            ("64:ff9b:2::", Class::Public),
            // A prefix of 96 bits, the last with RFC 8215's example prefix.
            ("64:ff9b:1::10.1.2.3", Class::Private(PRIVATE)),
            ("64:ff9b:1::203.0.113.10", Class::Private(PRIVATE)),
            ("64:ff9b:1::127.0.0.1", Class::Private(PRIVATE)),
            ("64:ff9b:1:abcd:0:5431:10.1.2.3", Class::Private(PRIVATE)),
            // 10.1.2.3 behind a prefix of 48, 56 and 64 bits; 10.1.2.230 behind 64.
            ("64:ff9b:1:a01:2:300::", Class::Private(PRIVATE)),
            ("64:ff9b:1:a:1:203::", Class::Private(PRIVATE)),
            ("64:ff9b:1:0:a:102:300:0", Class::Private(PRIVATE)),
            ("64:ff9b:1:0:a:102:e600:0", Class::Private(PRIVATE)),
            // 169.254.169.254 behind a prefix of 96, 48, 56 and 64 bits.
            ("64:ff9b:1::169.254.169.254", Class::Never(METADATA)),
            ("64:ff9b:1:a9fe:a9:fe00::", Class::Never(METADATA)),
            ("64:ff9b:1:a9:fe:a9fe::", Class::Never(METADATA)),
            ("64:ff9b:1:0:a9:fea9:fe00:0", Class::Never(METADATA)),
            // With a suffix, and with byte 8 not zero, as it should be.
            ("64:ff9b:1:a9fe:a9:fe00:101:101", Class::Never(METADATA)),
            ("64:ff9b:1:a9fe:ffa9:fe00::", Class::Never(METADATA)),
            // 100.100.100.200 behind 64 bits; a link-local address behind 96.
            ("64:ff9b:1:0:64:6464:c800:0", Class::Never(METADATA)),
            ("64:ff9b:1:2:3:4:169.254.0.1", Class::Never(LINK_LOCAL)),
        ];
        for (address, expected) in rows {
            assert_eq!(class(address), expected, "{address}");
        }

        // The class of the IPv4 address inside: NAT64 and IPv4-compatible
        // addresses end in it, 6to4 has it after its first 16 bits.
        for (v4, expected) in [
            ("0.0.0.2", Class::Never(RESERVED)),
            ("203.0.113.10", Class::Public),
            ("10.1.2.3", Class::Private(PRIVATE)),
            ("127.0.0.1", Class::Private(LOOPBACK)),
            ("169.254.169.254", Class::Never(METADATA)),
            ("168.63.129.16", Class::Never(METADATA)),
            ("255.255.255.255", Class::Never(RESERVED)),
        ] {
            let [a, b, c, d] = v4.parse::<Ipv4Addr>().unwrap().octets();
            for address in [
                format!("64:ff9b::{v4}"),
                format!("::{v4}"),
                format!("2002:{a:02x}{b:02x}:{c:02x}{d:02x}::"),
                format!("2002:{a:02x}{b:02x}:{c:02x}{d:02x}:ffff:ffff:ffff:ffff:ffff"),
            ] {
                assert_eq!(class(&address), expected, "{address}");
            }
        }
        for (address, expected) in [
            // `::` and `::1` are themselves, not 0.0.0.0 and 0.0.0.1.
            ("::", Class::Never(UNSPECIFIED)),
            ("::1", Class::Private(LOOPBACK)),
            // The neighbours of ::/96, 64:ff9b::/96 and 2002::/16.
            ("::1:a9fe:a9fe", Class::Public),
            ("64:ff9a:ffff:ffff:ffff:ffff:a9fe:a9fe", Class::Public),
            ("64:ff9b::", Class::Never(UNSPECIFIED)),
            ("64:ff9b::1:a9fe:a9fe", Class::Public),
            ("2001:ffff:a9fe:a9fe::", Class::Public),
            ("2002::", Class::Never(UNSPECIFIED)),
            ("2003:a9fe:a9fe::", Class::Public),
        ] {
            assert_eq!(class(address), expected, "{address}");
        }
    }
}
