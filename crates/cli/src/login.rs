//! Where `dod login` keeps the service's address and your token:
//! `~/.config/dod/config.toml` (or `$XDG_CONFIG_HOME/dod`), readable only
//! by you. `DOD_API` and `DOD_TOKEN` override it, e.g. in CI.
//!
//! The saved token is only ever sent to the address it was saved for.

use std::path::PathBuf;

use serde::Deserialize;

#[derive(Deserialize, Default, Clone)]
pub struct Login {
    pub api: String,
    pub token: String,
}

pub fn path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("dod").join("config.toml"))
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// What `dod login` saved, possibly nothing.
pub fn saved() -> Login {
    path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
}

/// The login to use: `DOD_API` / `DOD_TOKEN`, else the saved one. None if
/// there's no token; an error if the saved token is for another server.
pub fn load() -> Result<Option<Login>, String> {
    choose(saved(), var("DOD_API"), var("DOD_TOKEN"))
}

fn choose(saved: Login, api: Option<String>, token: Option<String>) -> Result<Option<Login>, String> {
    let login = match (api, token) {
        (Some(api), None) if !saved.token.is_empty() && !same_server(&api, &saved.api) => {
            return Err(format!(
                "DOD_API is {api}, but you're signed in to {}: set DOD_TOKEN too, or run `dod login --api {api}`",
                saved.api
            ));
        }
        (api, token) => Login { api: api.unwrap_or(saved.api), token: token.unwrap_or(saved.token) },
    };
    Ok((!login.token.is_empty() && !login.api.is_empty()).then_some(login))
}

fn same_server(a: &str, b: &str) -> bool {
    a.trim().trim_end_matches('/') == b.trim().trim_end_matches('/')
}

/// What `dod` takes from a project's `.env`: where the SDKs are. Nothing
/// about the server or your login, since a cloned project's `.env` was
/// written by someone else.
const FROM_ENV_FILE: [&str; 2] = ["DART_SDK", "FLUTTER_ROOT"];

/// Reads `.env` in this directory or a parent (variables already set win).
/// Returns its folder.
pub fn read_env_file() -> Option<PathBuf> {
    let path = env_file()?;
    for (name, value) in dotenvy::from_path_iter(&path).ok()?.flatten() {
        if FROM_ENV_FILE.contains(&name.as_str()) && std::env::var_os(&name).is_none() {
            std::env::set_var(name, value);
        }
    }
    path.parent().map(PathBuf::from)
}

fn env_file() -> Option<PathBuf> {
    let dir = std::env::current_dir().ok()?;
    dir.ancestors().map(|d| d.join(".env")).find(|p| p.is_file())
}

pub fn save(l: &Login) -> Result<PathBuf, String> {
    let p = path().ok_or("no home directory to save the login in")?;
    let dir = p.parent().unwrap();
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let text = format!("api = {}\ntoken = {}\n", quote(&l.api), quote(&l.token));
    write_private(&p, &text).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(p)
}

/// Removes the saved login; false if there was none.
pub fn forget() -> Result<bool, String> {
    let Some(p) = path() else { return Ok(false) };
    match std::fs::remove_file(&p) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

/// A TOML basic string.
fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(unix)]
fn write_private(p: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(p)?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(text.as_bytes())
}

#[cfg(not(unix))]
fn write_private(p: &std::path::Path, text: &str) -> std::io::Result<()> {
    std::fs::write(p, text)
}

#[cfg(test)]
mod tests {
    use super::{choose, Login};

    #[test]
    fn a_saved_token_goes_only_to_its_server() {
        let saved = || Login { api: "https://mine.example".into(), token: "dod_saved".into() };
        let some = |s: &str| Some(s.to_string());
        let pick = |api, token| choose(saved(), api, token).map(|l| l.map(|l| (l.api, l.token)));
        assert_eq!(pick(None, None), Ok(Some(("https://mine.example".into(), "dod_saved".into()))));
        assert!(pick(some("https://evil.example"), None).is_err());
        assert_eq!(pick(some("https://mine.example/"), None), Ok(Some(("https://mine.example/".into(), "dod_saved".into()))));
        assert_eq!(pick(some("https://ci.example"), some("dod_ci")), Ok(Some(("https://ci.example".into(), "dod_ci".into()))));
        assert_eq!(choose(Login::default(), some("https://x.example"), None).map(|l| l.is_none()), Ok(true));
    }

    #[test]
    fn quotes_round_trip() {
        let text = format!("api = {}\ntoken = {}\n", super::quote("http://a\"b"), super::quote("dod_x\\y"));
        let l: super::Login = toml::from_str(&text).unwrap();
        assert_eq!((l.api.as_str(), l.token.as_str()), ("http://a\"b", "dod_x\\y"));
    }
}
