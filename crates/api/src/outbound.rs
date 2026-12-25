//! Requests to addresses that people choose: webhooks and log drains.
//!
//! A team's owner chooses where the service connects to, so what a team sets
//! reaches only public addresses over HTTPS: not this machine, its network or
//! a cloud's metadata service. The address is checked as it is connected to,
//! so a name can't change in between, and nothing of the answer is shown but
//! its status. Admins may use any address.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

/// The longest address.
const MAX_URL: usize = 2000;

/// Who may be reached.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reach {
    Anywhere,
    /// Public addresses, over HTTPS.
    Public,
}

impl Reach {
    /// What a team sets, or without one an admin.
    pub fn of(team: Option<i64>) -> Reach {
        if team.is_some() {
            Reach::Public
        } else {
            Reach::Anywhere
        }
    }
}

/// Not of this machine or a network around it.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => v4_public(ip),
        IpAddr::V6(ip) => v6_public(ip),
    }
}

fn v4_public(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let inside = ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b))
        || (a, b, c) == (192, 0, 0)
        || (a == 198 && (b == 18 || b == 19));
    !inside
}

fn v6_public(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    let v4 = |hi: u16, lo: u16| v4_public(Ipv4Addr::from((u32::from(hi) << 16) | u32::from(lo)));
    // An IPv4 address in an IPv6 one: that one counts.
    if let Some(ip) = ip.to_ipv4_mapped() {
        return v4_public(ip);
    }
    match s[0] {
        0x0064 if s[1] == 0xff9b && s[2..6] == [0; 4] => v4(s[6], s[7]),
        0x2002 => v4(s[1], s[2]),
        // Teredo and other special ranges, and documentation.
        0x2001 if s[1] < 0x0200 || s[1] == 0x0db8 => false,
        0x3fff if s[1] < 0x1000 => false,
        first => (0x2000..0x4000).contains(&first),
    }
}

/// Leaves out what isn't public.
#[derive(Debug, Default)]
struct PublicOnly(DefaultResolver);

impl Resolver for PublicOnly {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let all = self.0.resolve(uri, config, timeout)?;
        let mut public = self.empty();
        for addr in all.iter().filter(|a| is_public(a.ip())) {
            public.push(*addr);
        }
        if public.is_empty() {
            return Err(ureq::Error::Other("it leads to a private address".into()));
        }
        Ok(public)
    }
}

/// `url`, if messages can be sent there. Err: why not.
pub fn parse(url: &str, reach: Reach) -> Result<Uri, String> {
    let url = url.trim();
    if url.is_empty() || url.len() > MAX_URL {
        return Err(format!("give an address of at most {MAX_URL} characters"));
    }
    let uri: Uri = url.parse().map_err(|_| "that isn't an address: it starts with https://".to_string())?;
    match uri.scheme_str() {
        Some("https") => {}
        Some("http") if reach == Reach::Anywhere => {}
        Some("http") => return Err("use an https:// address: others could read along".into()),
        _ => return Err("that isn't an address: it starts with https://".into()),
    }
    let Some(host) = uri.host().filter(|h| !h.is_empty()) else { return Err("the address has no name in it".into()) };
    if uri.authority().is_some_and(|a| a.as_str().contains('@')) {
        return Err("leave the user name and password out of the address".into());
    }
    let literal: Option<IpAddr> = host.trim_matches(['[', ']']).parse().ok();
    if reach == Reach::Public && (host.eq_ignore_ascii_case("localhost") || literal.is_some_and(|ip| !is_public(ip))) {
        return Err("a team can only send to a public address; for a private one, ask an admin".into());
    }
    Ok(uri)
}

/// Why something didn't arrive.
#[derive(Debug, PartialEq)]
pub struct Refused {
    /// The answer's status, if there was one.
    pub status: Option<u16>,
    pub why: String,
}

/// Posts JSON to `uri` with these headers too. Blocks.
pub fn post(uri: &Uri, reach: Reach, headers: &[(String, String)], body: &str) -> Result<(), Refused> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        // Through a proxy, that one would look the name up.
        .proxy(if reach == Reach::Public { None } else { ureq::Proxy::try_from_env() })
        .build();
    let agent = match reach {
        Reach::Anywhere => ureq::Agent::new_with_config(config),
        Reach::Public => ureq::Agent::with_parts(config, DefaultConnector::new(), PublicOnly::default()),
    };
    let req = headers.iter().fold(agent.post(uri).header("content-type", "application/json"), |r, (k, v)| r.header(k, v));
    let (status, why) = match req.send(body) {
        Ok(r) if r.status().is_success() => return Ok(()),
        Ok(r) => {
            let s = r.status().as_u16();
            let to = if r.status().is_redirection() { ": use the address it leads to" } else { "" };
            (Some(s), format!("it answered {s}{to}"))
        }
        Err(ureq::Error::Other(e)) => (None, e.to_string()),
        Err(ureq::Error::HostNotFound) => (None, "there is no such name".into()),
        Err(ureq::Error::Timeout(_)) => (None, "it didn't answer within 10 seconds".into()),
        Err(e) => (None, e.to_string()),
    };
    Err(Refused { status, why })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_addresses() {
        for ip in ["8.8.8.8", "93.184.216.34", "2606:4700::1111", "::ffff:8.8.8.8", "64:ff9b::808:808"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "127.0.0.1", "10.0.0.1", "172.20.0.1", "192.168.1.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "192.0.0.192", "198.18.0.1",
            "224.0.0.1", "255.255.255.255", "::1", "::", "fe80::1", "fd00::1", "::ffff:127.0.0.1", "64:ff9b::a00:1", "2002:a00:1::1",
            "2001::1", "2001:db8::1", "ff02::1", "::7f00:1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn a_teams_address_is_public_and_https() {
        for ok in ["https://hooks.slack.com/services/T0/B0/x", "https://alerts.example.com:8443/a?b=c", "https://8.8.8.8/"] {
            assert!(parse(ok, Reach::Public).is_ok(), "{ok}");
        }
        for bad in [
            "", "hooks.slack.com/x", "ftp://example.com/", "http://example.com/", "https://", "https://me:pw@example.com/", "https://127.0.0.1/",
            "https://[::1]/", "https://localhost/", "https://169.254.169.254/latest",
        ] {
            assert!(parse(bad, Reach::Public).is_err(), "{bad}");
        }
        assert!(parse("http://10.0.0.5:9000/hook", Reach::Anywhere).is_ok());
    }

    #[test]
    fn a_name_that_leads_inside_is_refused() {
        // Every system knows localhost; a name anyone registers can lead there too.
        let uri: Uri = "https://localhost:9/".parse().unwrap();
        assert_eq!(post(&uri, Reach::Public, &[], "{}").unwrap_err().why, "it leads to a private address");
        assert!(!post(&uri, Reach::Anywhere, &[], "{}").unwrap_err().why.contains("private"));
    }
}
