//! Settings, from the environment (`.env` is loaded first).
//!
//! | Var | Default | |
//! |---|---|---|
//! | `API_ADDR` | `127.0.0.1:8100` | where to listen |
//! | `API_PUBLIC_URL` | `http://<API_ADDR>` | where people reach it (behind a proxy: `https://deploy.example.com`) |
//! | `DATABASE_URL` | `sqlite://.data/api.db?mode=rwc` | users, teams, tokens, audit log |
//! | `RUNTIME_BUCKET` | `.data/bucket` | the bucket the nodes serve: a directory, or `s3://name` (see the store crate) |
//! | `API_MAX_BUILD` | `256MB` | largest build upload |
//! | `RUNTIME_MAX_MEMORY`, `_CPU`, `_OPEN_FILES`, `_PROCESSES` | none | the most an app's settings may ask for; nodes read them too |
//! | `API_KEEP_LOGS` | `7` | days the request log and apps' output are kept (1 to 90) |
//! | `API_KEEP_EVENTS` | `365` | days the audit log goes back; `forever` keeps all of it |
//! | `API_TMP` | system temp dir | where uploads are staged |
//! | `API_SECRET_KEY` | from `API_SECRET_KEY_FILE` | 64 hex digits: the master key for app secrets |
//! | `API_SECRET_KEY_FILE` | `.data/secret.key` | made on first start if `API_SECRET_KEY` isn't set; back it up |
//! | `API_BACKUP` | `daily` | a backup of the database and the master key every day; `off`: none |
//! | `API_BACKUP_BUCKET` | `RUNTIME_BUCKET` | where backups go, in `backups/`: `s3://name` (with `BACKUP_S3_ENDPOINT`, `BACKUP_AWS_REGION` and keys, or the usual ones) or a directory |
//! | `API_KEEP_BACKUPS` | `14` | how many backups stay |
//! | `API_BACKUP_KEY` | from `API_BACKUP_KEY_FILE` | 64 hex digits: the recovery key that opens backups |
//! | `API_BACKUP_KEY_FILE` | `backup.key` beside the master key | made on first start if `API_BACKUP_KEY` isn't set |
//! | `API_CONSOLE_DIR` | none | the console's built files (`web/apps/console/dist/client`), served at this origin |
//! | `API_METRICS_TOKEN` | none | opens `/metrics` for Prometheus; unset, there is none |
//! | `API_SITE_ORIGINS` | none | other sites whose pages may send invite requests, comma-separated (`https://example.com`) |

use std::net::SocketAddr;
use std::path::PathBuf;

