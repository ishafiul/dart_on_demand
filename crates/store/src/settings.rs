//! An app's settings: what it may use (limits) and its environment.
//!
//! Written as TOML, in `apps/<name>.toml` or passed to `dod deploy
//! --settings`. How much of a limit is enforced depends on the platform; see
//! the runtime's `launcher`.

use std::collections::BTreeMap;

use serde::Deserialize;

/// Environment variables the runtime sets for every app.
pub const RESERVED_ENV: &[&str] = &["APP_SOCKET", "APP_NAME", "HOME", "TMPDIR", "PATH", "RUST_HTTP_LIB"];

#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    /// Resident memory, in bytes.
    pub memory: Option<u64>,
    /// CPU, in cores (0.5 = half of one core).
    pub cpu: Option<f64>,
    /// Open files and sockets.
    pub open_files: Option<u64>,
    /// Processes and threads (Linux).
    pub processes: Option<u64>,
    /// Outbound network (databases, APIs).
    pub network: bool,
    /// Running other programs.
    pub subprocess: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { memory: None, cpu: None, open_files: None, processes: None, network: true, subprocess: false }
    }
}

impl Limits {
    /// These defaults, overridden by an app's settings file.
    pub fn with(&self, f: &AppFile) -> Result<Limits, String> {
        if let Some(c) = f.cpu {
            if !(c > 0.0 && c.is_finite()) {
                return Err(format!("cpu must be a positive number of cores, got {c}"));
            }
        }
        Ok(Limits {
            memory: match &f.memory {
                Some(s) => s.bytes()?,
                None => self.memory,
            },
            cpu: f.cpu.or(self.cpu),
            open_files: f.open_files.or(self.open_files),
            processes: f.processes.or(self.processes),
            network: f.network.unwrap_or(self.network),
            subprocess: f.subprocess.unwrap_or(self.subprocess),
        })
    }
}

/// A settings file. Every key is optional.
///
/// ```toml
/// memory = "256MB"     # or "none"
/// cpu = 0.5            # cores (Linux cgroups)
/// open_files = 1024
/// processes = 32       # Linux cgroups
/// network = true       # outbound network
/// subprocess = false   # may the app run other programs
///
/// [env]
/// DATABASE_URL = "postgres://..."
/// ```
#[derive(Deserialize, Default, Debug)]
#[serde(deny_unknown_fields)]
pub struct AppFile {
    pub memory: Option<Size>,
    pub cpu: Option<f64>,
    pub open_files: Option<u64>,
    pub processes: Option<u64>,
    pub network: Option<bool>,
    pub subprocess: Option<bool>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// Settings text (empty for none) over `defaults`: the limits and the env.
pub fn parse_settings(text: &str, defaults: &Limits) -> Result<(Limits, BTreeMap<String, String>), String> {
    let file: AppFile = toml::from_str(text).map_err(|e| e.message().to_string())?;
    for key in file.env.keys() {
        if RESERVED_ENV.contains(&key.as_str()) {
            return Err(format!("env {key} is set by the runtime"));
        }
    }
    Ok((defaults.with(&file)?, file.env))
}

/// A size in a settings file: `"256MB"`, `"1.5GB"`, `"none"`, or bytes.
#[derive(Deserialize, Debug, Clone)]
#[serde(untagged)]
pub enum Size {
    Bytes(u64),
    Text(String),
}

impl Size {
    pub fn bytes(&self) -> Result<Option<u64>, String> {
        match self {
            Size::Bytes(b) => Ok(Some(*b)),
            Size::Text(t) => parse_size(t),
        }
    }
}

/// `"512MB"` (binary units: 1MB = 1024*1024), `"1.5g"`, `"65536"`, `"none"`.
pub fn parse_size(s: &str) -> Result<Option<u64>, String> {
    let t = s.trim().to_ascii_lowercase();
    if t == "none" || t == "unlimited" {
        return Ok(None);
    }
    let split = t.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    let n: f64 = num.parse().map_err(|_| format!("bad size {s:?}"))?;
    let mult: u64 = match unit.trim() {
        "" | "b" => 1,
        "k" | "kb" | "kib" => 1 << 10,
        "m" | "mb" | "mib" => 1 << 20,
        "g" | "gb" | "gib" => 1 << 30,
        _ => return Err(format!("bad size unit in {s:?} (use KB, MB, GB)")),
    };
    Ok(Some((n * mult as f64) as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(parse_size("512MB"), Ok(Some(512 << 20)));
        assert_eq!(parse_size("1.5g"), Ok(Some(3 << 29)));
        assert_eq!(parse_size("65536"), Ok(Some(65536)));
        assert_eq!(parse_size("none"), Ok(None));
        assert!(parse_size("12 parsecs").is_err());
        assert!(parse_size("MB").is_err());
    }
}
