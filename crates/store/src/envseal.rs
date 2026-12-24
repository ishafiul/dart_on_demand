//! App secrets, sealed for the bucket.
//!
//! The deploy service writes each app's secrets into the bucket, encrypted
//! with the fleet's env key, next to its code (`apps/<name>/env/<rev>.sealed`,
//! see [`crate::bucket::Bucket::put_env`]). A node that has the key starts the
//! app from the bucket alone, the way it gets the code: the deploy service
//! can be down, and the node can restart. The key comes from the deploy
//! service (`GET /v1/node/env-key`) and the node keeps it on disk; removing a
//! node replaces the key, and the others fetch the new one.
//!
//! AES-256-GCM with a random 12-byte nonce, over the JSON of the values. The
//! associated data binds a sealed file to its app and revision, so one can't
//! stand in for another app's, or for an older revision.

use std::collections::BTreeMap;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};

const NONCE: usize = 12;
/// First bytes of a sealed file: the format, for a later change of it.
const MAGIC: &[u8] = b"dodenv1\n";

/// The key that seals every app's secrets in the bucket.
#[derive(Clone)]
pub struct EnvKey {
    raw: [u8; 32],
}

impl std::fmt::Debug for EnvKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EnvKey(..)")
    }
}

impl EnvKey {
    pub fn from_bytes(raw: [u8; 32]) -> EnvKey {
        EnvKey { raw }
    }

    /// 64 hex digits.
    pub fn from_hex(hex: &str) -> Result<EnvKey, String> {
        let hex = hex.trim();
        let bytes: Option<Vec<u8>> = (hex.len() == 64 && hex.is_ascii())
            .then(|| (0..32).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()).collect())
            .flatten();
        let bytes = bytes.ok_or("an env key is 64 hex digits")?;
        Ok(EnvKey { raw: bytes.try_into().unwrap() })
    }

    pub fn to_hex(&self) -> String {
        self.raw.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Names the key without giving it away: nodes compare it with the
    /// deploy service's to know when theirs was replaced.
    pub fn id(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(b"dod env key id\0");
        h.update(self.raw);
        h.finalize()[..8].iter().map(|b| format!("{b:02x}")).collect()
    }

    fn cipher(&self) -> Aes256Gcm {
        Aes256Gcm::new_from_slice(&self.raw).expect("keys are 32 bytes")
    }

    /// The app's values at `revision`, sealed.
    pub fn seal(&self, app: &str, revision: u64, env: &BTreeMap<String, String>) -> Vec<u8> {
        let msg = serde_json::to_vec(env).expect("a map of strings serializes");
        let mut nonce = [0u8; NONCE];
        getrandom::fill(&mut nonce).expect("the OS random number generator failed");
        let ct = self
            .cipher()
            .encrypt(&Nonce::from(nonce), Payload { msg: &msg, aad: &aad(app, revision) })
            .expect("AES-GCM encryption can't fail for these sizes");
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        out
    }

    /// The values sealed by [`EnvKey::seal`] for this app and revision.
    pub fn open(&self, app: &str, revision: u64, sealed: &[u8]) -> Result<BTreeMap<String, String>, String> {
        let body = sealed.strip_prefix(MAGIC).ok_or("not a sealed env file")?;
        if body.len() < NONCE + 16 {
            return Err("the sealed env file is too short".into());
        }
        let (nonce, ct) = body.split_at(NONCE);
        let nonce: [u8; NONCE] = nonce.try_into().unwrap();
        let msg = self
            .cipher()
            .decrypt(&Nonce::from(nonce), Payload { msg: ct, aad: &aad(app, revision) })
            .map_err(|_| "can't decrypt the sealed env: another env key, or the file was changed".to_string())?;
        serde_json::from_slice(&msg).map_err(|e| format!("sealed env: {e}"))
    }
}

fn aad(app: &str, revision: u64) -> Vec<u8> {
    format!("dod-env:{app}:{revision}").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seals_for_one_app_and_revision() {
        let key = EnvKey::from_hex(&"ab".repeat(32)).unwrap();
        let env = BTreeMap::from([("DB_PASSWORD".to_string(), "hunter2".to_string())]);
        let sealed = key.seal("shop", 3, &env);
        assert!(!sealed.windows(7).any(|w| w == b"hunter2"));
        assert_eq!(key.open("shop", 3, &sealed).unwrap(), env);

        // Another app, another revision, another key, or changed: refused.
        assert!(key.open("blog", 3, &sealed).is_err());
        assert!(key.open("shop", 2, &sealed).is_err());
        assert!(EnvKey::from_hex(&"cd".repeat(32)).unwrap().open("shop", 3, &sealed).is_err());
        let mut tampered = sealed.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(key.open("shop", 3, &tampered).is_err());

        assert_eq!(EnvKey::from_hex(&key.to_hex()).unwrap().open("shop", 3, &sealed).unwrap(), env);
        assert!(EnvKey::from_hex("short").is_err());
    }
}
