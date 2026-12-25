use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder};
use store::url::AppUrls;

use super::caddy::{caddyfile, Caddy, Plan};
use super::certificate;
use super::model::{DomainsDto, HttpsStatus, UpdateDomains};
use crate::settings as repo;
use crate::audit::{self, Event};
use crate::auth::AuthUser;
use crate::entity::app_domain;
use crate::error::{blocking, ApiError, ApiResult};
use crate::site::Site;

const CONSOLE: &str = "console_domain";
const APPS: &str = "apps_domain";
const EMAIL: &str = "acme_email";
/// "1" once HTTPS worked for the console's domain.
const READY: &str = "console_https";

/// How long a domain check's token is good for.
const CHECK_FOR: Duration = Duration::from_secs(60);
/// After a console domain is set: how often its certificate is checked.
const VERIFY_EVERY: Duration = Duration::from_secs(5);
/// After [`VERIFY_FOR`]: less often, until it works or the domain changes.
const VERIFY_FOR: Duration = Duration::from_secs(300);
const VERIFY_SLOWLY: Duration = Duration::from_secs(60);

/// How this server's ports 80 and 443 are served: by the installer's
/// settings.
#[derive(Clone, Debug, Default)]
pub struct DomainConfig {
    /// `API_CADDY_ADMIN`: Caddy's admin socket. None: no Caddy, and domains
    /// can't be set here.
    pub caddy_admin: Option<PathBuf>,
    /// `API_PUBLIC_IP`, for the DNS records to show.
    pub public_ip: Option<String>,
    /// The service and the node, where Caddy sends requests.
    pub api_addr: String,
    pub node_addr: String,
    /// `API_PUBLIC_URL` and `API_APP_URL`: where things are reached without
    /// domains (the server's IP).
    pub public_url: String,
    pub app_url: Option<AppUrls>,
    /// For trying it out without the internet (`API_CADDY_LOCAL_CERTS`),
    /// and on other ports (`API_CADDY_HTTP_PORT`, `API_CADDY_HTTPS_PORT`).
    pub local_certs: bool,
    pub http_port: u16,
    pub https_port: u16,
}

#[derive(Default)]
struct Https {
    /// Which check of the console's certificate runs: a newer one ends the
    /// one before.
    check: u64,
    error: Option<String>,
}

#[derive(Clone)]
pub struct DomainService {
    db: DatabaseConnection,
    site: Site,
    cfg: Arc<DomainConfig>,
    /// Domain checks in progress: token -> when it was made.
    checks: Arc<Mutex<HashMap<String, Instant>>>,
    https: Arc<Mutex<Https>>,
    /// One change of Caddy's configuration at a time.
    applying: Arc<tokio::sync::Mutex<()>>,
}

/// What's saved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saved {
    console: Option<String>,
    apps: Option<String>,
    email: Option<String>,
    ready: bool,
}

/// `Deploy.Example.com.` -> `deploy.example.com`, if it's a domain name
/// (not an IP, at least two labels). `what` names it in errors.
pub fn normalize_domain(what: &str, input: &str) -> ApiResult<Option<String>> {
    let d = input.trim().trim_end_matches('.').to_lowercase();
    if d.is_empty() {
        return Ok(None);
    }
    let bad = |why: &str| Err(ApiError::BadRequest(format!("{what} {input:?}: {why}")));
    if d.contains("://") || d.contains('/') {
        return bad("just the name, like example.com, without https:// or a path");
    }
    let labels: Vec<&str> = d.split('.').collect();
    let label_ok = |l: &&str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    if d.len() > 253 || labels.len() < 2 || !labels.iter().all(label_ok) {
        return bad("not a domain name");
    }
    if labels.last().is_some_and(|t| t.bytes().all(|b| b.is_ascii_digit())) {
        return bad("an IP address, not a domain name");
    }
    Ok(Some(d))
}

