//! Envelope encryption for app secrets.
//!
//! The master key (`API_SECRET_KEY`, 32 bytes) encrypts one random data key
//! per app; the data key encrypts that app's values. A copy of the database
//! alone reveals nothing, and the master key can later move to a KMS
//! without re-encrypting every value.
//!
//! Both layers are AES-256-GCM with a random 12-byte nonce. The associated
//! data binds each ciphertext to its place (app id, and the variable name),
//! so a value can't be moved to another app or name in the database.

use std::path::Path;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};

const NONCE: usize = 12;

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("the OS random number generator failed");
    b
}

pub(crate) fn seal(cipher: &Aes256Gcm, aad: &[u8], msg: &[u8]) -> Vec<u8> {
    let nonce = random::<NONCE>();
    let ct = cipher
        .encrypt(&Nonce::from(nonce), Payload { msg, aad })
        .expect("AES-GCM encryption can't fail for these sizes");
    let mut out = nonce.to_vec();
    out.extend_from_slice(&ct);
    out
}

pub(crate) fn open(cipher: &Aes256Gcm, aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>, String> {
    if sealed.len() < NONCE + 16 {
        return Err("sealed value is too short".into());
    }
    let (nonce, ct) = sealed.split_at(NONCE);
    let nonce: [u8; NONCE] = nonce.try_into().unwrap();
    cipher
        .decrypt(&Nonce::from(nonce), Payload { msg: ct, aad })
        .map_err(|_| "can't decrypt: wrong API_SECRET_KEY, or the data was changed".to_string())
}

pub(crate) fn cipher(key: &[u8]) -> Aes256Gcm {
    Aes256Gcm::new_from_slice(key).expect("keys are 32 bytes")
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn key_from_hex(hex: &str) -> Result<[u8; 32], String> {
    let hex = hex.trim();
    let bytes: Option<Vec<u8>> = (hex.len() == 64 && hex.is_ascii())
        .then(|| (0..32).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()).collect())
        .flatten();
    let bytes = bytes.ok_or("want 64 hex digits (make one with: openssl rand -hex 32)")?;
    Ok(bytes.try_into().expect("64 hex digits are 32 bytes"))
}

/// The key in `path`, created (readable only by this user) if missing.
/// Returns whether it was created.
pub(crate) fn key_file(path: &Path) -> Result<([u8; 32], bool), String> {
    let failed = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    match std::fs::read_to_string(path) {
        Ok(text) => key_from_hex(&text).map(|k| (k, false)).map_err(|e| failed(&e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let raw = random::<32>();
            save_key(path, &raw).map_err(|e| failed(&e))?;
            Ok((raw, true))
        }
        Err(e) => Err(failed(&e)),
    }
}

/// Writes a key to a new file only this user can read.
pub(crate) fn save_key(path: &Path, raw: &[u8; 32]) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    write_private(path, &format!("{}\n", hex(raw)))
}

/// The service's master key.
#[derive(Clone)]
pub struct MasterKey {
    cipher: Aes256Gcm,
    /// Env keys are made from it.
    raw: [u8; 32],
}

impl MasterKey {
    /// 64 hex digits.
    pub fn from_hex(hex: &str) -> Result<MasterKey, String> {
        let raw = key_from_hex(hex)?;
        Ok(MasterKey { cipher: cipher(&raw), raw })
    }

    /// The key that seals app secrets in the bucket, for nodes. Made from
    /// the master key, so it needs no storage of its own, and a node that
    /// has it can't work back to the master key, or on to the key of the
    /// next `generation`: each node removed starts one.
    pub fn env_key(&self, generation: u64) -> store::envseal::EnvKey {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(b"dod fleet env key v1\0");
        h.update(self.raw);
        if generation > 0 {
            h.update(generation.to_be_bytes());
        }
        store::envseal::EnvKey::from_bytes(h.finalize().into())
    }

    /// The key in `path`, created (readable only by this user) if missing.
    /// Returns whether it was created.
    pub fn load_or_create(path: &Path) -> Result<(MasterKey, bool), String> {
        let (raw, created) = key_file(path)?;
        Ok((MasterKey { cipher: cipher(&raw), raw }, created))
    }

    /// For a backup.
    pub(crate) fn to_hex(&self) -> String {
        hex(&self.raw)
    }

    /// The secret of an account's authenticator app, to store.
    pub(crate) fn seal_two_step(&self, user_id: i64, secret: &[u8]) -> Vec<u8> {
        seal(&self.cipher, format!("two-step:{user_id}").as_bytes(), secret)
    }

    pub(crate) fn open_two_step(&self, user_id: i64, sealed: &[u8]) -> Result<Vec<u8>, String> {
        open(&self.cipher, format!("two-step:{user_id}").as_bytes(), sealed)
    }

    /// A webhook's address, to store. `place`: the team's id, 0 for the
    /// server.
    pub(crate) fn seal_webhook(&self, place: i64, url: &str) -> Vec<u8> {
        seal(&self.cipher, format!("alert-webhook:{place}").as_bytes(), url.as_bytes())
    }

    pub(crate) fn open_webhook(&self, place: i64, sealed: &[u8]) -> Result<String, String> {
        let bytes = open(&self.cipher, format!("alert-webhook:{place}").as_bytes(), sealed)?;
        String::from_utf8(bytes).map_err(|_| "decrypted value is not UTF-8".into())
    }

    /// A log drain's address and headers, to store.
    pub(crate) fn seal_drain(&self, place: i64, target: &[u8]) -> Vec<u8> {
        seal(&self.cipher, format!("log-drain:{place}").as_bytes(), target)
    }

    pub(crate) fn open_drain(&self, place: i64, sealed: &[u8]) -> Result<Vec<u8>, String> {
        open(&self.cipher, format!("log-drain:{place}").as_bytes(), sealed)
    }

    /// The keys of this server's GitHub App, to store.
    pub(crate) fn seal_github(&self, app: &[u8]) -> Vec<u8> {
        seal(&self.cipher, b"github-app", app)
    }

    pub(crate) fn open_github(&self, sealed: &[u8]) -> Result<Vec<u8>, String> {
        open(&self.cipher, b"github-app", sealed)
    }

    /// A new data key for `app_id`, and its wrapped form to store.
    pub fn new_data_key(&self, app_id: i64) -> (DataKey, Vec<u8>) {
        let raw = random::<32>();
        let wrapped = seal(&self.cipher, &app_aad(app_id), &raw);
        (DataKey { cipher: cipher(&raw), app_id }, wrapped)
    }

    pub fn unwrap_data_key(&self, app_id: i64, wrapped: &[u8]) -> Result<DataKey, String> {
        let raw = open(&self.cipher, &app_aad(app_id), wrapped)?;
        if raw.len() != 32 {
            return Err("bad data key".into());
        }
        Ok(DataKey { cipher: cipher(&raw), app_id })
    }
}

fn app_aad(app_id: i64) -> Vec<u8> {
    format!("app-key:{app_id}").into_bytes()
}

/// One app's key.
pub struct DataKey {
    cipher: Aes256Gcm,
    app_id: i64,
}

impl DataKey {
    fn aad(&self, name: &str) -> Vec<u8> {
        format!("secret:{}:{name}", self.app_id).into_bytes()
    }

    pub fn seal(&self, name: &str, value: &str) -> Vec<u8> {
        seal(&self.cipher, &self.aad(name), value.as_bytes())
    }

    pub fn open(&self, name: &str, sealed: &[u8]) -> Result<String, String> {
        let bytes = open(&self.cipher, &self.aad(name), sealed)?;
        String::from_utf8(bytes).map_err(|_| "decrypted value is not UTF-8".into())
    }
}

#[cfg(unix)]
fn write_private(p: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(p)?;
    f.write_all(text.as_bytes())
}

#[cfg(not(unix))]
fn write_private(p: &Path, text: &str) -> std::io::Result<()> {
    std::fs::write(p, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_trip_and_stay_in_place() {
        let master = MasterKey::from_hex(&"ab".repeat(32)).unwrap();
        let (key, wrapped) = master.new_data_key(7);
        let sealed = key.seal("DB_PASSWORD", "hunter2");
        assert!(!sealed.windows(7).any(|w| w == b"hunter2"));
        assert_ne!(key.seal("DB_PASSWORD", "hunter2"), sealed, "nonces are random");

        let again = master.unwrap_data_key(7, &wrapped).unwrap();
        assert_eq!(again.open("DB_PASSWORD", &sealed).unwrap(), "hunter2");
        // Moved to another name or app, or under another master key: refused.
        assert!(again.open("OTHER", &sealed).is_err());
        assert!(master.unwrap_data_key(8, &wrapped).is_err());
        let other = MasterKey::from_hex(&"cd".repeat(32)).unwrap();
        assert!(other.unwrap_data_key(7, &wrapped).is_err());
        let mut tampered = sealed.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(again.open("DB_PASSWORD", &tampered).is_err());

        assert!(MasterKey::from_hex("short").is_err());

        // The env key is the master key's, and not the master key.
        assert_eq!(master.env_key(0).to_hex(), MasterKey::from_hex(&"ab".repeat(32)).unwrap().env_key(0).to_hex());
        assert_ne!(master.env_key(0).to_hex(), "ab".repeat(32));
        assert_ne!(master.env_key(1).to_hex(), master.env_key(0).to_hex());
        assert_ne!(master.env_key(1).to_hex(), master.env_key(2).to_hex());
        assert_ne!(master.env_key(0).to_hex(), other.env_key(0).to_hex());
    }

    #[test]
    fn key_file_is_created_once() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("k/secret.key");
        let (a, created) = MasterKey::load_or_create(&p).unwrap();
        assert!(created);
        let (b, created) = MasterKey::load_or_create(&p).unwrap();
        assert!(!created);
        let (key, wrapped) = a.new_data_key(1);
        let sealed = key.seal("X", "y");
        assert_eq!(b.unwrap_data_key(1, &wrapped).unwrap().open("X", &sealed).unwrap(), "y");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
}