pub struct Config {
    pub addr: SocketAddr,
    pub public_url: String,
    /// `API_APP_URL`: where apps are reached, `https://{app}.dod.run` (the
    /// nodes' `RUNTIME_PUBLIC_URL`), so a deploy can say its address.
    pub app_url: Option<store::url::AppUrls>,
    pub database_url: String,
    pub bucket: String,
    pub max_build: u64,
    pub tmp_dir: PathBuf,
    /// `RUNTIME_MEMORY`: what an app gets that doesn't say, on the nodes too.
    pub memory: Option<u64>,
    /// `RUNTIME_MAX_*`, which the nodes read too.
    pub maximums: store::settings::Maximums,
    /// `API_KEEP_LOGS`: days the request log and apps' output are kept.
    pub keep_logs: u32,
    /// `API_KEEP_VERSIONS`: versions kept of each app, besides the live one;
    /// None: all.
    pub keep_versions: Option<usize>,
    /// `API_KEEP_EVENTS`: days the audit log goes back; None: forever.
    pub keep_events: Option<u32>,
    /// `API_SECRET_KEY`, if set.
    pub secret_key: Option<String>,
    pub secret_key_file: PathBuf,
    pub backup_daily: bool,
    pub backup_bucket: Option<String>,
    pub keep_backups: usize,
    pub backup_key: Option<String>,
    pub backup_key_file: PathBuf,
    /// `API_CONSOLE_DIR`: the console's built files, if it's served here.
    pub console_dir: Option<PathBuf>,
    /// `API_SITE_ORIGINS`: other sites (a landing page) whose pages may
    /// send invite requests from the browser.
    pub site_origins: Vec<String>,
    /// `API_METRICS_TOKEN`: what Prometheus must send to read `/metrics`.
    pub metrics_token: Option<String>,
    /// `API_CADDY_ADMIN`: Caddy's admin socket, when Caddy serves ports 80
    /// and 443 for this server (domains and HTTPS from the console).
    pub caddy_admin: Option<PathBuf>,
    /// `API_PUBLIC_IP`: this server's public IP, shown for DNS records.
    pub public_ip: Option<String>,
    /// `API_NODE_ADDR`: this machine's node, where Caddy sends apps' requests.
    pub node_addr: String,
    /// `API_CADDY_LOCAL_CERTS`, `API_CADDY_HTTP_PORT`, `API_CADDY_HTTPS_PORT`:
    /// for trying Caddy out on a machine the internet can't reach.
    pub caddy_local_certs: bool,
    pub caddy_http_port: u16,
    pub caddy_https_port: u16,
    /// `API_RELEASES_REPO` (`owner/name` on GitHub) whose latest release the
    /// console offers to update to; None with `API_UPDATE_CHECK=off`.
    pub releases_repo: Option<String>,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

impl Config {
    pub fn from_env() -> Result<Config, String> {
        let addr = var("API_ADDR").unwrap_or_else(|| "127.0.0.1:8100".into());
        let addr = addr.parse().map_err(|e| format!("API_ADDR={addr:?}: {e}"))?;
        let max = var("API_MAX_BUILD").unwrap_or_else(|| "256MB".into());
        let max_build = store::settings::parse_size(&max)
            .map_err(|e| format!("API_MAX_BUILD: {e}"))?
            .ok_or_else(|| format!("API_MAX_BUILD={max:?}: want a size like 256MB"))?;
        let mut site_origins = Vec::new();
        for o in var("API_SITE_ORIGINS").unwrap_or_default().split(',').map(str::trim).filter(|o| !o.is_empty()) {
            let o = o.trim_end_matches('/');
            let ok = (o.starts_with("https://") || o.starts_with("http://")) && !o["https://".len().min(o.len())..].contains('/');
            if !ok {
                return Err(format!("API_SITE_ORIGINS: {o:?} isn't an origin like https://example.com (no path)"));
            }
            site_origins.push(o.to_string());
        }
        let port = |name: &str| -> Result<u16, String> {
            var(name).map(|v| v.parse().map_err(|_| format!("{name}={v:?}: want a port number"))).transpose().map(|p| p.unwrap_or(0))
        };
        let secret_key_file: PathBuf = var("API_SECRET_KEY_FILE").unwrap_or_else(|| ".data/secret.key".into()).into();
        Ok(Config {
            backup_daily: match var("API_BACKUP").as_deref() {
                None | Some("daily") => true,
                Some("off") => false,
                Some(v) => return Err(format!("API_BACKUP={v:?}: want daily or off")),
            },
            backup_bucket: var("API_BACKUP_BUCKET"),
            keep_backups: match var("API_KEEP_BACKUPS") {
                None => 14,
                Some(v) => {
                    v.parse().ok().filter(|n| *n > 0).ok_or_else(|| format!("API_KEEP_BACKUPS={v:?}: want a number of backups"))?
                }
            },
            backup_key: var("API_BACKUP_KEY"),
            backup_key_file: var("API_BACKUP_KEY_FILE").map_or_else(|| secret_key_file.with_file_name("backup.key"), Into::into),
            caddy_admin: var("API_CADDY_ADMIN").map(PathBuf::from),
            public_ip: var("API_PUBLIC_IP"),
            node_addr: var("API_NODE_ADDR").unwrap_or_else(|| "127.0.0.1:8080".into()),
            caddy_local_certs: var("API_CADDY_LOCAL_CERTS").is_some_and(|v| v == "1" || v == "true"),
            caddy_http_port: port("API_CADDY_HTTP_PORT")?,
            caddy_https_port: port("API_CADDY_HTTPS_PORT")?,
            releases_repo: match var("API_UPDATE_CHECK").as_deref() {
                Some("off" | "false" | "0") => None,
                _ => Some(var("API_RELEASES_REPO").unwrap_or_else(|| "ishafiul/dart_on_demand".into())),
            },
            site_origins,
            metrics_token: match var("API_METRICS_TOKEN") {
                Some(t) if t.len() < store::metrics::MIN_TOKEN => {
                    let min = store::metrics::MIN_TOKEN;
                    return Err(format!("API_METRICS_TOKEN is too short: make one of at least {min} characters with `openssl rand -hex 32`"));
                }
                t => t,
            },
            app_url: var("API_APP_URL")
                .map(|v| store::url::AppUrls::parse(&v).map_err(|e| format!("API_APP_URL={e}")))
                .transpose()?,
            public_url: var("API_PUBLIC_URL").unwrap_or_else(|| format!("http://{addr}")),
            addr,
            database_url: var("DATABASE_URL").unwrap_or_else(|| "sqlite://.data/api.db?mode=rwc".into()),
            // A directory beside the database: one machine needs nothing else.
            bucket: var("RUNTIME_BUCKET").unwrap_or_else(|| ".data/bucket".into()),
            max_build,
            memory: match var("RUNTIME_MEMORY") {
                Some(v) => store::settings::parse_size(&v).map_err(|e| format!("RUNTIME_MEMORY: {e}"))?,
                None => Some(512 << 20),
            },
            maximums: store::settings::Maximums::from_env()?,
            keep_logs: match var("API_KEEP_LOGS") {
                None => 7,
                Some(v) => v.parse().ok().filter(|d| (1..=90).contains(d)).ok_or_else(|| format!("API_KEEP_LOGS={v:?}: want 1 to 90 days"))?,
            },
            keep_versions: match var("API_KEEP_VERSIONS").as_deref() {
                None => Some(20),
                Some("all") => None,
                Some(v) => Some(
                    v.parse().ok().filter(|n| *n > 0).ok_or_else(|| format!("API_KEEP_VERSIONS={v:?}: want a number of versions, or all"))?,
                ),
            },
            keep_events: match var("API_KEEP_EVENTS").as_deref() {
                None => Some(365),
                Some("forever") => None,
                Some(v) => Some(
                    v.parse().ok().filter(|d| *d > 0).ok_or_else(|| format!("API_KEEP_EVENTS={v:?}: want a number of days, or forever"))?,
                ),
            },
            tmp_dir: var("API_TMP").map(PathBuf::from).unwrap_or_else(std::env::temp_dir),
            secret_key: var("API_SECRET_KEY"),
            secret_key_file,
            console_dir: var("API_CONSOLE_DIR")
                .map(|d| {
                    let d = PathBuf::from(d);
                    match d.join(crate::app::SHELL).is_file() {
                        true => Ok(d),
                        false => Err(format!(
                            "API_CONSOLE_DIR={}: no {} there (build web/apps/console and point at its dist/client)",
                            d.display(),
                            crate::app::SHELL
                        )),
                    }
                })
                .transpose()?,
        })
    }
}

impl Config {
    /// The recovery key for backups.
    pub fn recovery_key(&self) -> Result<crate::backup::BackupKey, String> {
        use crate::backup::BackupKey;
        match &self.backup_key {
            Some(hex) => BackupKey::from_hex(hex).map_err(|e| format!("API_BACKUP_KEY: {e}")),
            None => BackupKey::load_or_create(&self.backup_key_file).map(|(k, _)| k),
        }
    }

