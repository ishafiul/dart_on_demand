//! Puts a backup back: on the same server, or on a new one that takes over.
//! Run it with the deploy service stopped.
//!
//! The database is checked and brought up to date beside the real one, and
//! only then takes its place. What was there before is kept, renamed.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter, Statement};

use super::file::{self, BackupKey};
use crate::entity::{node, oauth_code, session};
use crate::secrets::crypto;
use crate::{auth, nodes, users};

pub struct Restore<'a> {
    pub backup: &'a [u8],
    pub key: &'a BackupKey,
    /// The database file to put it in.
    pub database: PathBuf,
    pub secret_key_file: PathBuf,
    pub backup_key_file: PathBuf,
    /// Also when the server here has accounts already.
    pub replace: bool,
    /// This machine's node token: the main node of the backup keeps its
    /// place, with this token.
    pub node_token: Option<String>,
}

#[derive(Debug)]
pub struct Restored {
    pub made_at: DateTime<Utc>,
    pub users: u64,
    pub apps: u64,
    /// The main node now accepts this machine's token.
    pub main_node: Option<String>,
    /// This machine's node token is one the backup doesn't know.
    pub unknown_node: bool,
    /// Files that were here before, where they are now.
    pub kept: Vec<PathBuf>,
}

/// Accounts, apps, the main node that got this machine's token, and whether
/// that token stays unknown.
type Found = (u64, u64, Option<String>, bool);

/// `file` with `end` after its name.
fn beside(file: &Path, end: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(end);
    name.into()
}

impl Restore<'_> {
    pub async fn run(self) -> Result<Restored, String> {
        let (header, database) = file::open(self.key, self.backup)?;
        if !self.replace && self.database.exists() && accounts(&self.database).await? > 0 {
            return Err(format!("{} has accounts already; to replace them with the backup's, add --replace", self.database.display()));
        }
        if let Some(dir) = self.database.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let new = beside(&self.database, ".restoring");
        let clean = || ["", "-wal", "-shm"].iter().for_each(|end| drop(std::fs::remove_file(beside(&new, end))));
        clean();
        let prepared = match write_private(&new, &database) {
            Ok(()) => self.prepare(&new, &header.version).await,
            Err(e) => Err(format!("{}: {e}", new.display())),
        };
        let (users, apps, main_node, unknown_node) = prepared.inspect_err(|_| clean())?;

        // The database last: until then, a second try finds things as they were.
        let secret = crypto::key_from_hex(&header.secret_key).map_err(|e| format!("the backup's secrets key: {e}"))?;
        let stamp = format!(".before-{}", Utc::now().format("%Y%m%d-%H%M%S"));
        let mut kept = Vec::new();
        keep_and_save(&self.secret_key_file, &secret, &stamp, &mut kept)?;
        let key = crypto::key_from_hex(&self.key.to_hex())?;
        keep_and_save(&self.backup_key_file, &key, &stamp, &mut kept)?;
        for end in ["-wal", "-shm", ""] {
            let old = beside(&self.database, end);
            if old.exists() {
                // SQLite finds a log by its database's name.
                let to = beside(&beside(&self.database, &stamp), end);
                std::fs::rename(&old, &to).map_err(|e| format!("{}: {e}", old.display()))?;
                kept.push(to);
            }
        }
        std::fs::rename(&new, &self.database).map_err(|e| format!("{}: {e}", self.database.display()))?;
        Ok(Restored { made_at: header.made_at, users, apps, main_node, unknown_node, kept })
    }

    /// Checks the new database and makes it fit this release and machine.
    async fn prepare(&self, new: &Path, made_by: &str) -> Result<Found, String> {
        let db = crate::db::open(&format!("sqlite://{}", new.display())).await.map_err(|e| {
            format!("the backup's database can't be used by this release ({}); it was made by {made_by}: {e}", store::VERSION)
        })?;
        let done = self.adapt(&db).await;
        // Closing the last connection writes SQLite's log into the file.
        db.close().await.map_err(|e| e.to_string())?;
        done
    }

    async fn adapt(&self, db: &DatabaseConnection) -> Result<Found, String> {
        let failed = |e: sea_orm::DbErr| format!("the backup's database: {e}");
        let check = Statement::from_string(db.get_database_backend(), "PRAGMA integrity_check");
        let answer = db.query_one_raw(check).await.map_err(failed)?;
        let answer: String = answer.ok_or("no answer to the integrity check")?.try_get_by_index(0).map_err(failed)?;
        if answer != "ok" {
            return Err(format!("the backup's database is damaged: {answer}"));
        }
        // Whoever was signed in then may have signed out since.
        session::Entity::delete_many().exec(db).await.map_err(failed)?;
        oauth_code::Entity::delete_many().exec(db).await.map_err(failed)?;
        // This server has the bucket from now on, and the old one stops.
        crate::main_server::claim(db).await.map_err(failed)?;
        let (mut main_node, mut unknown) = (None, false);
        if let Some(token) = &self.node_token {
            let hash = auth::token::hash(token);
            let all = nodes::repo::all(db).await.map_err(failed)?;
            if !all.iter().any(|n| n.hash == hash) {
                if let Some(main) = all.into_iter().find(|n| n.main) {
                    let update = node::Entity::update_many().col_expr(node::Column::Hash, Expr::value(hash));
                    update.filter(node::Column::Id.eq(main.id)).exec(db).await.map_err(failed)?;
                    main_node = Some(main.name);
                } else {
                    unknown = true;
                }
            }
        }
        let users = users::repo::count(db).await.map_err(failed)?;
        let apps = crate::entity::app::Entity::find().all(db).await.map_err(failed)?.len() as u64;
        Ok((users, apps, main_node, unknown))
    }
}

/// How many accounts the database in `path` has: none if it's too new to
/// have the table.
async fn accounts(path: &Path) -> Result<u64, String> {
    let failed = |e: sea_orm::DbErr| format!("{}: {e}", path.display());
    let db = file::single(path).await.map_err(failed)?;
    let table = Statement::from_string(db.get_database_backend(), "SELECT 1 FROM sqlite_master WHERE name = 'users'");
    let n = match db.query_one_raw(table).await.map_err(failed)? {
        Some(_) => users::repo::count(&db).await.map_err(failed)?,
        None => 0,
    };
    db.close().await.map_err(failed)?;
    Ok(n)
}

/// Puts `key` in `path`; another key there is kept, renamed.
fn keep_and_save(path: &Path, key: &[u8; 32], stamp: &str, kept: &mut Vec<PathBuf>) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    match std::fs::read_to_string(path) {
        Ok(text) if crypto::key_from_hex(&text).as_ref() == Ok(key) => return Ok(()),
        Ok(_) => {
            let to = beside(path, stamp);
            std::fs::rename(path, &to).map_err(failed)?;
            kept.push(to);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(failed(e)),
    }
    crypto::save_key(path, key).map_err(failed)
}

/// A new file only this user can read.
pub fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut f = options.open(path)?;
    f.write_all(data)?;
    f.sync_all()
}
