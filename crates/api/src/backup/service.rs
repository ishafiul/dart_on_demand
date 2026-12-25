use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, NaiveDateTime, Utc};
use sea_orm::DatabaseConnection;
use store::blob::BlobStore;

use super::file::{self, BackupKey, Header};
use super::model::{BackupDto, BackupsDto};
use crate::audit::{self, Event};
use crate::auth::AuthUser;
use crate::error::{blocking, ApiError, ApiResult};
use crate::secrets::crypto::MasterKey;
use crate::settings;

const FOLDER: &str = "backups/";
const TIME: &str = "%Y%m%d-%H%M%S";

/// The copy of the latest changes, beside the daily backups: `latest-<key id>.backup`.
const LATEST: &str = "latest";
const LATEST_AT: &str = "backup_latest_at";

const LAST_AT: &str = "backup_last_at";
const LAST_ERROR: &str = "backup_last_error";
/// The id of the recovery key that was printed for someone to keep.
const KEY_SAVED: &str = "backup_key_saved";

const LOOK_EVERY: Duration = Duration::from_secs(600);
const RETRY_AFTER: Duration = Duration::from_secs(3600);
/// How soon after a change it is in the copy.
const COPY_EVERY: Duration = Duration::from_secs(60);
/// Making copies takes at most one part in this many of the time.
const COPY_SHARE: u32 = 20;

pub struct BackupConfig {
    pub store: Arc<dyn BlobStore>,
    /// The store is a folder on this machine.
    pub same_machine: bool,
    pub key: BackupKey,
    /// `API_BACKUP`: whether one is made every day.
    pub daily: bool,
    /// `API_KEEP_BACKUPS`: how many stay.
    pub keep: usize,
    /// Where the copy of the database is made.
    pub tmp_dir: PathBuf,
    /// This service's release.
    pub version: String,
}

#[derive(Clone)]
pub struct BackupService {
    db: DatabaseConnection,
    master: MasterKey,
    cfg: Option<Arc<BackupConfig>>,
    one_at_a_time: Arc<tokio::sync::Mutex<()>>,
}

/// `20261225-090000-<key id>.backup` -> when, and with which key.
fn parse(name: &str) -> Option<(DateTime<Utc>, &str)> {
    let (at, id) = name.strip_suffix(".backup")?.rsplit_once('-')?;
    Some((NaiveDateTime::parse_from_str(at, TIME).ok()?.and_utc(), id))
}

/// Every backup in `store`, newest first.
pub fn list(store: &dyn BlobStore) -> Result<Vec<String>, String> {
    let mut names: Vec<String> = store.children(FOLDER)?.into_iter().filter(|n| parse(n).is_some()).collect();
    names.sort_unstable_by(|a, b| b.cmp(a));
    Ok(names)
}

/// The backup called `name`, or for `latest` the newest one `key` opens: the
/// copy of the latest changes, or a daily one.
pub fn fetch(store: &dyn BlobStore, name: &str, key: &BackupKey) -> Result<(String, Vec<u8>), String> {
    let name = match name {
        "latest" => {
            if let Some((name, data)) = latest_copy(store, key)? {
                return Ok((name, data));
            }
            let mut all = list(store)?;
            all.extend(store.children(FOLDER)?.into_iter().filter(|n| n.starts_with(LATEST) && n.ends_with(".backup")));
            let mine = all.iter().find(|n| parse(n).is_some_and(|(_, id)| id == key.id()));
            mine.cloned().ok_or_else(|| match all.len() {
                0 => format!("no backups in {}", store.describe()),
                n => format!("none of the {n} backups in {} was made with this recovery key", store.describe()),
            })?
        }
        n => n.to_string(),
    };
    let data = store.get(&format!("{FOLDER}{name}"))?.ok_or_else(|| format!("no backup {name} in {}", store.describe()))?;
    Ok((name, data))
}

/// The copy of the latest changes, if there is one that opens and no daily
/// backup is newer.
fn latest_copy(store: &dyn BlobStore, key: &BackupKey) -> Result<Option<(String, Vec<u8>)>, String> {
    let name = format!("{LATEST}-{}.backup", key.id());
    let Some(data) = store.get(&format!("{FOLDER}{name}"))? else { return Ok(None) };
    let Ok((header, _)) = file::open(key, &data) else { return Ok(None) };
    let daily = list(store)?.iter().filter_map(|n| parse(n)).filter(|(_, id)| *id == key.id()).map(|(at, _)| at).max();
    // A daily one's name has no fractions of a second.
    Ok(daily.is_none_or(|at| at.timestamp() <= header.made_at.timestamp()).then_some((name, data)))
}

