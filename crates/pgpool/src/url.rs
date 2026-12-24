//! A Postgres connection URL, as an app's secret holds it:
//! `postgres://user:password@host:5432/database?sslmode=verify-full`.
//! Hosted databases' strings work as given, like Neon's
//! `...?sslmode=require&channel_binding=require`.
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

/// Whether the login is tied to the TLS connection (SCRAM-SHA-256-PLUS with
/// `tls-server-end-point`), so a man in the middle can't relay it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    /// Never (`channel_binding=disable`).
    Disable,
    /// When the database offers it over TLS (the default, as in libpq).
    Prefer,
    /// Always: the login fails if it can't be bound (`channel_binding=require`).
    Require,
}

#[derive(Clone, PartialEq)]
pub struct DbUrl {
    pub user: String,
    pub password: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub tls: Tls,
    pub binding: Binding,
    /// `sslrootcert`: a CA file in the node's folder of them
    /// (`RUNTIME_PG_CA_DIR`), for databases whose certificate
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
        let mut url = DbUrl { user, password: decode(password)?, host, port, database, tls: Tls::VerifyFull, binding: Binding::Prefer, root_cert: None };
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
                "channel_binding" => {
                    url.binding = match v.as_str() {
                        "disable" => Binding::Disable,
                        "prefer" => Binding::Prefer,
                        "require" => Binding::Require,
                        other => return Err(bad(&format!("unknown channel_binding {other:?}"))),
                    }
                }
                "sslrootcert" => url.root_cert = Some(PathBuf::from(v)),
                // The node sets these itself.
                "application_name" | "connect_timeout" => {}
                other => return Err(bad(&format!("the URL option {other:?} isn't supported"))),
            }
        }
        if url.binding == Binding::Require && url.tls == Tls::Disable {
            return Err(bad("channel_binding=require needs TLS: drop sslmode=disable"));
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
    fn takes_neons_connection_string_as_given() {
        let u = DbUrl::parse(
            "DB",
            "postgresql://neondb_owner:npg_secret@ep-cool-name-a1b2c3.eu-central-1.aws.neon.tech/neondb?sslmode=require&channel_binding=require",
        )
        .unwrap();
        assert_eq!((u.host.as_str(), u.database.as_str()), ("ep-cool-name-a1b2c3.eu-central-1.aws.neon.tech", "neondb"));
        assert_eq!((u.tls, u.binding), (Tls::Require, Binding::Require));
        let u = DbUrl::parse("DB", "postgres://a@h/d?channel_binding=disable").unwrap();
        assert_eq!(u.binding, Binding::Disable);
        assert_eq!(DbUrl::parse("DB", "postgres://a@h/d").unwrap().binding, Binding::Prefer);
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
            "postgres://a:secret@h/d?channel_binding=maybe",
            "postgres://a:secret@h/d?sslmode=disable&channel_binding=require",
        ] {
            let e = DbUrl::parse("DB", bad).unwrap_err();
            assert!(!e.contains("secret"), "{e}");
            assert!(e.starts_with("postgres DB: "), "{e}");
        }
    }
}
