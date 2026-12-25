//! Who sent a request: the connection's address, or, when that's a proxy we
//! trust, the address it says it got the request from.

use std::net::IpAddr;
use std::str::FromStr;

use hyper::HeaderMap;

/// Proxies whose `X-Forwarded-For` counts: this machine, and the addresses
/// and networks in RUNTIME_TRUSTED_PROXIES.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrustedProxies(Vec<(IpAddr, u8)>);

impl FromStr for TrustedProxies {
    type Err = String;

    /// `10.0.0.5,192.168.0.0/16,2001:db8::/32`
    fn from_str(s: &str) -> Result<Self, String> {
        let mut nets = Vec::new();
        for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let bad = || format!("{part:?} is not an address or a network like 10.0.0.0/8");
            let (ip, len) = part.split_once('/').map_or((part, None), |(ip, len)| (ip, Some(len)));
            let ip: IpAddr = ip.parse().map_err(|_| bad())?;
            let max = if ip.is_ipv4() { 32 } else { 128 };
            let len = match len {
                Some(l) => l.parse().ok().filter(|l| *l <= max).ok_or_else(bad)?,
                None => max,
            };
            nets.push((ip, len));
        }
        Ok(TrustedProxies(nets))
    }
}

impl TrustedProxies {
    fn trusts(&self, ip: IpAddr) -> bool {
        ip.is_loopback()
            || self.0.iter().any(|(net, len)| match (net, ip) {
                (IpAddr::V4(n), IpAddr::V4(i)) => (u32::from(*n) ^ u32::from(i)).checked_shr(32 - *len as u32).unwrap_or(0) == 0,
                (IpAddr::V6(n), IpAddr::V6(i)) => (u128::from(*n) ^ u128::from(i)).checked_shr(128 - *len as u32).unwrap_or(0) == 0,
                _ => false,
            })
    }

    /// The client's address. Each proxy adds the address it got the request
    /// from at the end of `X-Forwarded-For`, so this reads it from the end and
    /// stops at the first address that isn't a trusted proxy: what's before
    /// it, that client may have made up.
    pub fn client(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        let mut client = peer.to_canonical();
        let values = headers.get_all("x-forwarded-for");
        let mut hops = values.iter().rev().flat_map(|v| v.to_str().unwrap_or("").rsplit(','));
        while self.trusts(client) {
            let Some(ip) = hops.next().and_then(|h| h.trim().parse::<IpAddr>().ok()) else { break };
            client = ip.to_canonical();
        }
        client
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(trusted: &str, peer: &str, forwarded: &[&str]) -> String {
        let mut h = HeaderMap::new();
        for f in forwarded {
            h.append("x-forwarded-for", f.parse().unwrap());
        }
        trusted.parse::<TrustedProxies>().unwrap().client(peer.parse().unwrap(), &h).to_string()
    }

    #[test]
    fn a_proxy_on_this_machine_names_the_client() {
        assert_eq!(client("", "127.0.0.1", &["203.0.113.9"]), "203.0.113.9");
        assert_eq!(client("", "::1", &["2001:db8::7"]), "2001:db8::7");
        assert_eq!(client("", "::ffff:127.0.0.1", &["203.0.113.9"]), "203.0.113.9");
        // What the client sent itself comes first and doesn't count.
        assert_eq!(client("", "127.0.0.1", &["1.2.3.4, 203.0.113.9"]), "203.0.113.9");
        assert_eq!(client("", "127.0.0.1", &["1.2.3.4", "203.0.113.9"]), "203.0.113.9");
        // No proxy, or one that says nothing useful.
        assert_eq!(client("", "127.0.0.1", &[]), "127.0.0.1");
        assert_eq!(client("", "127.0.0.1", &["1.2.3.4, unknown"]), "127.0.0.1");
    }

    #[test]
    fn others_are_not_believed() {
        assert_eq!(client("", "198.51.100.1", &["203.0.113.9"]), "198.51.100.1");
        assert_eq!(client("10.0.0.0/8", "198.51.100.1", &["203.0.113.9"]), "198.51.100.1");
    }

    #[test]
    fn trusted_proxies_are_passed_over() {
        let chain = &["1.2.3.4, 203.0.113.9, 10.1.2.3"];
        assert_eq!(client("10.0.0.0/8", "127.0.0.1", chain), "203.0.113.9");
        assert_eq!(client("", "127.0.0.1", chain), "10.1.2.3");
        assert_eq!(client("10.1.2.3, 2001:db8::/32", "2001:db8::1", chain), "203.0.113.9");
        assert_eq!(client("0.0.0.0/0", "198.51.100.1", &["203.0.113.9"]), "203.0.113.9");
    }

    #[test]
    fn mistakes_in_the_setting_are_told() {
        for bad in ["caddy", "10.0.0.0/33", "10.0.0.0/x", "::/129"] {
            assert!(bad.parse::<TrustedProxies>().is_err(), "{bad}");
        }
    }
}
