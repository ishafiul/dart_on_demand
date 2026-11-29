//! Where `dod login` keeps the service's address and your token:
//! `~/.config/dod/config.toml` (or `$XDG_CONFIG_HOME/dod`), readable only
//! by you. `DOD_API` and `DOD_TOKEN` override it, e.g. in CI.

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

/// The saved login, with `DOD_API` / `DOD_TOKEN` on top. None if there's no token.
pub fn load() -> Option<Login> {
    let saved = saved();
    let login = Login { api: var("DOD_API").unwrap_or(saved.api), token: var("DOD_TOKEN").unwrap_or(saved.token) };
    (!login.token.is_empty() && !login.api.is_empty()).then_some(login)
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
    #[test]
    fn quotes_round_trip() {
        let text = format!("api = {}\ntoken = {}\n", super::quote("http://a\"b"), super::quote("dod_x\\y"));
        let l: super::Login = toml::from_str(&text).unwrap();
        assert_eq!((l.api.as_str(), l.token.as_str()), ("http://a\"b", "dod_x\\y"));
    }
}