fn normalize_email(input: &str) -> ApiResult<Option<String>> {
    let e = input.trim();
    if e.is_empty() {
        return Ok(None);
    }
    let ok = e.len() <= 254
        && e.split_once('@').is_some_and(|(l, d)| !l.is_empty() && d.contains('.'))
        && e.chars().all(|c| c.is_ascii_graphic() && !"{}\"'\\".contains(c));
    if ok {
        Ok(Some(e.to_string()))
    } else {
        Err(ApiError::BadRequest(format!("{input:?} is not an email address")))
    }
}

fn random_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).expect("the OS random number generator failed");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `http://{app}.203.0.113.7.sslip.io` -> `*.203.0.113.7.sslip.io`: apps
/// over plain HTTP on port 80, which Caddy then passes to the node.
fn plain_apps(u: &AppUrls) -> Option<String> {
    let p = u.pattern();
    let host = p.strip_prefix("http://")?.strip_prefix("{app}.")?;
    (!host.contains(':') && !host.contains('{')).then(|| format!("*.{host}"))
}

impl DomainService {
    pub fn new(db: DatabaseConnection, site: Site, cfg: DomainConfig) -> DomainService {
        DomainService {
            db,
            site,
            cfg: Arc::new(cfg),
            checks: Default::default(),
            https: Default::default(),
            applying: Default::default(),
        }
    }

    pub fn with_config(mut self, cfg: DomainConfig) -> DomainService {
        self.cfg = Arc::new(cfg);
        self
    }

    pub fn managed(&self) -> bool {
        self.cfg.caddy_admin.is_some()
    }

    /// The server's public IP, if it's known.
    pub fn public_ip(&self) -> Option<String> {
        self.cfg.public_ip.clone()
    }

    /// Whether `domain` is for the console or for apps by their id, so no app
    /// can have it as its own.
    pub async fn is_ours(&self, domain: &str) -> ApiResult<bool> {
        let s = self.saved().await?;
        let public = self.site.public_url();
        let console = public.split("://").last().unwrap_or_default().split([':', '/']).next().unwrap_or_default().to_string();
        let under = |parent: &str| domain == parent || domain.ends_with(&format!(".{parent}"));
        let apps = [self.site.app_url(), self.cfg.app_url.clone()].into_iter().flatten().map(|u| u.for_app("app").host);
        Ok(s.console.as_deref() == Some(domain)
            || console == domain
            || s.apps.as_deref().is_some_and(under)
            || apps.into_iter().any(|h| h.strip_prefix("app.").is_some_and(under)))
    }

    /// The domains that apps have as their own.
    async fn own_domains(&self) -> ApiResult<Vec<String>> {
        let has = app_domain::Entity::find().filter(app_domain::Column::Checked.eq(true)).order_by_asc(app_domain::Column::Domain);
        Ok(has.all(&self.db).await?.into_iter().map(|d| d.domain).collect())
    }

    async fn saved(&self) -> ApiResult<Saved> {
        Ok(Saved {
            console: repo::get(&self.db, CONSOLE).await?,
            apps: repo::get(&self.db, APPS).await?,
            email: repo::get(&self.db, EMAIL).await?,
            ready: repo::get(&self.db, READY).await?.as_deref() == Some("1"),
        })
    }

    /// Makes what's saved true: the addresses everyone uses, and Caddy's
    /// configuration. At start, and after every change.
    pub async fn apply(&self) -> ApiResult<()> {
        let _one = self.applying.lock().await;
        let s = self.load().await?;
        let Some(socket) = &self.cfg.caddy_admin else { return Ok(()) };
        let plan = Plan {
            admin_socket: socket.display().to_string(),
            api: self.cfg.api_addr.clone(),
            node: self.cfg.node_addr.clone(),
            console: s.console.clone(),
            console_ready: s.ready,
            apps: s.apps.clone(),
            own: self.own_domains().await?,
            plain_apps: self.cfg.app_url.as_ref().and_then(plain_apps),
            email: s.email.clone(),
            local_certs: self.cfg.local_certs,
            http_port: self.cfg.http_port,
            https_port: self.cfg.https_port,
        };
        Caddy::new(socket.clone()).load(&caddyfile(&plan)).await.map_err(ApiError::Unavailable)
    }

