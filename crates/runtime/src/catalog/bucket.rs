//! The node's view of a bucket of deployed apps (see `store::bucket` for the
//! layout and the CLI that writes it).
//!
//! It keeps every app's live manifest in memory, re-read every
//! `RUNTIME_DEPLOY_POLL`, so `exists` and `revision` never touch the bucket.
//! On a cold start it reads the app's `current.json` and downloads the build
//! into a local cache keyed by hash, checking the hash.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use store::blob::BlobStore;
use store::bucket::{sha256_file, Bucket, Built, Manifest};
use store::settings::parse_settings;

use super::secrets::SecretsClient;
use super::{AppSpec, Catalog, Limits, Revision};
use crate::telemetry::log::{log, Event};

/// The node's view of a bucket.
pub struct BucketCatalog {
    bucket: Bucket,
    /// Local copies of builds: `<cache>/<sha256>.aot`.
    cache: PathBuf,
    defaults: Limits,
    /// This node's Dart version and platform; builds must match.
    node: Built,
    /// Every app's live manifest, refreshed by [`BucketCatalog::watch`].
    index: RwLock<HashMap<String, Manifest>>,
    /// Where apps with secrets get them; None if this node has no access.
    secrets: Option<SecretsClient>,
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

impl BucketCatalog {
    pub fn open(
        store: Arc<dyn BlobStore>,
        cache: PathBuf,
        defaults: Limits,
        node: Built,
        secrets: Option<SecretsClient>,
    ) -> Result<Arc<BucketCatalog>, String> {
        std::fs::create_dir_all(&cache).map_err(|e| format!("cache {}: {e}", cache.display()))?;
        let cache = std::fs::canonicalize(&cache).map_err(|e| format!("cache {}: {e}", cache.display()))?;
        let c =
            Arc::new(BucketCatalog { bucket: Bucket::new(store), cache, defaults, node, index: RwLock::default(), secrets });
        // The bucket server may come up after the node: start anyway, the poller retries.
        if let Err(e) = c.refresh(false) {
            log(Event::Warn, "-", format!("{e}; retrying every poll"));
        }
        Ok(c)
    }

    /// Re-reads every app's `current.json`. With `report`, logs what changed.
    pub fn refresh(&self, report: bool) -> Result<(), String> {
        let next: HashMap<String, Manifest> = self.bucket.live()?.into_iter().map(|m| (m.app.clone(), m)).collect();
        let mut index = self.index.write().unwrap();
        if report {
            for (app, m) in &next {
                match index.get(app) {
                    None => log(Event::Info, app, format!("deployed {} ({})", m.version, crate::telemetry::format::mb(m.size))),
                    Some(old) if old.version != m.version => {
                        log(Event::Info, app, format!("new version {} -> {}", old.version, m.version))
                    }
                    Some(old) if old.secrets != m.secrets => log(Event::Info, app, "env changed"),
                    _ => {}
                }
            }
            for app in index.keys().filter(|a| !next.contains_key(*a)) {
                log(Event::Info, app, "removed from the bucket");
            }
        }
        *index = next;
        Ok(())
    }

    /// Refreshes the index every `every`, on its own thread. While the bucket
    /// can't be read, apps keep their last known version; an error is logged
    /// when it changes, and once when the bucket is back.
    pub fn watch(self: &Arc<Self>, every: Duration) {
        let c = self.clone();
        std::thread::Builder::new()
            .name("deploy-poll".into())
            .spawn(move || {
                let mut last_err: Option<String> = None;
                loop {
                    std::thread::sleep(every);
                    match c.refresh(true) {
                        Ok(()) => {
                            if last_err.take().is_some() {
                                log(Event::Info, "-", format!("{} is reachable again", c.bucket.store.describe()));
                            }
                        }
                        Err(e) => {
                            if last_err.as_deref() != Some(e.as_str()) {
                                log(Event::Warn, "-", format!("{e}; apps keep their last known version"));
                                last_err = Some(e);
                            }
                        }
                    }
                }
            })
            .expect("spawn deploy poller");
    }

    /// A snapshot runs only on the Dart version and platform it was built for.
    fn check_compatible(&self, m: &Manifest) -> Result<(), String> {
        if !m.target.is_empty() && m.target != self.node.target {
            return Err(format!(
                "version {} was built for {}, this node is {} (build it on a {} machine)",
                m.version, m.target, self.node.target, self.node.target
            ));
        }
        if !m.dart.is_empty() && !self.node.dart.is_empty() && m.dart != self.node.dart {
            return Err(format!(
                "version {} was built with Dart {}, this node runs Dart {} (use the same SDK for dod and the node)",
                m.version, m.dart, self.node.dart
            ));
        }
        Ok(())
    }

