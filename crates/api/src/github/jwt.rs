//! The two signed tokens (JWT, RS256) there are: the one that says we are the
//! GitHub App, and the one GitHub gives a workflow run to say what it is.

use base64::prelude::{Engine, BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD as URL};
use ring::signature::{RsaKeyPair, RsaPublicKeyComponents, RSA_PKCS1_2048_8192_SHA256, RSA_PKCS1_SHA256};
use serde::Deserialize;
use serde_json::{json, Value};

/// Clocks may differ by this many seconds.
const LEEWAY: i64 = 60;

/// Says for a few minutes that we are the App `id`.
pub fn for_app(id: u64, pem: &str, now: i64) -> Result<String, String> {
    let der: String = pem.lines().filter(|l| !l.starts_with("-----")).map(str::trim).collect();
    let der = BASE64_STANDARD.decode(der).map_err(|e| format!("the GitHub App's key: {e}"))?;
    let key = RsaKeyPair::from_der(&der).or_else(|_| RsaKeyPair::from_pkcs8(&der)).map_err(|e| format!("the GitHub App's key: {e}"))?;
    sign(&key, &json!({ "alg": "RS256", "typ": "JWT" }), &json!({ "iss": id.to_string(), "iat": now - LEEWAY, "exp": now + 540 }))
}

fn sign(key: &RsaKeyPair, header: &Value, claims: &Value) -> Result<String, String> {
    let text = format!("{}.{}", URL.encode(header.to_string()), URL.encode(claims.to_string()));
    let mut signature = vec![0; key.public().modulus_len()];
    key.sign(&RSA_PKCS1_SHA256, &ring::rand::SystemRandom::new(), text.as_bytes(), &mut signature)
        .map_err(|_| "signing with the GitHub App's key failed".to_string())?;
    Ok(format!("{text}.{}", URL.encode(signature)))
}

/// A key that signs runs' identities.
#[derive(Clone, Deserialize)]
pub struct Key {
    pub kid: String,
    kty: String,
    n: String,
    e: String,
}

/// What GitHub says about a workflow run.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Run {
    iss: String,
    /// Who the run asked it for: our address.
    pub aud: String,
    exp: i64,
    #[serde(default)]
    nbf: i64,
    pub repository: String,
    pub repository_id: String,
    /// `refs/heads/main`, `refs/pull/7/merge`.
    #[serde(rename = "ref", default)]
    pub git_ref: String,
    pub event_name: String,
    #[serde(default)]
    pub actor: String,
}

/// The id of the key that signed it, before anything in it is believed.
pub fn key_id(token: &str) -> Option<String> {
    let header: Value = serde_json::from_slice(&URL.decode(token.split('.').next()?).ok()?).ok()?;
    // Only this one: never what a token says about itself.
    (header["alg"] == "RS256").then(|| header["kid"].as_str().map(String::from))?
}

/// The run, if `key` signed it and it's valid at `now`.
pub fn run(token: &str, key: &Key, issuer: &str, now: i64) -> Option<Run> {
    let (text, signature) = token.rsplit_once('.')?;
    let (_, claims) = text.split_once('.')?;
    if key.kty != "RSA" {
        return None;
    }
    let (n, e) = (URL.decode(&key.n).ok()?, URL.decode(&key.e).ok()?);
    RsaPublicKeyComponents { n, e }.verify(&RSA_PKCS1_2048_8192_SHA256, text.as_bytes(), &URL.decode(signature).ok()?).ok()?;
    let r: Run = serde_json::from_slice(&URL.decode(claims).ok()?).ok()?;
    (r.iss == issuer && r.exp > now - LEEWAY && r.nbf <= now + LEEWAY).then_some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEM: &str = include_str!("../../tests/support/github-app.pem");
    const NOW: i64 = 1_800_000_000;

    fn pair() -> RsaKeyPair {
        let der: String = PEM.lines().filter(|l| !l.starts_with("-----")).collect();
        RsaKeyPair::from_der(&BASE64_STANDARD.decode(der).unwrap()).unwrap()
    }

    fn public() -> Key {
        let c = ring::rsa::PublicKeyComponents::<Vec<u8>>::from(pair().public());
        Key { kid: "k".into(), kty: "RSA".into(), n: URL.encode(c.n), e: URL.encode(c.e) }
    }

    fn claims() -> Value {
        json!({ "iss": "https://issuer", "aud": "https://deploy.example.com", "exp": NOW + 300, "nbf": NOW - 5, "repository": "me/shop",
            "repository_id": "7", "ref": "refs/heads/main", "event_name": "push", "actor": "me" })
    }

    fn signed(header: Value, claims: Value) -> String {
        sign(&pair(), &header, &claims).unwrap()
    }

    #[test]
    fn a_run_is_what_github_signed() {
        let rs = || json!({ "alg": "RS256", "kid": "k" });
        let good = signed(rs(), claims());
        assert_eq!(key_id(&good).as_deref(), Some("k"));
        let r = run(&good, &public(), "https://issuer", NOW).unwrap();
        assert_eq!((r.repository_id.as_str(), r.git_ref.as_str()), ("7", "refs/heads/main"));

        // Over, not yet valid, or from someone else
        assert!(run(&good, &public(), "https://issuer", NOW + 400).is_none());
        assert!(run(&good, &public(), "https://issuer", NOW - 400).is_none());
        assert!(run(&good, &public(), "https://other", NOW).is_none());
        // Changed after it was signed
        let mut other = claims();
        other["repository_id"] = "8".into();
        let parts: Vec<&str> = good.split('.').collect();
        let forged = format!("{}.{}.{}", parts[0], URL.encode(other.to_string()), parts[2]);
        assert!(run(&forged, &public(), "https://issuer", NOW).is_none());
        // Signed in no way, or in one we don't know
        assert_eq!(key_id(&signed(json!({ "alg": "none", "kid": "k" }), claims())), None);
        assert_eq!(key_id(&signed(json!({ "alg": "HS256", "kid": "k" }), claims())), None);
        for junk in ["", ".", "..", "a.b.c", "dod_123"] {
            assert!(key_id(junk).is_none() && run(junk, &public(), "https://issuer", NOW).is_none(), "{junk}");
        }
    }

    #[test]
    fn the_app_signs_with_its_key() {
        let t = for_app(12, PEM, NOW).unwrap();
        let (text, signature) = t.rsplit_once('.').unwrap();
        let c = ring::rsa::PublicKeyComponents::<Vec<u8>>::from(pair().public());
        c.verify(&RSA_PKCS1_2048_8192_SHA256, text.as_bytes(), &URL.decode(signature).unwrap()).unwrap();
        let claims: Value = serde_json::from_slice(&URL.decode(text.split('.').nth(1).unwrap()).unwrap()).unwrap();
        assert_eq!((claims["iss"].as_str(), claims["exp"].as_i64()), (Some("12"), Some(NOW + 540)));
        assert!(for_app(12, "-----BEGIN RSA PRIVATE KEY-----\nAAAA\n", NOW).is_err());
    }
}
