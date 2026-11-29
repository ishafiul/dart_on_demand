//! Passwords: Argon2id with a random salt (PHC strings), for signing in on
//! the service's pages. The CLI never sees a password.

use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::Argon2;

pub const MIN_LEN: usize = 10;

pub fn check(pw: &str) -> Result<(), String> {
    if pw.chars().count() < MIN_LEN {
        return Err(format!("use at least {MIN_LEN} characters"));
    }
    if pw.len() > 1024 {
        return Err("that's too long".into());
    }
    Ok(())
}

pub fn hash(pw: &str) -> String {
    Argon2::default().hash_password(pw.as_bytes()).expect("argon2 with default params").to_string()
}

pub fn verify(stored: &str, pw: &str) -> bool {
    PasswordHash::new(stored).is_ok_and(|h| Argon2::default().verify_password(pw.as_bytes(), &h).is_ok())
}

/// Spends the same time as a real check, for unknown emails.
pub fn verify_nothing(pw: &str) {
    static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let h = DUMMY.get_or_init(|| hash("not a real password"));
    let _ = verify(h, pw);
}

#[cfg(test)]
mod tests {
    #[test]
    fn hashes_verify() {
        let h = super::hash("correct horse battery");
        assert!(h.starts_with("$argon2id$"));
        assert!(super::verify(&h, "correct horse battery"));
        assert!(!super::verify(&h, "wrong"));
        assert!(!super::verify("garbage", "x"));
        assert!(super::check("short").is_err() && super::check("long enough!").is_ok());
    }
}
