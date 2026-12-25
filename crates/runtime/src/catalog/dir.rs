//! Apps as files in one directory: `<name>.aot`, or `<name>/bin/<name>.aot`
//! with its native libraries in `<name>/lib/` (what `dod build` makes), and
//! optionally `<name>.toml` (format: `store::settings::AppFile`).

use std::path::PathBuf;
use std::sync::Arc;

use store::settings::{parse_settings, RequestRules};

use super::{AppSpec, Catalog, Limits};

pub struct DirCatalog {
    pub dir: PathBuf,
    /// Limits for apps whose `.toml` doesn't set them.
    pub defaults: Limits,
}

impl DirCatalog {
    /// The snapshot, and the folder it runs from if it's in one.
    fn artifact(&self, name: &str) -> Option<(PathBuf, Option<PathBuf>)> {
        let plain = self.dir.join(format!("{name}.aot"));
        if plain.is_file() {
            return Some((plain, None));
        }
        let root = self.dir.join(name);
        let inside = root.join("bin").join(format!("{name}.aot"));
        inside.is_file().then_some((inside, Some(root)))
    }
}

impl Catalog for DirCatalog {
    fn all_settings(&self) -> std::collections::BTreeMap<String, String> {
        let text = |name: &str| std::fs::read_to_string(self.dir.join(format!("{name}.toml"))).unwrap_or_default();
        self.names().into_iter().map(|n| (n.clone(), text(&n))).collect()
    }

    fn request_rules(&self, name: &str) -> Arc<RequestRules> {
        // A small file, read again each time: this catalog is for development.
        let text = std::fs::read_to_string(self.dir.join(format!("{name}.toml"))).unwrap_or_default();
        Arc::new(store::settings::request_rules(&text))
    }

    fn exists(&self, name: &str) -> bool {
        self.artifact(name).is_some()
    }

    fn load(&self, name: &str) -> Result<Option<AppSpec>, String> {
        let Some((artifact, root)) = self.artifact(name) else { return Ok(None) };
        let settings = self.dir.join(format!("{name}.toml"));
        let text = match std::fs::read_to_string(&settings) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{}: {e}", settings.display())),
        };
        let s = parse_settings(&text, &self.defaults).map_err(|e| format!("{}: {e}", settings.display()))?;
        Ok(Some(AppSpec {
            name: name.to_string(),
            artifact,
            root,
            limits: s.limits,
            env: s.env,
            listen: s.listen,
            args: s.args,
            idle_timeout: s.idle_timeout,
            max_copies: s.max_copies,
            max_in_flight: s.max_in_flight,
            request_timeout: s.request_timeout,
            kv_of: None,
            kv: s.kv,
            objects: s.objects,
            queues: s.queue.into_iter().map(|q| q.name).collect(),
            postgres: s.postgres,
            main_domain: None,
            version: None,
        }))
    }

    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.is_dir() {
                    let name = p.file_name()?.to_str()?.to_string();
                    return p.join("bin").join(format!("{name}.aot")).is_file().then_some(name);
                }
                (p.extension()? == "aot").then(|| p.file_stem()?.to_str().map(String::from))?
            })
            .collect();
        v.sort();
        v.dedup();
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
        assert!(c.all_settings()["a"].starts_with("memory"));
        assert!(c.load("missing").unwrap().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn runs_a_build_folder_from_its_bin() {
        let (c, dir) = catalog(&[("plain.aot", ""), ("ffi.toml", "memory = \"64MB\"\n"), ("notes.txt", ""), ("more.txt", "")]);
        for (path, body) in [("ffi/bin/ffi.aot", ""), ("ffi/lib/libsqlite3.so", "lib"), ("junk/readme", "")] {
            std::fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
            std::fs::write(dir.join(path), body).unwrap();
        }
        assert_eq!(c.names(), ["ffi", "plain"]);
        let s = c.load("ffi").unwrap().unwrap();
        assert_eq!((s.artifact, s.root), (dir.join("ffi/bin/ffi.aot"), Some(dir.join("ffi"))));
        assert_eq!(s.limits.memory, Some(64 << 20), "settings next to the folder");
        assert!(c.load("plain").unwrap().unwrap().root.is_none());
        assert!(c.load("junk").unwrap().is_none());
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
