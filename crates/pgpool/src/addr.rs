//! Which addresses the node may connect to for an app's database.
//!
//! An app names its database's host itself, so without a check the node
//! would connect anywhere on its behalf, even for an app with `network =
//! false`: the cloud's metadata service, or services on the private network.
//! The node resolves the host once, checks every address, and connects to a
//! checked address (so a name can't resolve differently in between).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// Why an address is refused, or None if it may be used.
pub fn refused(ip: IpAddr, allow_private: bool) -> Option<&'static str> {
    let ip = match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
        v4 => v4,
    };
    match ip {
        IpAddr::V4(v4) => {
            if v4.is_unspecified() || v4.is_broadcast() || v4.is_multicast() {
                Some("not a host address")
            } else if v4.is_link_local() || v4 == Ipv4Addr::new(100, 100, 100, 200) {
                // 169.254.169.254 and Alibaba's 100.100.100.200: cloud metadata.
                Some("a link-local or cloud metadata address, never allowed")
            } else if !allow_private && (v4.is_loopback() || v4.is_private() || is_shared(v4)) {
                Some("a private or loopback address: allow them with RUNTIME_PG_ALLOW_PRIVATE=true")
            } else {
                None
            }
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments();
            if v6.is_unspecified() || v6.is_multicast() {
                Some("not a host address")
            } else if (seg[0] & 0xffc0) == 0xfe80 || v6 == Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254) {
                Some("a link-local or cloud metadata address, never allowed")
            } else if !allow_private && (v6.is_loopback() || (seg[0] & 0xfe00) == 0xfc00) {
                Some("a private or loopback address: allow them with RUNTIME_PG_ALLOW_PRIVATE=true")
            } else {
                None
            }
        }
    }
}

/// 100.64.0.0/10, carrier-grade NAT (and Tailscale).
fn is_shared(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    o[0] == 100 && (o[1] & 0xc0) == 64
}

/// The addresses of `host` the node may connect to. An error says why none.
pub async fn resolve(host: &str, port: u16, allow_private: bool) -> Result<Vec<SocketAddr>, String> {
    let all: Vec<SocketAddr> =
        tokio::net::lookup_host((host, port)).await.map_err(|e| format!("can't resolve {host}: {e}"))?.collect();
    let mut why = None;
    let ok: Vec<SocketAddr> = all
        .into_iter()
        .filter(|a| match refused(a.ip(), allow_private) {
            Some(w) => {
                why = Some((a.ip(), w));
                false
            }
            None => true,
        })
        .collect();
    match (ok.is_empty(), why) {
        (false, _) => Ok(ok),
        (true, Some((ip, w))) => Err(format!("{host} is {ip}, {w}")),
        (true, None) => Err(format!("{host} has no address")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn metadata_and_link_local_are_never_allowed() {
        for a in ["169.254.169.254", "100.100.100.200", "fe80::1", "fd00:ec2::254", "::ffff:169.254.169.254", "0.0.0.0", "224.0.0.1"] {
            assert!(refused(ip(a), true).is_some(), "{a}");
        }
    }

    #[test]
    fn private_needs_opting_in() {
        for a in ["127.0.0.1", "10.1.2.3", "172.20.0.5", "192.168.1.10", "100.64.0.1", "::1", "fd12::5", "::ffff:10.0.0.1"] {
            assert!(refused(ip(a), false).is_some(), "{a}");
            assert!(refused(ip(a), true).is_none(), "{a}");
        }
    }

    #[test]
    fn public_is_allowed() {
        for a in ["203.0.113.9", "8.8.8.8", "2606:4700::1111", "100.128.0.1"] {
            assert!(refused(ip(a), false).is_none(), "{a}");
        }
    }
}
