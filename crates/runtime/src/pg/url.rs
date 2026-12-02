//! A Postgres connection URL, as an app's secret holds it:
//! `postgres://user:password@host:5432/database?sslmode=verify-full`.
//!
//! Errors never repeat the URL, since it holds a password.

use std::path::PathBuf;

use percent_encoding::percent_decode_str;

/// How the node talks TLS to the database.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tls {
    /// No TLS (`sslmode=disable`): only for a database on a private network.
    Disable,
    /// TLS, without checking the certificate (`sslmode=require`).
    Require,
    /// TLS, and the certificate must be valid for the host (the default, and
    /// `sslmode=verify-full` / `verify-ca`).
    VerifyFull,
}

#[derive(Clone, PartialEq)]
pub struct DbUrl {
    pub user: String,
    pub password: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub tls: Tls,
    /// `sslrootcert`: a CA file on the node, for databases whose certificate
    /// isn't from a public CA (AWS RDS, a private CA).
    pub root_cert: Option<PathBuf>,
}

/// Never shows the password.
impl std::fmt::Debug for DbUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.describe())
    }
}

impl DbUrl {
    /// `binding` names the variable in errors.
    pub fn parse(binding: &str, s: &str) -> Result<DbUrl, String> {
        let bad = |why: &str| format!("postgres {binding}: {why}");
        let rest = s
            .trim()
            .strip_prefix("postgres://")
            .or_else(|| s.trim().strip_prefix("postgresql://"))
            .ok_or_else(|| bad("its URL must start with postgres:// (the value isn't shown, it may hold a password)"))?;
        let (main, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (authority, path) = main.split_once('/').unwrap_or((main, ""));
        let (userinfo, hostport) = authority.rsplit_once('@').unwrap_or(("", authority));
        let (user, password) = userinfo.split_once(':').unwrap_or((userinfo, ""));
        let decode = |v: &str| percent_decode_str(v).decode_utf8().map(|c| c.into_owned()).map_err(|_| bad("its URL isn't valid UTF-8"));
        let (host, port) = if let Some(h) = hostport.strip_prefix('[') {
            let (h, after) = h.split_once(']').ok_or_else(|| bad("an IPv6 host needs a closing ]"))?;
            (h.to_string(), after.strip_prefix(':'))
        } else {
            match hostport.rsplit_once(':') {
                Some((h, p)) => (h.to_string(), Some(p)),
                None => (hostport.to_string(), None),
            }
        };
        if host.is_empty() {
            return Err(bad("its URL has no host (a Unix socket can't be pooled)"));
        }
        let port = match port {
            None | Some("") => 5432,
            Some(p) => p.parse().map_err(|_| bad("its port isn't a number"))?,
        };
        let user = decode(user)?;
        if user.is_empty() {
            return Err(bad("its URL has no user"));
        }
        let database = match decode(path)? {
            d if d.is_empty() => user.clone(),
            d => d,
        };
        let mut url = DbUrl { user, password: decode(password)?, host, port, database, tls: Tls::VerifyFull, root_cert: None };
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let v = decode(v)?;
            match k {
                "sslmode" => {
                    url.tls = match v.as_str() {
                        "disable" => Tls::Disable,
                        "require" => Tls::Require,
                        "verify-full" | "verify-ca" => Tls::VerifyFull,
                        // The node never falls back to an unencrypted connection on its own.
                        "prefer" | "allow" => {
                            return Err(bad(&format!(
                                "sslmode={v} isn't supported: the node always uses TLS unless sslmode=disable"
                            )))
                        }
                        other => return Err(bad(&format!("unknown sslmode {other:?}"))),
                    }
                }
                "sslrootcert" => url.root_cert = Some(PathBuf::from(v)),
                // The node sets these itself.
                "application_name" | "connect_timeout" => {}
                other => return Err(bad(&format!("the URL option {other:?} isn't supported"))),
            }
        }
        Ok(url)
    }

    /// `user@host:5432/database`, for logs.
    pub fn describe(&self) -> String {
        format!("{}@{}:{}/{}", self.user, self.host, self.port, self.database)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_full_url() {
        let u = DbUrl::parse("DB", "postgres://shop:p%40ss:w@db.example.com:6543/orders?sslmode=require").unwrap();
        assert_eq!((u.user.as_str(), u.password.as_str()), ("shop", "p@ss:w"));
        assert_eq!((u.host.as_str(), u.port, u.database.as_str()), ("db.example.com", 6543, "orders"));
        assert_eq!(u.tls, Tls::Require);
        assert_eq!(format!("{u:?}"), "shop@db.example.com:6543/orders");
    }

    #[test]
    fn defaults() {
        let u = DbUrl::parse("DB", "postgresql://shop@10.0.0.5").unwrap();
        assert_eq!((u.port, u.database.as_str(), u.tls), (5432, "shop", Tls::VerifyFull));
        let u = DbUrl::parse("DB", "postgres://a:b@[::1]:5433/x?sslmode=disable&sslrootcert=/etc/ca.pem").unwrap();
        assert_eq!((u.host.as_str(), u.port, u.tls), ("::1", 5433, Tls::Disable));
        assert_eq!(u.root_cert, Some(PathBuf::from("/etc/ca.pem")));
    }

    #[test]
    fn refuses_what_it_cant_do_safely_without_showing_the_password() {
        for bad in [
            "mysql://a:secret@h/d",
            "postgres://a:secret@/d",
            "postgres://:secret@h/d",
            "postgres://a:secret@h/d?sslmode=prefer",
            "postgres://a:secret@h/d?options=-c",
            "postgres://a:secret@h:x/d",
        ] {
            let e = DbUrl::parse("DB", bad).unwrap_err();
            assert!(!e.contains("secret"), "{e}");
            assert!(e.starts_with("postgres DB: "), "{e}");
        }
    }
}
