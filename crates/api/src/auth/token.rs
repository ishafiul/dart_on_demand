//! API tokens: `dod_` and 48 random hex digits.
//!
//! Only the sha256 of a token is stored. A plain hash is enough here: the
//! token is 192 random bits, so there is nothing to brute-force (salted slow
//! hashes like argon2 are for passwords people choose).

use sha2::{Digest, Sha256};

pub const PREFIX: &str = "dod_";
/// Node tokens, which can only fetch app secrets.
pub const NODE_PREFIX: &str = "dodn_";

pub struct NewToken {
    /// Shown once, to the user.
    pub raw: String,
    pub hash: String,
    /// `dod_1a2b3c4d`, to tell tokens apart in a list.
    pub prefix: String,
}

pub fn generate() -> NewToken {
    generate_with(PREFIX)
}

pub fn generate_with(prefix: &str) -> NewToken {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).expect("the OS random number generator failed");
    let raw = format!("{prefix}{}", hex(&bytes));
    NewToken { hash: hash(&raw), prefix: raw[..prefix.len() + 8].to_string(), raw }
}

/// An id nobody can guess.
pub fn random_id() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the OS random number generator failed");
    hex(&bytes)
}

pub fn hash(raw: &str) -> String {
    hex(&Sha256::digest(raw.as_bytes()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_random_and_hashed() {
        let a = generate();
        let b = generate();
        assert_ne!(a.raw, b.raw);
        assert!(a.raw.starts_with("dod_") && a.raw.len() == 52);
        assert_eq!(a.hash, hash(&a.raw));
        assert!(a.raw.starts_with(&a.prefix));
    }
}