    /// The build on local disk, downloaded and checked if needed.
    fn local_build(&self, m: &Manifest) -> Result<PathBuf, String> {
        if m.build.len() != 64 || !m.build.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("version {}: bad build hash", m.version));
        }
        let path = self.cache.join(format!("{}.aot", m.build));
        if std::fs::metadata(&path).is_ok_and(|md| md.len() == m.size) {
            return Ok(path);
        }
        let tmp = self.cache.join(format!(".tmp-{}-{}", std::process::id(), TMP_SEQ.fetch_add(1, Ordering::Relaxed)));
        let result = (|| {
            if !self.bucket.fetch_build(&m.build, &tmp)? {
                return Err(format!("build {} is missing from the bucket", &m.build[..12]));
            }
            let (sha, _) = sha256_file(&tmp)?;
            if sha != m.build {
                return Err(format!("build {} is corrupt in the bucket (got {})", &m.build[..12], &sha[..12]));
            }
            std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result.map(|_| path)
    }
}

impl Catalog for BucketCatalog {
    fn exists(&self, name: &str) -> bool {
        self.index.read().unwrap().contains_key(name)
    }

    fn load(&self, name: &str) -> Result<Option<AppSpec>, String> {
        // Read the bucket, not the index: a cold start right after a deploy
        // gets the new version even before the next poll.
        let Some(m) = self.bucket.current(name)? else {
            self.index.write().unwrap().remove(name);
            return Ok(None);
        };
        self.check_compatible(&m)?;
        let s = parse_settings(&m.settings, &self.defaults).map_err(|e| format!("version {}: {e}", m.version))?;
        let mut env = s.env;
        if m.secrets > 0 {
            let client = self.secrets.as_ref().ok_or(
                "it has secrets in the deploy service, and this node can't fetch them: set RUNTIME_API and RUNTIME_NODE_TOKEN",
            )?;
            env.extend(client.fetch(name, m.secrets)?); // over the settings file's [env]
        }
        let artifact = self.local_build(&m)?;
        let version = Some(m.revision());
        self.index.write().unwrap().insert(name.to_string(), m);
        Ok(Some(AppSpec {
            name: name.to_string(),
            artifact,
            limits: s.limits,
            env,
            listen: s.listen,
            args: s.args,
            version,
        }))
    }

    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.index.read().unwrap().keys().cloned().collect();
        v.sort();
        v
    }

    fn describe(&self) -> String {
        self.bucket.store.describe()
    }

    fn revision(&self, name: &str) -> Revision {
        match self.index.read().unwrap().get(name) {
            Some(m) => Revision::Is(m.revision()),
            None => Revision::Missing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use store::blob::FsStore;

    fn setup(tag: &str) -> (Bucket, PathBuf) {
        let root = std::env::temp_dir().join(format!("bucket-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&root.join("bucket")).unwrap());
        (Bucket::new(store), root)
    }

    fn snapshot(root: &Path, name: &str, body: &[u8]) -> PathBuf {
        let p = root.join(name);
        let mut b = b"\x7fELF".to_vec();
        b.extend_from_slice(body);
        std::fs::write(&p, b).unwrap();
        p
    }

    #[test]
    fn catalog_downloads_and_checks_builds() {
        let (b, root) = setup("catalog");
        let v1 = snapshot(&root, "v1.aot", b"one");
        let d = b.deploy("hello", &v1, "[env]\nGREETING = \"hi\"\n").unwrap();
        let node = Built { dart: "3.14.1".into(), target: "linux-x64".into() };
        let c = BucketCatalog::open(b.store.clone(), root.join("cache"), Limits::default(), node, None).unwrap();
        assert!(c.exists("hello") && !c.exists("nope"));
        assert_eq!(c.revision("hello"), Revision::Is(d.manifest.version.clone()));
        assert_eq!(c.revision("nope"), Revision::Missing);

        let spec = c.load("hello").unwrap().unwrap();
        assert_eq!(std::fs::read(&spec.artifact).unwrap(), std::fs::read(&v1).unwrap());
        assert_eq!(spec.env.get("GREETING").map(String::as_str), Some("hi"));
        assert_eq!(spec.version, Some(d.manifest.version.clone()));

        // A build changed in the bucket is refused.
        let cached = spec.artifact.clone();
        std::fs::remove_file(&cached).unwrap();
        let in_bucket = root.join("bucket").join(format!("builds/{}.aot", d.manifest.build));
        let mut bytes = std::fs::read(&in_bucket).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(&in_bucket, bytes).unwrap();
        assert!(c.load("hello").unwrap_err().contains("corrupt"));

        // Another platform or Dart version is refused.
        let other = Built { dart: "3.14.1".into(), target: "macos-arm64".into() };
        b.deploy_built("mac", &v1, "", &other).unwrap();
        assert!(c.load("mac").unwrap_err().contains("built for macos-arm64, this node is linux-x64"));
        let old = Built { dart: "3.12.0".into(), target: "linux-x64".into() };
        b.deploy_built("old", &v1, "", &old).unwrap();
        assert!(c.load("old").unwrap_err().contains("Dart 3.12.0, this node runs Dart 3.14.1"));

        // Secrets: a new revision is a new revision for the node, and a node
        // without access to the service says so.
        b.deploy_built("hello", &v1, "", &Built { dart: "3.14.1".into(), target: "linux-x64".into() }).unwrap();
        b.set_secrets("hello", 2).unwrap();
        c.refresh(false).unwrap();
        assert!(matches!(c.revision("hello"), Revision::Is(r) if r.ends_with("+env2")));
        assert!(c.load("hello").unwrap_err().contains("RUNTIME_NODE_TOKEN"));

        b.remove("hello").unwrap();
        assert!(c.load("hello").unwrap().is_none());
        assert!(!c.exists("hello"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
