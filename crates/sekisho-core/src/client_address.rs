//! A client's address (D277), for limits per address. `X-Forwarded-For` is
//! whatever the client wrote, except for what proxies the operator trusts
//! appended to it.

use std::net::{IpAddr, Ipv6Addr};

use ipnet::IpNet;

/// The address of the client behind `peer`, the connection's own address.
///
/// `forwarded_for` holds the request's `X-Forwarded-For` header lines in
/// order. They count only when `peer` is trusted. They are read from the
/// right, past trusted addresses, to the first other one. A value that
/// isn't an address ends the search at the last good one.
pub fn client_address(peer: IpAddr, forwarded_for: &[&str], trusted: &[IpNet]) -> IpAddr {
    let is_trusted = |ip: &IpAddr| trusted.iter().any(|net| net.contains(ip));
    let mut client = peer.to_canonical();
    let mut values = forwarded_for.iter().rev().flat_map(|line| line.rsplit(','));
    while is_trusted(&client) {
        let Some(next) = values.next().and_then(|v| v.trim().parse::<IpAddr>().ok()) else {
            break;
        };
        client = next.to_canonical();
    }
    client
}

/// The address one client counts as, where clients are limited (D404) or
/// their refusals collapse (D359): an IPv6 address's /64, since one machine
/// often has a whole one to choose from. Several machines can share a /64
/// too (a LAN, or `fe80::/64`), and then count as one. An IPv4-mapped address
/// is its IPv4 address first: they all share one /64.
pub fn one_client(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from_bits(v6.to_bits() & (!0 << 64))),
        v4 => v4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(peer: &str, forwarded: &[&str], trusted: &[&str]) -> String {
        let trusted: Vec<IpNet> = trusted.iter().map(|t| t.parse().unwrap()).collect();
        client_address(peer.parse().unwrap(), forwarded, &trusted).to_string()
    }

    const PROXIES: &[&str] = &["10.0.0.0/8", "fd00::/8"];

    #[test]
    fn without_a_trusted_proxy_the_header_is_ignored() {
        assert_eq!(address("10.0.0.1", &["1.2.3.4"], &[]), "10.0.0.1");
        assert_eq!(address("203.0.113.9", &["1.2.3.4"], PROXIES), "203.0.113.9");
    }

    #[test]
    fn behind_one_proxy_or_two() {
        assert_eq!(
            address("10.0.0.1", &["203.0.113.9"], PROXIES),
            "203.0.113.9"
        );
        assert_eq!(
            address("10.0.0.1", &["203.0.113.9, 10.0.0.2"], PROXIES),
            "203.0.113.9"
        );
        // Each proxy may add a header line of its own.
        assert_eq!(
            address("10.0.0.1", &["203.0.113.9", "10.0.0.2"], PROXIES),
            "203.0.113.9"
        );
    }

    #[test]
    fn a_faked_first_value_is_never_reached() {
        assert_eq!(
            address("10.0.0.1", &["6.6.6.6, 203.0.113.9"], PROXIES),
            "203.0.113.9"
        );
    }

    #[test]
    fn no_header_or_a_bad_value() {
        assert_eq!(address("10.0.0.1", &[], PROXIES), "10.0.0.1");
        assert_eq!(address("10.0.0.1", &["unknown"], PROXIES), "10.0.0.1");
        assert_eq!(
            address("10.0.0.1", &["1.2.3.4, junk, 10.0.0.2"], PROXIES),
            "10.0.0.2"
        );
        assert_eq!(address("10.0.0.1", &["10.0.0.2"], PROXIES), "10.0.0.2");
    }

    #[test]
    fn a_64_is_one_client_and_an_ipv4_address_is_its_own() {
        let client = |ip: &str| one_client(ip.parse().unwrap()).to_string();
        assert_eq!(client("2001:db8:0:1:2:3:4:5"), "2001:db8:0:1::");
        assert_eq!(client("2001:db8:0:2::1"), "2001:db8:0:2::");
        assert_eq!(client("203.0.113.9"), "203.0.113.9");
        assert_eq!(client("::ffff:203.0.113.9"), "203.0.113.9");
    }

    #[test]
    fn ipv6_and_ipv4_mapped() {
        assert_eq!(address("fd00::1", &["2001:db8::7"], PROXIES), "2001:db8::7");
        // A dual-stack listener names an IPv4 proxy `::ffff:10.0.0.1`.
        assert_eq!(
            address("::ffff:10.0.0.1", &["203.0.113.9"], PROXIES),
            "203.0.113.9"
        );
    }
}