    /// Where backups go, and whether that's a folder on this machine.
    pub fn backup_store(&self) -> Result<(std::sync::Arc<dyn store::blob::BlobStore>, bool), String> {
        use store::blob::{open, open_with, S3Config};
        let store = match self.backup_bucket.as_deref() {
            Some(b) if b.starts_with("s3://") => {
                let s3 = S3Config::from_env_prefixed("BACKUP_").or_else(|e| S3Config::from_env_prefixed("").map_err(|_| e))?;
                open_with(b, Some(&s3))?
            }
            Some(b) => open(b)?,
            None => open(&self.bucket)?,
        };
        Ok((store, !self.backup_bucket.as_deref().unwrap_or(&self.bucket).starts_with("s3://")))
    }
}

impl Config {
    /// The master key for app secrets, and where it came from.
    pub fn master_key(&self) -> Result<(crate::secrets::crypto::MasterKey, String), String> {
        use crate::secrets::crypto::MasterKey;
        if let Some(hex) = &self.secret_key {
            return MasterKey::from_hex(hex).map(|k| (k, "API_SECRET_KEY".into())).map_err(|e| format!("API_SECRET_KEY: {e}"));
        }
        let (k, created) = MasterKey::load_or_create(&self.secret_key_file)?;
        let p = self.secret_key_file.display();
        Ok((k, if created { format!("{p} (new: back it up, secrets can't be read without it)") } else { p.to_string() }))
    }
}
