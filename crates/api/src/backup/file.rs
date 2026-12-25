//! One backup: the database and the master key in one encrypted file.
//!
//! ```text
//! DODBACKUP1\n              what it is
//! <key id, 16 hex digits>\n which recovery key opens it
//! nonce + AES-256-GCM of:   header length (4 bytes), header (JSON), database
//! ```
//!
//! The lines before the encrypted part are its associated data, so nothing in
//! the file can be changed. It holds the master key too, which is why a
//! backup is always encrypted: nodes and anyone else with the bucket's keys
//! can fetch it.

use std::path::Path;

use chrono::{DateTime, Utc};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbErr};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::secrets::crypto;

const MAGIC: &str = "DODBACKUP1\n";
const ID: usize = 16;

/// Big, and gone after days anyway: what apps logged isn't in a backup.
const LEFT_OUT: [&str; 2] = ["request_logs", "app_output"];

/// The recovery key: opens backups, and is needed for nothing else.
#[derive(Clone)]
pub struct BackupKey {
    raw: [u8; 32],
}

impl BackupKey {
    /// 64 hex digits; spaces and line breaks from copying it are fine.
    pub fn from_hex(hex: &str) -> Result<BackupKey, String> {
        let hex: String = hex.split_whitespace().collect();
        crypto::key_from_hex(&hex).map(|raw| BackupKey { raw }).map_err(|_| "a recovery key is 64 hex digits".into())
    }

    pub fn load_or_create(path: &Path) -> Result<(BackupKey, bool), String> {
        crypto::key_file(path).map(|(raw, created)| (BackupKey { raw }, created))
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crypto::save_key(path, &self.raw)
    }

    pub fn to_hex(&self) -> String {
        crypto::hex(&self.raw)
    }

    /// Names the key without giving it away.
    pub fn id(&self) -> String {
        let mut h = Sha256::new();
        h.update(b"dod backup key id v1\0");
        h.update(self.raw);
        crypto::hex(&h.finalize()[..ID / 2])
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Header {
    pub made_at: DateTime<Utc>,
    /// The release that made it.
    pub version: String,
    /// The master key for app secrets, 64 hex digits.
    pub secret_key: String,
}

pub fn seal(key: &BackupKey, header: &Header, database: &[u8]) -> Vec<u8> {
    let json = serde_json::to_vec(header).expect("a header is plain JSON");
    let mut plain = Vec::with_capacity(4 + json.len() + database.len());
    plain.extend_from_slice(&(json.len() as u32).to_be_bytes());
    plain.extend_from_slice(&json);
    plain.extend_from_slice(database);
    let mut out = format!("{MAGIC}{}\n", key.id()).into_bytes();
    let sealed = crypto::seal(&crypto::cipher(&key.raw), &out, &plain);
    out.extend_from_slice(&sealed);
    out
}

/// The header and the database's bytes.
pub fn open(key: &BackupKey, file: &[u8]) -> Result<(Header, Vec<u8>), String> {
    let start = MAGIC.len() + ID + 1;
    if !file.starts_with(MAGIC.as_bytes()) || file.len() < start {
        return Err("this isn't a backup made by dod".into());
    }
    let (front, sealed) = file.split_at(start);
    let id = String::from_utf8_lossy(&front[MAGIC.len()..start - 1]);
    if id != key.id() {
        return Err(format!("this backup needs another recovery key (its id is {id}, the one given is {})", key.id()));
    }
    let plain = crypto::open(&crypto::cipher(&key.raw), front, sealed).map_err(|_| "the backup is damaged or was changed")?;
    let parts = plain.split_first_chunk::<4>().and_then(|(n, rest)| rest.split_at_checked(u32::from_be_bytes(*n) as usize));
    let (json, database) = parts.ok_or("the backup is cut short")?;
    let header = serde_json::from_slice(json).map_err(|e| format!("the backup's header: {e}"))?;
    Ok((header, database.to_vec()))
}

/// A copy of the database as it is at one moment, safe while it's in use
/// (copying the file isn't), without the logs. `dir` is private to the caller.
pub async fn snapshot(db: &DatabaseConnection, dir: &Path) -> Result<Vec<u8>, DbErr> {
    let path = dir.join("api.db");
    let quoted = path.to_str().ok_or_else(|| DbErr::Custom(format!("{}: not UTF-8", path.display())))?.replace('\'', "''");
    db.execute_unprepared(&format!("VACUUM INTO '{quoted}'")).await?;
    let copy = single(&path).await?;
    for table in LEFT_OUT {
        copy.execute_unprepared(&format!("DELETE FROM {table}")).await?;
    }
    copy.execute_unprepared("VACUUM").await?;
    copy.close().await?;
    tokio::fs::read(&path).await.map_err(|e| DbErr::Custom(format!("{}: {e}", path.display())))
}

/// One connection to a database file that nothing else uses.
pub(super) async fn single(path: &Path) -> Result<DatabaseConnection, DbErr> {
    let mut opts = ConnectOptions::new(format!("sqlite://{}", path.display()));
    opts.max_connections(1).sqlx_logging(false);
    Database::connect(opts).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_key_opens_an_unchanged_backup() {
        let key = BackupKey::from_hex(&"a1".repeat(32)).unwrap();
        let header = Header { made_at: Utc::now(), version: "v1.2.3".into(), secret_key: "5e".repeat(32) };
        let file = seal(&key, &header, b"the database");
        assert_eq!(open(&key, &file).unwrap(), (header, b"the database".to_vec()));
        for secret in [&b"database"[..], b"5e5e", b"v1.2.3"] {
            assert!(!file.windows(secret.len()).any(|w| w == secret), "nothing in it can be read");
        }

        let other = BackupKey::from_hex(&"b2".repeat(32)).unwrap();
        assert!(open(&other, &file).unwrap_err().contains(&key.id()), "says which key it needs");
        for at in [MAGIC.len() + ID + 5, file.len() - 1] {
            let mut changed = file.clone();
            changed[at] ^= 1;
            assert!(open(&key, &changed).unwrap_err().contains("damaged"));
        }
        assert!(open(&key, &file[..40]).is_err());
        assert!(open(&key, b"SQLite format 3").unwrap_err().contains("isn't a backup"));

        let spaced = format!(" {}\n{} ", "a1".repeat(16), "a1".repeat(16));
        assert_eq!(BackupKey::from_hex(&spaced).unwrap().id(), key.id());
        assert!(BackupKey::from_hex("é1").is_err());
    }
}
