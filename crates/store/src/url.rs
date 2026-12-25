//! Where apps are reached from outside: a pattern like
//! `https://{app}.dod.run`, set once for a node (`RUNTIME_PUBLIC_URL`) and
//! for the deploy service (`API_APP_URL`). Each app learns its own address
//! from it, so nobody writes a hostname into an app's settings.

/// A parsed `scheme://host[:port]` pattern with `{app}` in the host.
#[derive(Clone, Debug, PartialEq)]
pub struct AppUrls {
    scheme: String,
    host: String,
    port: u16,
}

/// One app's public address.
#[derive(Clone, Debug, PartialEq)]
pub struct AppAddr {
    /// `https://shop.dod.run` (no port when it's the scheme's default).
    pub url: String,
    pub scheme: String,
    pub host: String,
    pub port: u16,
}

impl AppUrls {
    pub fn parse(pattern: &str) -> Result<AppUrls, String> {
        let bad = |why: &str| format!("{pattern:?}: {why} (want e.g. https://{{app}}.example.com)");
        let (scheme, rest) = pattern.split_once("://").ok_or_else(|| bad("no scheme"))?;
        let default_port = match scheme {
            "http" => 80,
            "https" => 443,
            _ => return Err(bad("the scheme must be http or https")),
        };
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        if rest.contains('/') {
            return Err(bad("no path allowed"));
        }
        let (host, port) = match rest.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().map_err(|_| bad("the port is not a number"))?),
            None => (rest, default_port),
        };
        if host.matches("{app}").count() != 1 {
            return Err(bad("the host needs {app} once"));
        }
        Ok(AppUrls { scheme: scheme.into(), host: host.into(), port })
    }

    pub fn for_app(&self, app: &str) -> AppAddr {
        let host = self.host.replace("{app}", app);
        let default = matches!((self.scheme.as_str(), self.port), ("http", 80) | ("https", 443));
        let url = if default {
            format!("{}://{host}", self.scheme)
        } else {
            format!("{}://{host}:{}", self.scheme, self.port)
        };
        AppAddr { url, scheme: self.scheme.clone(), host, port: self.port }
    }

    /// The address of an app's own domain: over HTTPS, except on a machine
    /// for local use (`{app}.localhost`), which has no certificates.
    pub fn for_domain(&self, domain: &str) -> AppAddr {
        let u = match self.host.ends_with(".localhost") {
            true => self.clone(),
            false => AppUrls { scheme: "https".into(), port: 443, host: String::new() },
        };
        AppUrls { host: "{app}".into(), ..u }.for_app(domain)
    }

    /// The pattern as given, for logs.
    pub fn pattern(&self) -> String {
        AppUrls { host: self.host.clone(), ..self.clone() }.for_app("{app}").url
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_addresses() {
        let u = AppUrls::parse("https://{app}.dod.run").unwrap();
        let a = u.for_app("shop");
        assert_eq!((a.url.as_str(), a.host.as_str(), a.port, a.scheme.as_str()), ("https://shop.dod.run", "shop.dod.run", 443, "https"));
        let a = AppUrls::parse("http://{app}.localhost:8090/").unwrap().for_app("chat");
        assert_eq!((a.url.as_str(), a.port), ("http://chat.localhost:8090", 8090));
        assert_eq!(u.pattern(), "https://{app}.dod.run");
        let own = |p: &str| AppUrls::parse(p).unwrap().for_domain("www.shop.com").url;
        assert_eq!(own("http://{app}.203.0.113.7.sslip.io"), "https://www.shop.com");
        assert_eq!(own("http://{app}.localhost:8080"), "http://www.shop.com:8080");
        for bad in ["{app}.dod.run", "ftp://{app}.x", "https://dod.run", "https://{app}.x/api", "https://{app}.x:http"] {
            assert!(AppUrls::parse(bad).is_err(), "{bad}");
        }
    }
}