    /// The addresses everyone uses, from what's saved: at start before
    /// anything is printed, and in [`DomainService::apply`].
    pub async fn load(&self) -> ApiResult<Saved> {
        let s = self.saved().await?;
        let managed = self.managed();
        self.site.set_public_url(&match (&s.console, s.ready && managed) {
            (Some(d), true) => format!("https://{d}"),
            _ => self.cfg.public_url.clone(),
        });
        self.site.set_app_url(match (&s.apps, managed) {
            (Some(d), true) => AppUrls::parse(&format!("https://{{app}}.{d}")).ok(),
            _ => self.cfg.app_url.clone(),
        });
        Ok(s)
    }

    /// At start: Caddy gets the saved configuration, and a console domain
    /// still waiting for its certificate is checked again.
    pub async fn start(&self) -> ApiResult<()> {
        self.apply().await?;
        let s = self.saved().await?;
        if let (Some(d), false, true) = (s.console, s.ready, self.managed()) {
            self.verify_later(d);
        }
        Ok(())
    }

    pub async fn get(&self, me: &AuthUser) -> ApiResult<DomainsDto> {
        me.require_admin()?;
        self.dto().await
    }

    async fn dto(&self) -> ApiResult<DomainsDto> {
        let s = self.saved().await?;
        let h = self.https.lock().unwrap();
        let state = match (&s.console, s.ready) {
            (None, _) => "off",
            (Some(_), true) => "ready",
            (Some(_), false) => "waiting",
        };
        Ok(DomainsDto {
            managed: self.managed(),
            public_ip: self.cfg.public_ip.clone(),
            console_domain: s.console,
            apps_domain: s.apps,
            email: s.email,
            public_url: self.site.public_url(),
            apps_url: self.site.app_url().map(|u| u.pattern()),
            https: HttpsStatus {
                state: state.into(),
                error: if state == "waiting" { h.error.clone() } else { None },
            },
        })
    }

    /// Sets the domains (admins). A name that's new must already point at
    /// this server, or the console could move somewhere it can't be reached.
    pub async fn update(&self, me: &AuthUser, req: UpdateDomains) -> ApiResult<DomainsDto> {
        me.require_admin()?;
        if !self.managed() {
            return Err(ApiError::Conflict(
                "this server was installed without Caddy, so its domains and HTTPS are set up outside dod: \
                 run the installer again with --caddy to manage them here"
                    .into(),
            ));
        }
        let console = normalize_domain("the console's domain", req.console_domain.as_deref().unwrap_or(""))?;
        let apps = normalize_domain("the apps' domain", req.apps_domain.as_deref().unwrap_or("").trim_start_matches("*."))?;
        let email = normalize_email(req.email.as_deref().unwrap_or(""))?;
        if let (Some(c), Some(a)) = (&console, &apps) {
            if c == a {
                return Err(ApiError::BadRequest(format!(
                    "{c} can't be both: apps are at <app>.{a}, so give the console a name of its own, like deploy.{a}"
                )));
            }
        }
        // Caddy can't have a name twice.
        if let Some(c) = &console {
            if self.own_domains().await?.contains(c) {
                return Err(ApiError::Conflict(format!("an app has {c} as its own domain: take it from the app first")));
            }
        }
        let before = self.saved().await?;
        if console != before.console {
            if let Some(c) = &console {
                self.reaches_here(c, c).await?;
            }
        }
        if apps != before.apps {
            if let Some(a) = &apps {
                self.reaches_here(&format!("*.{a}"), &format!("dod-check-{}.{a}", random_hex(4))).await?;
            }
        }
        let ready = before.ready && console == before.console;
        repo::set(&self.db, CONSOLE, console.as_deref()).await?;
        repo::set(&self.db, APPS, apps.as_deref()).await?;
        repo::set(&self.db, EMAIL, email.as_deref()).await?;
        repo::set(&self.db, READY, ready.then_some("1")).await?;
        if !ready {
            self.https.lock().unwrap().error = None;
        }
        self.apply().await?;
        if let (Some(c), false) = (&console, ready) {
            self.verify_later(c.clone());
        }
        let detail = format!(
            "console {}, apps {}",
            console.as_deref().unwrap_or("at the IP"),
            apps.as_deref().map(|a| format!("*.{a}")).unwrap_or_else(|| "at the IP".into())
        );
        audit::record(&self.db, Event { user_id: Some(me.id()), team_id: None, app: None, action: "domains", detail }).await?;
        self.dto().await
    }

