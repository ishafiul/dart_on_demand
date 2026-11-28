//! Apps as files in one directory: `<name>.aot`, and optionally `<name>.toml`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Deserialize;

use super::limits::{Limits, Size};
use super::{AppSpec, Catalog};

pub struct DirCatalog {
    pub dir: PathBuf,
    /// Limits for apps whose `.toml` doesn't set them.
    pub defaults: Limits,
}

/// `apps/<name>.toml`. Every key is optional.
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
pub(crate) struct AppFile {
    pub memory: Option<Size>,
    pub cpu: Option<f64>,
    pub open_files: Option<u64>,
    pub processes: Option<u64>,
    pub network: Option<bool>,
    pub subprocess: Option<bool>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

impl DirCatalog {
    fn artifact(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.aot"))
    }
}

impl Catalog for DirCatalog {
    fn exists(&self, name: &str) -> bool {
        self.artifact(name).is_file()
    }

    fn load(&self, name: &str) -> Result<Option<AppSpec>, String> {
        let artifact = self.artifact(name);
        if !artifact.is_file() {
            return Ok(None);
        }
        let settings = self.dir.join(format!("{name}.toml"));
        let file: AppFile = match std::fs::read_to_string(&settings) {
            Ok(text) => toml::from_str(&text).map_err(|e| format!("{}: {}", settings.display(), e.message()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => AppFile::default(),
            Err(e) => return Err(format!("{}: {e}", settings.display())),
        };
        for key in file.env.keys() {
            if super::limits::RESERVED_ENV.contains(&key.as_str()) {
                return Err(format!("{}: env {key} is set by the runtime", settings.display()));
            }
        }
        let limits = self.defaults.with(&file)?;
        Ok(Some(AppSpec { name: name.to_string(), artifact, limits, env: file.env }))
    }

    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                (p.extension()? == "aot").then(|| p.file_stem()?.to_str().map(String::from))?
            })
            .collect();
        v.sort();
        v
    }

    fn describe(&self) -> String {
        self.dir.display().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog(files: &[(&str, &str)]) -> (DirCatalog, PathBuf) {
        let dir = std::env::temp_dir().join(format!("catalog-test-{}-{}", std::process::id(), files.len()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, body) in files {
            std::fs::write(dir.join(name), body).unwrap();
        }
        (DirCatalog { dir: dir.clone(), defaults: Limits::default() }, dir)
    }

    #[test]
    fn reads_settings_and_env() {
        let (c, dir) = catalog(&[
            ("a.aot", ""),
            ("a.toml", "memory = \"64MB\"\ncpu = 0.5\nnetwork = false\n[env]\nDATABASE_URL = \"x\"\n"),
        ]);
        let s = c.load("a").unwrap().unwrap();
        assert_eq!(s.limits.memory, Some(64 << 20));
        assert_eq!(s.limits.cpu, Some(0.5));
        assert!(!s.limits.network);
        assert_eq!(s.env.get("DATABASE_URL").map(String::as_str), Some("x"));
        assert!(c.load("missing").unwrap().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_bad_settings() {
        let (c, dir) = catalog(&[
            ("a.aot", ""),
            ("a.toml", "memroy = \"64MB\"\n"),
            ("b.aot", ""),
            ("b.toml", "[env]\nAPP_SOCKET = \"/x\"\n"),
            ("c.aot", ""),
            ("c.toml", "cpu = -1\n"),
        ]);
        assert!(c.load("a").unwrap_err().contains("memroy"));
        assert!(c.load("b").unwrap_err().contains("APP_SOCKET"));
        assert!(c.load("c").unwrap_err().contains("cpu"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
