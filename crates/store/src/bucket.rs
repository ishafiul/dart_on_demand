//! Apps deployed into a bucket with `dod deploy`.
//!
//! Layout (see [`Bucket`]):
//!
//! ```text
//! builds/<sha256>.aot              a build, stored once by its hash
//! apps/<name>/versions/<v>.json    a deployed version: build + settings
//! apps/<name>/current.json         the live version (a copy of one above)
//! ```
//!
//! A deploy uploads the build if the bucket doesn't have it, writes the
//! version, then replaces `current.json`. That last write is the switch: a
//! node either sees the old version or the new one. Rollback writes an older
//! version back into `current.json`.
//!
//! The CLI writes with [`Bucket`]; a node reads with it (its `BucketCatalog`
//! keeps every app's manifest in memory and caches builds by hash).

use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::blob::BlobStore;
use crate::settings::{parse_settings, Limits};
use crate::valid_name;

/// One deployed version of an app.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Manifest {
    pub app: String,
    /// Short id of build + settings: the same build with other settings is
    /// another version.
    pub version: String,
    /// sha256 of the `.aot`, hex.
    pub build: String,
    pub size: u64,
    /// Unix seconds.
    pub deployed_at: u64,
    /// The app's settings file (`<name>.toml` text), empty for defaults.
    #[serde(default)]
    pub settings: String,
    /// Dart version that compiled it (`3.14.1`); empty if unknown. A node
    /// runs it only with the same `dartaotruntime` version.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dart: String,
    /// `<os>-<arch>` it was compiled for (`macos-arm64`, `linux-x64`); empty
    /// if unknown. A node runs it only on the same platform.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target: String,
}

/// What a build was made with: see [`Manifest::dart`] and [`Manifest::target`].
#[derive(Clone, Debug, Default)]
pub struct Built {
    pub dart: String,
    pub target: String,
}

/// This machine's platform, in the form of [`Manifest::target`].
pub fn host_target() -> String {
    let os = std::env::consts::OS; // "macos", "linux"
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => other,
    };
    format!("{os}-{arch}")
}

/// Dart version of an SDK directory (its `version` file).
pub fn sdk_version(sdk: &Path) -> Option<String> {
    std::fs::read_to_string(sdk.join("version")).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// Deploy, list and roll back, on any [`BlobStore`].
#[derive(Clone)]
pub struct Bucket {
    pub store: Arc<dyn BlobStore>,
}

fn current_key(app: &str) -> String {
    format!("apps/{app}/current.json")
}
fn version_key(app: &str, v: &str) -> String {
    format!("apps/{app}/versions/{v}.json")
}
fn build_key(sha: &str) -> String {
    format!("builds/{sha}.aot")
}

fn check_app(app: &str) -> Result<(), String> {
    if valid_name(app) {
        Ok(())
    } else {
        Err(format!("bad app name {app:?}: use letters, digits, - and _ (at most 64)"))
    }
}

fn parse_manifest(key: &str, bytes: &[u8]) -> Result<Manifest, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("{key}: {e}"))
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// sha256 (hex) and size of a file.
pub fn sha256_file(path: &Path) -> Result<(String, u64), String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 << 10];
    let mut size = 0u64;
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("{}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        size += n as u64;
    }
    Ok((hex(&h.finalize()), size))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// AOT snapshots are ELF (`gen_snapshot --snapshot_kind=app-aot-elf`) or
/// Mach-O. Catches deploying a `.dart`, `.dill` or `.exe` by mistake.
fn check_snapshot(path: &Path) -> Result<(), String> {
    let mut magic = [0u8; 4];
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    f.read_exact(&mut magic).map_err(|_| format!("{}: too small to be an AOT snapshot", path.display()))?;
    let known = [[0x7f, b'E', b'L', b'F'], [0xcf, 0xfa, 0xed, 0xfe], [0xfe, 0xed, 0xfa, 0xcf]];
    if known.contains(&magic) {
        Ok(())
    } else {
        Err(format!("{}: not an AOT snapshot (build it with ./build.sh or `dart compile aot-snapshot`)", path.display()))
    }
}

/// What [`Bucket::deploy`] did.
#[derive(Debug)]
pub struct Deployed {
    pub manifest: Manifest,
    /// False when the bucket already had this build.
    pub uploaded: bool,
    /// The version that was live before, if any.
    pub previous: Option<Manifest>,
}

impl Bucket {
    pub fn new(store: Arc<dyn BlobStore>) -> Bucket {
        Bucket { store }
    }

    pub fn current(&self, app: &str) -> Result<Option<Manifest>, String> {
        check_app(app)?;
        let key = current_key(app);
        self.store.get(&key)?.map(|b| parse_manifest(&key, &b)).transpose()
    }

    /// Names of apps that have a live version, sorted.
    pub fn apps(&self) -> Result<Vec<String>, String> {
        let mut v = Vec::new();
        for name in self.store.children("apps/")? {
            if valid_name(&name) && self.store.exists(&current_key(&name))? {
                v.push(name);
            }
        }
        Ok(v)
    }

    /// The live manifest of every app: one listing plus one read per app.
    pub fn live(&self) -> Result<Vec<Manifest>, String> {
        let mut v = Vec::new();
        for name in self.store.children("apps/")? {
            if valid_name(&name) {
                if let Some(m) = self.current(&name)? {
                    v.push(m);
                }
            }
        }
        Ok(v)
    }

    /// Every version ever deployed, newest first.
    pub fn versions(&self, app: &str) -> Result<Vec<Manifest>, String> {
        check_app(app)?;
        let prefix = format!("apps/{app}/versions/");
        let mut v = Vec::new();
        for file in self.store.children(&prefix)? {
            let key = format!("{prefix}{file}");
            if let Some(b) = self.store.get(&key)? {
                v.push(parse_manifest(&key, &b)?);
            }
        }
        v.sort_by(|a, b| b.deployed_at.cmp(&a.deployed_at).then_with(|| a.version.cmp(&b.version)));
        Ok(v)
    }