    /// Asks `http://<host>/.well-known/dod-check/<token>`, which only this
    /// server answers with the token: `host` points here. `shown` names it
    /// in errors (`*.example.com`).
    pub(crate) async fn reaches_here(&self, shown: &str, host: &str) -> ApiResult<()> {
        let token = random_hex(16);
        {
            let mut checks = self.checks.lock().unwrap();
            checks.retain(|_, at| at.elapsed() < CHECK_FOR);
            checks.insert(token.clone(), Instant::now());
        }
        let port = match self.cfg.http_port {
            0 | 80 => String::new(),
            p => format!(":{p}"),
        };
        let url = format!("http://{host}{port}/.well-known/dod-check/{token}");
        let want = token.clone();
        let got = blocking(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(10)))
                .max_redirects(0)
                .http_status_as_error(false)
                .build()
                .into();
            let mut r = agent.get(&url).call().map_err(|e| e.to_string())?;
            let status = r.status().as_u16();
            let body = r.body_mut().read_to_string().unwrap_or_default();
            Ok(status == 200 && body.trim() == want)
        })
        .await;
        self.checks.lock().unwrap().remove(&token);
        if matches!(got, Ok(true)) {
            return Ok(());
        }
        let ips: Vec<String> = match tokio::net::lookup_host((host, 80)).await {
            Ok(addrs) => {
                let mut v: Vec<String> = addrs.map(|a| a.ip().to_string()).collect();
                v.dedup();
                v
            }
            Err(_) => Vec::new(),
        };
        let here = self.cfg.public_ip.as_deref().map(|ip| format!(" (this server is {ip})")).unwrap_or_default();
        let why = match (ips.is_empty(), got) {
            (true, _) => format!("{shown} has no DNS record yet: add an A record pointing at this server{here}"),
            (false, Err(e)) => format!("{shown} points to {}{here}, but this server couldn't reach itself there: {e}", ips.join(", ")),
            (false, Ok(_)) => format!("{shown} points to {}{here}, which isn't this server", ips.join(", ")),
        };
        Err(ApiError::BadRequest(format!("{why}. DNS changes can take a few minutes to show; try again then.")))
    }

    /// The answer to a domain check, if `token` is one in progress.
    pub fn check_answer(&self, token: &str) -> Option<String> {
        let checks = self.checks.lock().unwrap();
        checks.get(token).filter(|at| at.elapsed() < CHECK_FOR).map(|_| token.to_string())
    }

    /// Caddy asks before getting a certificate: yes for the console's
    /// domain, for `<app>.<apps domain>` of an app that exists, and for the
    /// checked domains of apps.
    pub async fn allows_certificate(&self, domain: &str) -> ApiResult<bool> {
        let d = domain.trim_end_matches('.').to_lowercase();
        let s = self.saved().await?;
        if s.console.as_deref() == Some(d.as_str()) {
            return Ok(true);
        }
        if self.own_domains().await?.contains(&d) {
            return Ok(true);
        }
        let Some(apps) = &s.apps else { return Ok(false) };
        let Some(app) = d.strip_suffix(&format!(".{apps}")) else { return Ok(false) };
        if app.contains('.') || !store::valid_name(app) {
            return Ok(false);
        }
        Ok(crate::apps::repo::by_name(&self.db, app).await?.is_some())
    }

    /// Checks `https://<domain>/health` until it works, then serves the
    /// console there (and sends the server's IP there too). A certificate can
    /// take hours, when DNS is slow or Let's Encrypt says to wait.
    fn verify_later(&self, domain: String) {
        let me = self.clone();
        let check = {
            let mut h = self.https.lock().unwrap();
            h.check += 1;
            h.check
        };
        tokio::spawn(async move {
            let started = Instant::now();
            loop {
                tokio::time::sleep(if started.elapsed() < VERIFY_FOR { VERIFY_EVERY } else { VERIFY_SLOWLY }).await;
                // Changed meanwhile: that change checks its own.
                if me.https.lock().unwrap().check != check {
                    return;
                }
                match me.saved().await {
                    Ok(s) if s.console.as_deref() == Some(domain.as_str()) && !s.ready => {}
                    Ok(_) => return,
                    Err(_) => continue,
                }
                match me.https_works(&domain).await {
                    Ok(()) => {
                        let done = async {
                            repo::set(&me.db, READY, Some("1")).await?;
                            me.apply().await
                        };
                        let error = done.await.err().map(|e| e.to_string());
                        me.https.lock().unwrap().error = error;
                        tracing::info!("HTTPS works for {domain}: the console is at https://{domain}");
                        return;
                    }
                    Err(e) => me.https.lock().unwrap().error = Some(e),
                }
            }
        });
    }

    /// The names this server gets certificates for: the console's, and those
    /// apps have of their own, by the app's id in the database. None are
    /// checked without Caddy, or with certificates only it knows.
    pub(crate) async fn with_certificates(&self) -> ApiResult<Vec<(String, Option<i64>)>> {
        if !self.managed() || self.cfg.local_certs {
            return Ok(Vec::new());
        }
        let own = app_domain::Entity::find().filter(app_domain::Column::Checked.eq(true)).all(&self.db).await?;
        let console = self.saved().await?.console.map(|d| (d, None));
        Ok(console.into_iter().chain(own.into_iter().map(|d| (d.domain, Some(d.app_id)))).collect())
    }

    /// Err: what is wrong with `domain`'s certificate, or soon will be. Asks
    /// Caddy, on this machine.
    pub(crate) async fn certificate_works(&self, domain: &str) -> Result<(), String> {
        let port = if self.cfg.https_port == 0 { 443 } else { self.cfg.https_port };
        let domain = domain.to_string();
        let at = std::time::SystemTime::now() + certificate::WEEK;
        let check = move || certificate::check(([127, 0, 0, 1], port).into(), &domain, certificate::public_roots(), at);
        tokio::task::spawn_blocking(check).await.map_err(|e| e.to_string())?
    }

    async fn https_works(&self, domain: &str) -> Result<(), String> {
        let port = match self.cfg.https_port {
            0 | 443 => String::new(),
            p => format!(":{p}"),
        };
        let url = format!("https://{domain}{port}/health");
        let trust_any = self.cfg.local_certs;
        blocking(move || {
            let mut b = ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(15)))
                .max_redirects(0)
                .http_status_as_error(false);
            if trust_any {
                b = b.tls_config(ureq::tls::TlsConfig::builder().disable_verification(true).build());
            }
            let agent: ureq::Agent = b.build().into();
            let r = agent.get(&url).call().map_err(|e| format!("{url}: {e}"))?;
            match r.status().as_u16() {
                200 => Ok(()),
                s => Err(format!("{url} answered {s}")),
            }
        })
        .await
        .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_names() {
        let n = |s: &str| normalize_domain("d", s);
        assert_eq!(n(" Deploy.Example.COM. ").unwrap().as_deref(), Some("deploy.example.com"));
        assert_eq!(n("").unwrap(), None);
        for bad in ["https://x.com", "x.com/a", "localhost", "203.0.113.7", "-a.com", "a_b.com", "a..com", "*.x.com"] {
            assert!(n(bad).is_err(), "{bad}");
        }
        assert!(normalize_email("ops@example.com").unwrap().is_some());
        assert!(normalize_email("ops@example.com }").is_err() && normalize_email("nope").is_err());
    }

    #[test]
    fn plain_http_apps() {
        let u = |s: &str| plain_apps(&AppUrls::parse(s).unwrap());
        assert_eq!(u("http://{app}.203.0.113.7.sslip.io").as_deref(), Some("*.203.0.113.7.sslip.io"));
        assert_eq!(u("http://{app}.203.0.113.7.sslip.io:8080"), None, "not on port 80");
        assert_eq!(u("https://{app}.example.com"), None);
    }
}
