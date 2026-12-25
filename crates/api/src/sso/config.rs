/// The services people may sign in with.
#[derive(Clone, Default)]
pub struct SsoConfig {
    pub providers: Vec<Provider>,
}

#[derive(Clone)]
pub struct Provider {
    /// In addresses: `github`, `google` or `oidc`.
    pub id: &'static str,
    /// On its button.
    pub name: String,
    pub client_id: String,
    pub client_secret: String,
    pub kind: Kind,
}

#[derive(Clone)]
pub enum Kind {
    /// Not OpenID Connect: its own API says who someone is.
    GitHub { site: String, api: String },
    /// Everything else is in its discovery document.
    Oidc { issuer: String },
}

impl Provider {
    /// Who vouches for the identities, in the database.
    pub fn issuer(&self) -> &str {
        match &self.kind {
            Kind::GitHub { site, .. } => site,
            Kind::Oidc { issuer } => issuer,
        }
    }
}

/// `https://`, or `http://` to this machine, for trying a provider out.
pub(super) fn private(url: &str) -> bool {
    let local = ["http://127.0.0.1", "http://localhost", "http://[::1]"];
    let at_end = |rest: &str| rest.is_empty() || rest.starts_with([':', '/']);
    url.starts_with("https://") || local.iter().any(|l| url.strip_prefix(l).is_some_and(at_end))
}

impl SsoConfig {
    pub fn from_env() -> Result<SsoConfig, String> {
        SsoConfig::from(|name| std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()))
    }

    fn from(var: impl Fn(&str) -> Option<String>) -> Result<SsoConfig, String> {
        let client = |prefix: &str| {
            let (id, secret) = (format!("{prefix}_CLIENT_ID"), format!("{prefix}_CLIENT_SECRET"));
            match (var(&id), var(&secret)) {
                (Some(i), Some(s)) => Ok(Some((i, s))),
                (None, None) => Ok(None),
                (Some(_), None) => Err(format!("{id} is set, so {secret} must be too")),
                (None, Some(_)) => Err(format!("{secret} is set, so {id} must be too")),
            }
        };
        let mut providers = Vec::new();
        if let Some((client_id, client_secret)) = client("API_GITHUB")? {
            let kind = Kind::GitHub { site: "https://github.com".into(), api: "https://api.github.com".into() };
            providers.push(Provider { id: "github", name: "GitHub".into(), client_id, client_secret, kind });
        }
        if let Some((client_id, client_secret)) = client("API_GOOGLE")? {
            let kind = Kind::Oidc { issuer: "https://accounts.google.com".into() };
            providers.push(Provider { id: "google", name: "Google".into(), client_id, client_secret, kind });
        }
        match (client("API_OIDC")?, var("API_OIDC_ISSUER")) {
            (Some((client_id, client_secret)), Some(issuer)) => {
                if !private(&issuer) {
                    return Err(format!("API_OIDC_ISSUER={issuer:?} must start with https://"));
                }
                let name = var("API_OIDC_NAME").unwrap_or_else(|| "SSO".into());
                providers.push(Provider { id: "oidc", name, client_id, client_secret, kind: Kind::Oidc { issuer } });
            }
            (None, None) => {}
            (Some(_), None) => return Err("API_OIDC_CLIENT_ID is set, so API_OIDC_ISSUER must be too".into()),
            (None, Some(_)) => return Err("API_OIDC_ISSUER is set, so API_OIDC_CLIENT_ID and API_OIDC_CLIENT_SECRET must be too".into()),
        }
        Ok(SsoConfig { providers })
    }

    /// For the startup log; never a secret.
    pub fn describe(&self) -> String {
        match self.providers.is_empty() {
            true => "passwords only".into(),
            false => format!("passwords, {}", self.providers.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_environment() {
        let read = |vars: &[(&str, &str)]| {
            let vars: Vec<_> = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            SsoConfig::from(|n| vars.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone())).map(|c| c.describe())
        };
        assert_eq!(read(&[]).unwrap(), "passwords only");
        let github = [("API_GITHUB_CLIENT_ID", "a"), ("API_GITHUB_CLIENT_SECRET", "b")];
        assert_eq!(read(&github).unwrap(), "passwords, GitHub");
        assert!(read(&github[..1]).unwrap_err().contains("API_GITHUB_CLIENT_SECRET must be"));
        let oidc = |issuer| read(&[("API_OIDC_CLIENT_ID", "a"), ("API_OIDC_CLIENT_SECRET", "b"), ("API_OIDC_ISSUER", issuer), ("API_OIDC_NAME", "Acme")]);
        assert_eq!(oidc("https://id.example.com").unwrap(), "passwords, Acme");
        assert_eq!(oidc("http://localhost:9000/realm").unwrap(), "passwords, Acme");
        assert!(oidc("http://id.example.com").is_err() && oidc("http://localhost.example.com").is_err());
        assert!(read(&[("API_OIDC_ISSUER", "https://id.example.com")]).is_err());
    }
}