    /// Uploads `aot` with `settings` (a `<name>.toml` text) and makes it live.
    pub fn deploy(&self, app: &str, aot: &Path, settings: &str) -> Result<Deployed, String> {
        self.deploy_built(app, aot, settings, &Built::default())
    }

    /// [`Bucket::deploy`], recording what the build was made with.
    pub fn deploy_built(&self, app: &str, aot: &Path, settings: &str, built: &Built) -> Result<Deployed, String> {
        check_app(app)?;
        check_snapshot(aot)?;
        parse_settings(settings, &Limits::default()).map_err(|e| format!("settings: {e}"))?;
        let (build, size) = sha256_file(aot)?;
        let mut h = Sha256::new();
        h.update(build.as_bytes());
        h.update(b"\n");
        h.update(settings.as_bytes());
        let version = hex(&h.finalize())[..12].to_string();

        self.store.prepare()?;
        let key = build_key(&build);
        let uploaded = !self.store.exists(&key)?;
        if uploaded {
            self.store.put_file(&key, aot)?;
        }
        let previous = self.current(app)?;
        let manifest = Manifest {
            app: app.into(),
            version,
            build,
            size,
            deployed_at: now_secs(),
            settings: settings.into(),
            dart: built.dart.clone(),
            target: built.target.clone(),
        };
        let body = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
        self.store.put(&version_key(app, &manifest.version), &body)?;
        self.store.put(&current_key(app), &body)?;
        Ok(Deployed { manifest, uploaded, previous })
    }

    /// Makes an earlier version live: `to`, or the newest one before the
    /// current. Returns (from, to).
    pub fn rollback(&self, app: &str, to: Option<&str>) -> Result<(Option<Manifest>, Manifest), String> {
        let current = self.current(app)?;
        let versions = self.versions(app)?;
        let target = match to {
            Some(v) => versions
                .iter()
                .find(|m| m.version.starts_with(v))
                .ok_or_else(|| format!("{app} has no version {v} (see `dod versions {app}`)"))?,
            None => {
                let cur = current.as_ref().map(|m| m.version.as_str());
                versions
                    .iter()
                    .find(|m| Some(m.version.as_str()) != cur)
                    .ok_or_else(|| format!("{app} has no earlier version to roll back to"))?
            }
        };
        if !self.store.exists(&build_key(&target.build))? {
            return Err(format!("build {} of version {} is missing from the bucket", &target.build[..12], target.version));
        }
        let body = serde_json::to_vec_pretty(target).map_err(|e| e.to_string())?;
        self.store.put(&current_key(app), &body)?;
        Ok((current, target.clone()))
    }

    /// Takes the app offline; its versions and builds stay. Ok(false) if it
    /// wasn't live.
    pub fn remove(&self, app: &str) -> Result<bool, String> {
        check_app(app)?;
        let key = current_key(app);
        if !self.store.exists(&key)? {
            return Ok(false);
        }
        self.store.delete(&key)?;
        Ok(true)
    }

    /// Downloads a build to `dest`. Ok(false) if the bucket doesn't have it.
    pub fn fetch_build(&self, sha: &str, dest: &Path) -> Result<bool, String> {
        self.store.fetch(&build_key(sha), dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::Duration;
    use crate::blob::FsStore;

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
    fn deploy_rollback_remove() {
        let (b, root) = setup("deploy");
        let v1 = snapshot(&root, "v1.aot", b"one");
        let v2 = snapshot(&root, "v2.aot", b"two");

        let d1 = b.deploy("hello", &v1, "").unwrap();
        assert!(d1.uploaded && d1.previous.is_none());
        std::thread::sleep(Duration::from_millis(1100)); // order by deployed_at
        let d2 = b.deploy("hello", &v2, "memory = \"64MB\"\n").unwrap();
        assert_eq!(d2.previous.as_ref().map(|m| m.version.clone()), Some(d1.manifest.version.clone()));
        assert_eq!(b.current("hello").unwrap().unwrap().version, d2.manifest.version);
        assert_eq!(b.apps().unwrap(), vec!["hello"]);
        assert_eq!(b.versions("hello").unwrap().len(), 2);

        // Same build again: no upload, same version.
        let again = b.deploy("other", &v1, "").unwrap();
        assert!(!again.uploaded);
        assert_eq!(again.manifest.version, d1.manifest.version);

        let (from, to) = b.rollback("hello", None).unwrap();
        assert_eq!(from.unwrap().version, d2.manifest.version);
        assert_eq!(to.version, d1.manifest.version);
        assert_eq!(b.current("hello").unwrap().unwrap().version, d1.manifest.version);
        assert!(b.rollback("hello", Some("nope")).is_err());

        assert!(b.remove("hello").unwrap());
        assert!(!b.remove("hello").unwrap());
        assert_eq!(b.apps().unwrap(), vec!["other"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_bad_input() {
        let (b, root) = setup("bad");
        let ok = snapshot(&root, "ok.aot", b"x");
        let text = root.join("main.dart");
        std::fs::write(&text, "void main() {}").unwrap();
        assert!(b.deploy("../x", &ok, "").unwrap_err().contains("bad app name"));
        assert!(b.deploy("a", &text, "").unwrap_err().contains("not an AOT snapshot"));
        assert!(b.deploy("a", &ok, "memroy = 1").unwrap_err().contains("memroy"));
        assert!(b.deploy("a", &ok, "[env]\nHOME = \"/\"").unwrap_err().contains("HOME"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
