//! The six-digit codes authenticator apps show (TOTP, RFC 6238, with what
//! every app supports: SHA-1, 30 seconds), and the QR code that sets one up.

use data_encoding::BASE32_NOPAD;
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;

use crate::login::pages::urlencode;

const STEP: i64 = 30;

fn code(secret: &[u8], step: i64) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("HMAC takes any key");
    mac.update(&step.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let at = (h[19] & 15) as usize;
    let n = u32::from_be_bytes([h[at] & 0x7f, h[at + 1], h[at + 2], h[at + 3]]);
    format!("{:06}", n % 1_000_000)
}

/// The time step `given` is the code of, at `now` (Unix seconds) or one step
/// before or after: clocks differ, and typing takes a moment.
pub fn step_of(secret: &[u8], given: &str, now: i64) -> Option<i64> {
    let now = now / STEP;
    (now - 1..=now + 1).find(|s| code(secret, *s) == given)
}

/// The secret as people type it into an app that can't scan.
pub fn text(secret: &[u8]) -> String {
    BASE32_NOPAD.encode(secret)
}

/// What the QR code holds. The host is in the name: some apps replace an
/// entry with the same issuer and account.
pub fn uri(secret: &[u8], email: &str, host: &str) -> String {
    let issuer = urlencode(&format!("Dart on Demand ({host})"));
    format!("otpauth://totp/{issuer}:{}?secret={}&issuer={issuer}", urlencode(email), text(secret))
}

/// A QR code of `text`: its width in modules, and an SVG path that fills the
/// dark ones.
pub fn qr(text: &str) -> Result<(i32, String), String> {
    let q = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium).map_err(|e| e.to_string())?;
    let mut path = String::new();
    for y in 0..q.size() {
        let mut x = 0;
        while x < q.size() {
            let dark = (x..q.size()).take_while(|x| q.get_module(*x, y)).count() as i32;
            if dark > 0 {
                path.push_str(&format!("M{x} {y}h{dark}v1h-{dark}z"));
            }
            x += dark.max(1);
        }
    }
    Ok((q.size(), path))
}

/// The code an app shows `ahead` steps from now, for tests.
pub fn shown(secret_text: &str, ahead: i64) -> String {
    let secret = BASE32_NOPAD.decode(secret_text.as_bytes()).expect("base32");
    code(&secret, chrono::Utc::now().timestamp() / STEP + ahead)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_the_standards() {
        // RFC 6238's SHA-1 examples, their last six digits.
        let secret = b"12345678901234567890";
        for (at, want) in [(59, "287082"), (1111111109, "081804"), (1234567890, "005924"), (20000000000, "353130")] {
            assert_eq!(code(secret, at / STEP), want);
            assert_eq!(step_of(secret, want, at), Some(at / STEP));
            assert_eq!(step_of(secret, want, at + STEP), Some(at / STEP));
            assert_eq!(step_of(secret, want, at + 2 * STEP), None);
        }
        assert_eq!(BASE32_NOPAD.decode(text(secret).as_bytes()).unwrap(), secret);
    }

    #[test]
    fn the_qr_code_fills_its_corners() {
        let (size, path) = qr(&uri(b"12345678901234567890", "ada@example.com", "deploy.example.com")).unwrap();
        assert!(size >= 21 && path.starts_with("M0 0h7v1h-7z") && path.contains(&format!("M{} 0h7", size - 7)));
    }
}
