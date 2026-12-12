// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
//! Where a Wisp stream may go: name resolution and the destination filter.
//! The gateway sits on a host with private interfaces, so everything that is
//! not a public unicast address is refused, including addresses that embed
//! one (v4-mapped, 6to4, NAT64).
use super::packet::reason;
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Duration,
};

const RESOLVE_TIMEOUT: Duration = Duration::from_secs(5);
/// RFC 1035 limit on a presentation-form name.
const MAX_HOSTNAME: usize = 253;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Policy {
    /// Also allow loopback, private and link-local destinations (tests).
    pub allow_local: bool,
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0                         // "this network"
        || (a == 100 && (b & 0xc0) == 64) // 100.64/10, carrier NAT
        || (a == 192 && b == 0 && ip.octets()[2] == 0) // 192.0.0/24, IETF protocol assignments
        || (a == 198 && (b & 0xfe) == 18) // 198.18/15, benchmarking (the client's fake addresses)
        || a >= 240)                      // 240/4, reserved
}

fn public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    // Addresses that embed an IPv4 address: v4-mapped (::ffff:a.b.c.d),
    // v4-compatible (::a.b.c.d), NAT64 (64:ff9b::/96) and 6to4 (2002::/16).
    if let Some(v4) = ip.to_ipv4() {
        return public_v4(v4);
    }
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return public_v4(Ipv4Addr::from(((s[6] as u32) << 16) | s[7] as u32));
    }
    if s[0] == 0x2002 {
        return public_v4(Ipv4Addr::from(((s[1] as u32) << 16) | s[2] as u32));
    }
    // Unique local fc00::/7, link local fe80::/10, site local fec0::/10,
    // documentation 2001:db8::/32, discard 100::/64.
    !((s[0] & 0xfe00) == 0xfc00
        || (s[0] & 0xffc0) == 0xfe80
        || (s[0] & 0xffc0) == 0xfec0
        || (s[0] == 0x2001 && s[1] == 0xdb8)
        || s[..4] == [0x100, 0, 0, 0])
}

/// A destination the gateway will connect to for a client.
pub(crate) fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => public_v6(ip),
    }
}

impl Policy {
    /// Resolve a CONNECT destination to the addresses to try, or the CLOSE
    /// reason to answer with. All resolved addresses must pass the filter,
    /// so a name mixing public and private answers is refused as a whole.
    pub(super) async fn resolve(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, u8> {
        if port == 0 || host.is_empty() || host.len() > MAX_HOSTNAME || host.bytes().any(|b| b.is_ascii_control()) {
            return Err(reason::INVALID_INFO);
        }
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let addrs: Vec<SocketAddr> = match host.parse::<IpAddr>() {
            Ok(ip) => vec![SocketAddr::new(ip, port)],
            Err(_) => tokio::time::timeout(RESOLVE_TIMEOUT, tokio::net::lookup_host((host, port)))
                .await
                .map_err(|_| reason::TIMEOUT)?
                .map_err(|_| reason::UNREACHABLE)?
                .collect(),
        };
        if addrs.is_empty() {
            return Err(reason::UNREACHABLE);
        }
        if !self.allow_local && !addrs.iter().all(|a| public(a.ip())) {
            return Err(reason::BLOCKED);
        }
        Ok(addrs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn refuses_non_public_destinations() {
        for s in [
            "127.0.0.1", "127.255.255.254", "10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.1.1",
            "169.254.169.254", "0.0.0.0", "0.1.2.3", "100.64.0.1", "100.127.255.255", "192.0.0.1",
            "198.18.0.1", "198.19.255.255", "224.0.0.1", "240.0.0.1", "255.255.255.255",
            "::1", "::", "fe80::1", "fec0::1", "fc00::1", "fd12:3456::1", "ff02::1", "2001:db8::1",
            "100::1", "::ffff:127.0.0.1", "::ffff:10.0.0.1", "::ffff:192.168.0.1", "::7f00:1",
            "64:ff9b::7f00:1", "64:ff9b::a00:1", "2002:7f00:1::", "2002:c0a8:101::",
        ] {
            assert!(!public(ip(s)), "{s} should be refused");
        }
    }

    #[test]
    fn allows_public_destinations() {
        for s in [
            "1.1.1.1", "8.8.8.8", "93.184.216.34", "172.32.0.1", "172.15.255.255", "100.63.255.255",
            "100.128.0.1", "198.17.255.255", "198.20.0.1", "223.255.255.255", "2606:4700:4700::1111",
            "2a00:1450:4001:80b::200e", "::ffff:8.8.8.8", "64:ff9b::808:808", "2002:808:808::",
        ] {
            assert!(public(ip(s)), "{s} should be allowed");
        }
    }

    #[tokio::test]
    async fn resolve_filters_and_validates() {
        let strict = Policy::default();
        assert_eq!(strict.resolve("example.com", 0).await, Err(reason::INVALID_INFO));
        assert_eq!(strict.resolve("", 80).await, Err(reason::INVALID_INFO));
        assert_eq!(strict.resolve(&"a".repeat(254), 80).await, Err(reason::INVALID_INFO));
        assert_eq!(strict.resolve("127.0.0.1", 80).await, Err(reason::BLOCKED));
        assert_eq!(strict.resolve("[::1]", 80).await, Err(reason::BLOCKED));
        assert_eq!(strict.resolve("::ffff:10.0.0.1", 80).await, Err(reason::BLOCKED));
        assert_eq!(
            strict.resolve("1.1.1.1", 53).await,
            Ok(vec![SocketAddr::new(ip("1.1.1.1"), 53)])
        );
        let local = Policy { allow_local: true };
        assert_eq!(
            local.resolve("127.0.0.1", 8080).await,
            Ok(vec![SocketAddr::new(ip("127.0.0.1"), 8080)])
        );
        // A name that cannot exist resolves to nothing.
        assert_eq!(strict.resolve("nonexistent.invalid", 80).await, Err(reason::UNREACHABLE));
    }
}