impl BackupService {
    pub fn new(db: DatabaseConnection, master: MasterKey) -> BackupService {
        BackupService { db, master, cfg: None, one_at_a_time: Default::default() }
    }

    pub fn with_config(mut self, cfg: BackupConfig) -> BackupService {
        self.cfg = Some(Arc::new(cfg));
        self
    }

    fn cfg(&self) -> ApiResult<&Arc<BackupConfig>> {
        self.cfg.as_ref().ok_or_else(|| ApiError::Unavailable("backups aren't set up on this server".into()))
    }

    /// A backup of this moment, as a file's bytes.
    pub async fn pack(&self) -> ApiResult<Vec<u8>> {
        let cfg = self.cfg()?;
        let failed = |e: std::io::Error| ApiError::Internal(format!("{}: {e}", cfg.tmp_dir.display()));
        std::fs::create_dir_all(&cfg.tmp_dir).map_err(failed)?;
        // Only this user can look into it.
        let dir = tempfile::Builder::new().prefix("dod-backup-").tempdir_in(&cfg.tmp_dir).map_err(failed)?;
        let made_at = Utc::now();
        let database = file::snapshot(&self.db, dir.path()).await?;
        let header = Header { made_at, version: cfg.version.clone(), secret_key: self.master.to_hex() };
        Ok(file::seal(&cfg.key, &header, &database))
    }

    /// Makes a backup, puts it in the store and deletes the oldest ones made
    /// with the same key beyond `keep`. Returns its name.
    pub async fn run(&self) -> ApiResult<String> {
        let _one = self.one_at_a_time.lock().await;
        let made = self.put().await;
        let error = made.as_ref().err().map(ToString::to_string);
        settings::set(&self.db, LAST_ERROR, error.as_deref()).await?;
        if made.is_ok() {
            settings::set(&self.db, LAST_AT, Some(&Utc::now().to_rfc3339())).await?;
        }
        made
    }

    async fn put(&self) -> ApiResult<String> {
        let cfg = self.cfg()?.clone();
        let data = self.pack().await?;
        let id = cfg.key.id();
        let name = format!("{}-{id}.backup", Utc::now().format(TIME));
        let made = name.clone();
        blocking(move || {
            cfg.store.put(&format!("{FOLDER}{name}"), &data)?;
            // Other keys' backups are another server's, or can't be made again.
            let mine = list(&*cfg.store)?.into_iter().filter(|n| parse(n).is_some_and(|(_, i)| i == id));
            let old: Vec<String> = mine.skip(cfg.keep).map(|n| format!("{FOLDER}{n}")).collect();
            cfg.store.delete_many(&old)
        })
        .await?;
        Ok(made)
    }

    /// Makes a backup whenever the last one is a day old.
    pub fn watch(&self) {
        if !self.cfg.as_ref().is_some_and(|c| c.daily) {
            return;
        }
        self.watch_changes();
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                let wait = match me.run_if_due().await {
                    Ok(None) => LOOK_EVERY,
                    Ok(Some(name)) => {
                        tracing::info!("backup: made {name}");
                        LOOK_EVERY
                    }
                    Err(e) => {
                        tracing::warn!("backup: {e}; trying again in an hour");
                        RETRY_AFTER
                    }
                };
                tokio::time::sleep(wait).await;
            }
        });
    }

    /// Keeps the copy of the latest changes, so a server that takes over has
    /// what happened since the daily backup. Not in a folder on this machine:
    /// it would be lost along with the database itself.
    fn watch_changes(&self) {
        if self.cfg.as_ref().is_none_or(|c| c.same_machine) {
            return;
        }
        let me = self.clone();
        tokio::spawn(async move {
            let mut copied = None;
            loop {
                let started = std::time::Instant::now();
                match me.copy_changes(copied).await {
                    Ok(at) => copied = at,
                    Err(e) => tracing::warn!("copy of the latest changes: {e}; trying again soon"),
                }
                // A big database is copied less often.
                tokio::time::sleep(COPY_EVERY.max(started.elapsed() * COPY_SHARE)).await;
            }
        });
    }

    /// Makes the copy if something is in the audit log after event `copied`.
    /// Returns the last event that is in it.
    pub async fn copy_changes(&self, copied: Option<i64>) -> ApiResult<Option<i64>> {
        let last = audit::last_id(&self.db).await?;
        if last == copied || last.is_none() || crate::users::repo::count(&self.db).await? == 0 {
            return Ok(copied);
        }
        let _one = self.one_at_a_time.lock().await;
        let cfg = self.cfg()?.clone();
        let data = self.pack().await?;
        let key = format!("{FOLDER}{LATEST}-{}.backup", cfg.key.id());
        blocking(move || cfg.store.put(&key, &data)).await?;
        settings::set(&self.db, LATEST_AT, Some(&Utc::now().to_rfc3339())).await?;
        Ok(last)
    }

    /// Nothing on a server without accounts: a new one shouldn't fill the
    /// bucket it is about to be restored from.
    pub async fn run_if_due(&self) -> ApiResult<Option<String>> {
        let day_old = self.last_at().await?.is_none_or(|at| Utc::now() - at >= chrono::Duration::days(1));
        if !day_old || crate::users::repo::count(&self.db).await? == 0 {
            return Ok(None);
        }
        self.run().await.map(Some)
    }

    pub(crate) async fn last_at(&self) -> ApiResult<Option<DateTime<Utc>>> {
        self.time(LAST_AT).await
    }

    async fn time(&self, key: &str) -> ApiResult<Option<DateTime<Utc>>> {
        let at = settings::get(&self.db, key).await?;
        Ok(at.and_then(|v| DateTime::parse_from_rfc3339(&v).ok()).map(|d| d.to_utc()))
    }

    /// Why there is no fresh backup, if there should be one.
    pub async fn trouble(&self) -> ApiResult<Option<String>> {
        if !self.cfg.as_ref().is_some_and(|c| c.daily) {
            return Ok(None);
        }
        if let Some(e) = settings::get(&self.db, LAST_ERROR).await? {
            return Ok(Some(format!("The latest try failed: {e}")));
        }
        let late = self.last_at().await?.filter(|at| Utc::now() - *at > chrono::Duration::days(2));
        Ok(late.map(|at| format!("The last one is from {}.", at.format("%Y-%m-%d %H:%M UTC"))))
    }

    /// The recovery key, now that someone sees it.
    pub async fn show_key(&self) -> ApiResult<String> {
        let cfg = self.cfg()?;
        settings::set(&self.db, KEY_SAVED, Some(&cfg.key.id())).await?;
        Ok(cfg.key.to_hex())
    }

    pub async fn get(&self, me: &AuthUser) -> ApiResult<BackupsDto> {
        me.require_admin()?;
        let cfg = self.cfg()?.clone();
        let (last_at, last_error) = (self.last_at().await?, settings::get(&self.db, LAST_ERROR).await?);
        let id = cfg.key.id();
        let store = cfg.store.clone();
        let names = blocking(move || list(&*store)).await?;
        let two_days = chrono::Duration::days(2);
        Ok(BackupsDto {
            daily: cfg.daily,
            place: cfg.store.describe(),
            same_machine: cfg.same_machine,
            late: cfg.daily && last_at.map_or(last_error.is_some(), |at| Utc::now() - at > two_days),
            last_at,
            latest_at: self.time(LATEST_AT).await?.filter(|_| cfg.daily && !cfg.same_machine),
            last_error,
            key_saved: settings::get(&self.db, KEY_SAVED).await?.as_deref() == Some(id.as_str()),
            backups: names
                .into_iter()
                .filter_map(|name| {
                    let (made_at, key) = parse(&name)?;
                    Some(BackupDto { made_at, current_key: key == id, name })
                })
                .collect(),
        })
    }

    /// A backup an admin asked for.
    pub async fn start(&self, me: &AuthUser) -> ApiResult<BackupsDto> {
        me.require_admin()?;
        let name = self.run().await.map_err(|e| {
            tracing::warn!("backup: {e}");
            ApiError::Unavailable(format!("the backup failed: {e}"))
        })?;
        let e = Event { user_id: Some(me.id()), team_id: None, app: None, action: "backup", detail: name };
        audit::record(&self.db, e).await?;
        self.get(me).await
    }
}
