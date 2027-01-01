//! Apps deployed into a bucket with `dod deploy`.
//!
//! Layout (see [`Bucket`]):
//!
//! ```text
//! builds/<sha256>.aot              a build, stored once by its hash
//! assets/<sha256>.tar              static files (`store::assets`), also by hash
//! libs/<sha256>.tar                native libraries a build loads, also by hash
//! apps/<name>/versions/<v>.json    a deployed version: build + settings
//! apps/<name>/current.json         the live version (a copy of one above)
//! apps/<name>/domains.json         its own domains, put into each version that goes live
//! apps/<name>/erased               an offline app whose stored data was deleted
//! ```
//!
//! A deploy uploads the build if the bucket doesn't have it, writes the
//! version, then replaces `current.json`. That last write is the switch: a
//! node either sees the old version or the new one. Rollback writes an older
//! version back into `current.json`.
//!
//! The CLI writes with [`Bucket`]; a node reads with it (its `BucketCatalog`
//! keeps every app's manifest in memory and caches builds by hash).

use std::collections::HashSet;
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
    /// sha256 of the `.aot`, hex; empty for a static site, which has only
    /// its static files and never runs a process.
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
    /// Revision of the app's secrets in the deploy service; 0 for none. A
    /// node fetches them from the service when it starts the app, and a new
    /// revision restarts the app. The values are never in the bucket.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub secrets: u64,
    /// sha256 of its static files' bundle, hex; empty for none. Nodes serve
    /// those files without starting the app.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub assets: String,
    /// The bundle's size.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub assets_size: u64,
    /// sha256 of its native libraries' bundle, hex; empty for none: what its
    /// packages' build hooks made (`librust_http.so`, `libsqlite3.so`). A
    /// node puts them in `lib/` next to the build's `bin/`, where the
    /// snapshot looks for them, so each version loads its own.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub libs: String,
    /// That bundle's size.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub libs_size: u64,
    /// A single-page app (`spa = true` in its settings): a page the browser
    /// asks for that no file has gets `index.html`. Kept here so nodes don't
    /// read the settings on every request.
    #[serde(default, skip_serializing_if = "is_false")]
    pub spa: bool,
    /// Its own domains (`www.example.com`), checked by the deploy service.
    /// Only in the live manifest: they belong to the app, not to a version.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub domains: Vec<String>,
    /// The one of them that is its main address: the others, and its address
    /// under the apps' domain, lead there. Empty: none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub main_domain: String,
    /// A preview of another app: nodes don't run its `[[cron]]` jobs.
    #[serde(default, skip_serializing_if = "is_false")]
    pub preview: bool,
    /// The app whose KV stores it uses instead of its own; empty: its own.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kv_of: String,
    /// How often somebody asked for a fresh process (`dod restart`). Only in
    /// the live manifest, and it stays with the app through deploys. Nodes
    /// older than this don't restart for it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub restarts: u64,
    /// Where it comes from and who deployed it. Of its latest deploy: the same
    /// build and settings deployed again are the same version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
}

/// What a deploy says about itself. All but `by` is what `dod` was given.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Source {
    /// The git commit it was built from, in full.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub commit: String,
    /// The first line of that commit's message.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// The project had changes that weren't committed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub uncommitted: bool,
    /// `dod deploy -m "..."`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The deploy service's id of the user who deployed it. Not their address:
    /// the bucket outlives accounts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<i64>,
}

/// How a preview differs from an app of its own, for [`Bucket::prepare`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AsPreview {
    /// The app whose KV stores it uses; None: its own.
    pub kv_of: Option<String>,
}

/// An app's own domains, kept beside its live version (`domains.json`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Domains {
    pub all: Vec<String>,
    /// The main address, one of `all`; empty for none.
    #[serde(default)]
    pub main: String,
}

/// A bundle of files (static files or native libraries) to deploy with a
/// build: its sha256 and size.
#[derive(Clone, Debug, PartialEq)]
pub struct Assets {
    pub sha: String,
    pub size: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Manifest {
    /// The keys of the files it needs: its build, static files and libraries.
    pub fn files(&self) -> Vec<String> {
        let keys = [(&self.build, build_key as fn(&str) -> String), (&self.assets, assets_key), (&self.libs, libs_key)];
        keys.into_iter().filter(|(sha, _)| !sha.is_empty()).map(|(sha, key)| key(sha)).collect()
    }

    /// A static site: static files and no build, so no process to run.
    pub fn is_static(&self) -> bool {
        self.build.is_empty()
    }

    /// What a node runs: the version, and the secrets revision if any
    /// (`3368bf4e09af` or `3368bf4e09af+env2`), its main domain, which it gets
    /// as `APP_URL`, and the restarts asked for. When it changes, the app is
    /// restarted.
    pub fn revision(&self) -> String {
        let mut r = self.version.clone();
        if self.secrets != 0 {
            r += &format!("+env{}", self.secrets);
        }
        if !self.main_domain.is_empty() {
            r += &format!("+{}", self.main_domain);
        }
        if !self.kv_of.is_empty() {
            r += "+shared";
        }
        if self.restarts != 0 {
            r += &format!("+r{}", self.restarts);
        }
        r
    }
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

/// The newest version deployed before `live`, or the newest of all when none
/// is live. `versions` are newest first, as [`Bucket::versions`] gives them.
pub fn version_before<'a>(versions: &'a [Manifest], live: Option<&str>) -> Option<&'a Manifest> {
    let after = live.and_then(|l| versions.iter().position(|m| m.version == l)).map_or(0, |i| i + 1);
    versions.get(after)
}

fn current_key(app: &str) -> String {
    format!("apps/{app}/current.json")
}
/// The version that `v` names: all of it, or its first characters if they fit
/// only one. Err lists those that fit when there are several.
pub fn pick_version<'a>(versions: &'a [Manifest], v: &str) -> Result<Option<&'a Manifest>, String> {
    if let Some(m) = versions.iter().find(|m| m.version == v) {
        return Ok(Some(m));
    }
    let fit: Vec<&Manifest> = versions.iter().filter(|m| m.version.starts_with(v)).collect();
    if fit.len() > 1 {
        let (shown, more) = (fit.iter().take(5).map(|m| m.version.as_str()).collect::<Vec<_>>().join(", "), fit.len().saturating_sub(5));
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        return Err(format!("{v:?} fits {} versions: {shown}{more}. Give more characters", fit.len()));
    }
    Ok(fit.first().copied())
}

fn version_key(app: &str, v: &str) -> String {
    format!("apps/{app}/versions/{v}.json")
}
/// Where a build is, by its sha256.
pub fn build_key(sha: &str) -> String {
    format!("builds/{sha}.aot")
}
/// Where a bundle of static files is.
pub fn assets_key(sha: &str) -> String {
    format!("assets/{sha}.tar")
}
/// Where a bundle of native libraries is.
pub fn libs_key(sha: &str) -> String {
    format!("libs/{sha}.tar")
}
fn erased_key(app: &str) -> String {
    format!("apps/{app}/erased")
}
fn domains_key(app: &str) -> String {
    format!("apps/{app}/domains.json")
}
fn env_prefix(app: &str) -> String {
    format!("apps/{app}/env/")
}
fn env_key(app: &str, revision: u64) -> String {
    format!("{}{revision}.sealed", env_prefix(app))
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

/// 64 lowercase hex digits.
pub fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// AOT snapshots are ELF (`gen_snapshot --snapshot_kind=app-aot-elf`) or
/// Mach-O. Catches deploying a `.dart`, `.dill` or `.exe` by mistake.
pub fn check_snapshot(path: &Path) -> Result<(), String> {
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
        parse_settings(settings, &Limits::default()).map_err(|e| format!("settings: {e}"))?;
        let (build, size, uploaded) = self.upload_build(aot)?;
        let mut d = self.publish(app, &build, size, settings, built, None, None, None)?;
        d.uploaded = uploaded;
        Ok(d)
    }

    /// Stores a build under its hash, unless the bucket has it. Returns
    /// (sha256, size, uploaded).
    pub fn upload_build(&self, aot: &Path) -> Result<(String, u64, bool), String> {
        check_snapshot(aot)?;
        let (build, size) = sha256_file(aot)?;
        self.store.prepare()?;
        let key = build_key(&build);
        let uploaded = !self.store.exists(&key)?;
        if uploaded {
            self.store.put_file(&key, aot)?;
        }
        Ok((build, size, uploaded))
    }

    /// Stores a bundle of static files under its hash, unless the bucket has
    /// it. Returns (sha256, size, uploaded).
    pub fn upload_assets(&self, bundle: &Path) -> Result<(String, u64, bool), String> {
        let (sha, size) = sha256_file(bundle)?;
        self.store.prepare()?;
        let key = assets_key(&sha);
        let uploaded = !self.store.exists(&key)?;
        if uploaded {
            self.store.put_file(&key, bundle)?;
        }
        Ok((sha, size, uploaded))
    }

    /// True if the bucket has the static files' bundle with this sha256.
    pub fn has_assets(&self, sha: &str) -> Result<bool, String> {
        if !is_sha256(sha) {
            return Err(format!("bad assets id {sha:?}: want a sha256 in hex"));
        }
        self.store.exists(&assets_key(sha))
    }

    /// Downloads a bundle of static files to `dest`. Ok(false) if the bucket
    /// doesn't have it.
    pub fn fetch_assets(&self, sha: &str, dest: &Path) -> Result<bool, String> {
        self.store.fetch(&assets_key(sha), dest)
    }

    /// Stores a bundle of native libraries under its hash, unless the bucket
    /// has it. Returns (sha256, size, uploaded).
    pub fn upload_libs(&self, bundle: &Path) -> Result<(String, u64, bool), String> {
        let (sha, size) = sha256_file(bundle)?;
        self.store.prepare()?;
        let key = libs_key(&sha);
        let uploaded = !self.store.exists(&key)?;
        if uploaded {
            self.store.put_file(&key, bundle)?;
        }
        Ok((sha, size, uploaded))
    }

    /// True if the bucket has the native libraries' bundle with this sha256.
    pub fn has_libs(&self, sha: &str) -> Result<bool, String> {
        if !is_sha256(sha) {
            return Err(format!("bad libraries id {sha:?}: want a sha256 in hex"));
        }
        self.store.exists(&libs_key(sha))
    }

    /// Downloads a bundle of native libraries to `dest`. Ok(false) if the
    /// bucket doesn't have it.
    pub fn fetch_libs(&self, sha: &str, dest: &Path) -> Result<bool, String> {
        self.store.fetch(&libs_key(sha), dest)
    }

    /// True if the bucket has the build with this sha256.
    pub fn has_build(&self, sha: &str) -> Result<bool, String> {
        if !is_sha256(sha) {
            return Err(format!("bad build id {sha:?}: want a sha256 in hex"));
        }
        self.store.exists(&build_key(sha))
    }

    /// Makes a stored build live with `settings`: writes the version, then
    /// switches `current.json` to it. `uploaded` in the result is false. An
    /// empty `build` makes a static site, which needs `assets`.
    /// `secrets` is the app's secrets revision; None keeps the live one's.
    /// `assets` are its static files and `libs` its native libraries, both
    /// already in the bucket.
    #[allow(clippy::too_many_arguments)]
    pub fn publish(
        &self,
        app: &str,
        build: &str,
        size: u64,
        settings: &str,
        built: &Built,
        secrets: Option<u64>,
        assets: Option<&Assets>,
        libs: Option<&Assets>,
    ) -> Result<Deployed, String> {
        let m = self.prepare(app, build, size, settings, built, secrets, assets, libs, None)?;
        self.make_live(m)
    }

    /// The version that [`Bucket::publish`] would make live, or a preview of
    /// another app if `preview` is there. Checks it all and writes nothing:
    /// [`Bucket::make_live`] does.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &self,
        app: &str,
        build: &str,
        size: u64,
        settings: &str,
        built: &Built,
        secrets: Option<u64>,
        assets: Option<&Assets>,
        libs: Option<&Assets>,
        preview: Option<&AsPreview>,
    ) -> Result<Manifest, String> {
        check_app(app)?;
        let parsed = parse_settings(settings, &Limits::default()).map_err(|e| format!("settings: {e}"))?;
        if build.is_empty() {
            if assets.is_none() {
                return Err("a static site needs its static files".into());
            }
            if libs.is_some() {
                return Err("a static site has no build to load native libraries".into());
            }
            if !parsed.cron.is_empty() {
                return Err("a static site has no server to run [[cron]] jobs".into());
            }
        } else if !self.has_build(build)? {
            return Err(format!("build {} is not in the bucket", build.get(..12).unwrap_or(build)));
        }
        if let Some(a) = assets {
            if !self.has_assets(&a.sha)? {
                return Err(format!("assets {} are not in the bucket", &a.sha[..12]));
            }
        }
        if let Some(l) = libs {
            if !self.has_libs(&l.sha)? {
                return Err(format!("native libraries {} are not in the bucket", &l.sha[..12]));
            }
        }
        let mut h = Sha256::new();
        h.update(build.as_bytes());
        h.update(b"\n");
        h.update(settings.as_bytes());
        // Only when there are some, so versions without keep their ids.
        if let Some(a) = assets {
            h.update(b"\nassets ");
            h.update(a.sha.as_bytes());
        }
        if let Some(l) = libs {
            h.update(b"\nlibs ");
            h.update(l.sha.as_bytes());
        }
        let version = hex(&h.finalize())[..12].to_string();

        let secrets = match secrets {
            Some(s) => s,
            None => self.current(app)?.map_or(0, |p| p.secrets),
        };
        Ok(Manifest {
            app: app.into(),
            version,
            build: build.into(),
            size,
            deployed_at: now_secs(),
            settings: settings.into(),
            dart: built.dart.clone(),
            target: built.target.clone(),
            secrets,
            assets: assets.map(|a| a.sha.clone()).unwrap_or_default(),
            assets_size: assets.map_or(0, |a| a.size),
            libs: libs.map(|l| l.sha.clone()).unwrap_or_default(),
            libs_size: libs.map_or(0, |l| l.size),
            spa: parsed.spa,
            domains: Vec::new(),
            // For a check before it goes live, where the app is told of it.
            main_domain: self.domains(app)?.main,
            preview: preview.is_some(),
            kv_of: preview.and_then(|p| p.kv_of.clone()).unwrap_or_default(),
            restarts: 0,
            source: None,
        })
    }

    /// Writes the version `m` and switches `current.json` to it. `uploaded`
    /// in the result is false.
    pub fn make_live(&self, m: Manifest) -> Result<Deployed, String> {
        let app = m.app.clone();
        check_app(&app)?;
        let previous = self.current(&app)?;
        let version = Manifest { domains: Vec::new(), main_domain: String::new(), restarts: 0, ..m };
        let body = serde_json::to_vec_pretty(&version).map_err(|e| e.to_string())?;
        self.store.put(&version_key(&app, &version.version), &body)?;
        let restarts = previous.as_ref().map_or(0, |p| p.restarts);
        let manifest = self.go_live(&app, Manifest { restarts, ..version })?;
        Ok(Deployed { manifest, uploaded: false, previous })
    }

    /// Makes an earlier version live: `to`, or the newest one before the
    /// current. Returns (from, to). `secrets` is the app's secrets revision;
    /// None keeps the live one's (secrets don't roll back).
    pub fn rollback(&self, app: &str, to: Option<&str>, secrets: Option<u64>) -> Result<(Option<Manifest>, Manifest), String> {
        let current = self.current(app)?;
        let versions = self.versions(app)?;
        let target = match to {
            Some(v) => {
                pick_version(&versions, v)?.ok_or_else(|| format!("{app} has no version {v} (see `dod versions {app}`)"))?
            }
            None => version_before(&versions, current.as_ref().map(|m| m.version.as_str()))
                .ok_or_else(|| format!("{app} has no earlier version to roll back to"))?,
        };
        if !target.is_static() && !self.store.exists(&build_key(&target.build))? {
            return Err(format!("build {} of version {} is missing from the bucket", &target.build[..12], target.version));
        }
        if !target.assets.is_empty() && !self.has_assets(&target.assets)? {
            return Err(format!("assets {} of version {} are missing from the bucket", &target.assets[..12], target.version));
        }
        if !target.libs.is_empty() && !self.has_libs(&target.libs)? {
            return Err(format!("native libraries {} of version {} are missing from the bucket", &target.libs[..12], target.version));
        }
        let mut target = target.clone();
        target.secrets = secrets.unwrap_or_else(|| current.as_ref().map_or(target.secrets, |c| c.secrets));
        target.restarts = current.as_ref().map_or(0, |c| c.restarts);
        let target = self.go_live(app, target)?;
        Ok((current, target))
    }

    /// Makes `m` the live version, with the app's domains.
    fn go_live(&self, app: &str, mut m: Manifest) -> Result<Manifest, String> {
        let d = self.domains(app)?;
        (m.domains, m.main_domain) = (d.all, d.main);
        let body = serde_json::to_vec_pretty(&m).map_err(|e| e.to_string())?;
        // What it stores from now on is new: no node may delete that.
        self.store.delete(&erased_key(app))?;
        self.store.put(&current_key(app), &body)?;
        Ok(m)
    }

    /// The app's own domains.
    pub fn domains(&self, app: &str) -> Result<Domains, String> {
        let key = domains_key(app);
        let Some(b) = self.store.get(&key)? else { return Ok(Domains::default()) };
        serde_json::from_slice(&b).map_err(|e| format!("{key}: {e}"))
    }

    /// Saves the app's own domains, for this version and later ones.
    /// Ok(false) if the app isn't live: they count once it is.
    pub fn set_domains(&self, app: &str, d: &Domains) -> Result<bool, String> {
        check_app(app)?;
        match d.all.is_empty() {
            true => self.store.delete(&domains_key(app))?,
            false => self.store.put(&domains_key(app), &serde_json::to_vec_pretty(d).map_err(|e| e.to_string())?)?,
        }
        match self.current(app)? {
            Some(m) => self.go_live(app, m).map(|_| true),
            None => Ok(false),
        }
    }

    /// Sets the live version's secrets revision, which makes nodes restart
    /// the app with its new secrets. Ok(false) if the app isn't live.
    pub fn set_secrets(&self, app: &str, revision: u64) -> Result<bool, String> {
        let Some(mut m) = self.current(app)? else { return Ok(false) };
        if m.secrets == revision {
            return Ok(true);
        }
        m.secrets = revision;
        let body = serde_json::to_vec_pretty(&m).map_err(|e| e.to_string())?;
        self.store.put(&current_key(app), &body)?;
        Ok(true)
    }

    /// Asks nodes for fresh processes of the live version. None if the app
    /// isn't live.
    pub fn restart(&self, app: &str) -> Result<Option<Manifest>, String> {
        let Some(mut m) = self.current(app)? else { return Ok(None) };
        m.restarts += 1;
        let body = serde_json::to_vec_pretty(&m).map_err(|e| e.to_string())?;
        self.store.put(&current_key(app), &body)?;
        Ok(Some(m))
    }

    /// Writes the app's secrets at `revision`, sealed with the fleet's env
    /// key ([`crate::envseal`]), and deletes older revisions' files. Write it
    /// before [`Bucket::set_secrets`] names the revision.
    pub fn put_env(&self, app: &str, revision: u64, sealed: &[u8]) -> Result<(), String> {
        check_app(app)?;
        self.store.put(&env_key(app, revision), sealed)?;
        let prefix = env_prefix(app);
        let old: Vec<String> = self
            .store
            .children(&prefix)?
            .into_iter()
            .filter(|f| f.strip_suffix(".sealed").and_then(|r| r.parse::<u64>().ok()).is_some_and(|r| r < revision))
            .map(|f| format!("{prefix}{f}"))
            .collect();
        if !old.is_empty() {
            self.store.delete_many(&old)?;
        }
        Ok(())
    }

    /// The app's sealed secrets at `revision`, if the bucket has them.
    pub fn get_env(&self, app: &str, revision: u64) -> Result<Option<Vec<u8>>, String> {
        check_app(app)?;
        self.store.get(&env_key(app, revision))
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

    /// Deletes everything an offline app stored (`store::kv`), and tells
    /// nodes to delete their copies. Ok(false) if it's live.
    pub fn erase(&self, app: &str) -> Result<bool, String> {
        check_app(app)?;
        if self.store.exists(&current_key(app))? {
            return Ok(false);
        }
        self.store.put(&erased_key(app), now_secs().to_string().as_bytes())?;
        crate::kv::erase(&*self.store, app)?;
        Ok(true)
    }

    /// Deletes a version for good. Its files stay until nothing uses them.
    /// Ok(false) if it's live.
    pub fn delete_version(&self, app: &str, version: &str) -> Result<bool, String> {
        if self.current(app)?.is_some_and(|m| m.version == version) {
            return Ok(false);
        }
        self.store.delete(&version_key(app, version))?;
        Ok(true)
    }

    /// Deletes an offline app: what it stored, its secrets and its versions.
    /// The mark for nodes to delete their copies stays. Ok(false) if it's
    /// live. One that stopped halfway can run again.
    pub fn delete_app(&self, app: &str) -> Result<bool, String> {
        if !self.erase(app)? {
            return Ok(false);
        }
        self.store.delete(&domains_key(app))?;
        for prefix in [env_prefix(app), format!("apps/{app}/versions/")] {
            let keys: Vec<String> = self.store.children(&prefix)?.into_iter().map(|f| format!("{prefix}{f}")).collect();
            if !keys.is_empty() {
                self.store.delete_many(&keys)?;
            }
        }
        Ok(true)
    }

    /// Deletes the marks of apps deleted before `before` (Unix seconds), so
    /// nodes don't look at them for ever. Not those of `apps`, which exist.
    pub fn forget_deleted(&self, apps: &HashSet<String>, before: u64) -> Result<(), String> {
        for app in self.store.children("apps/")? {
            if !valid_name(&app) || apps.contains(&app) || self.current(&app)?.is_some() || !self.versions(&app)?.is_empty() {
                continue;
            }
            let at = self.store.get(&erased_key(&app))?.and_then(|b| std::str::from_utf8(&b).ok()?.parse::<u64>().ok());
            if at.is_some_and(|at| at < before) {
                self.store.delete(&erased_key(&app))?;
            }
        }
        Ok(())
    }

    /// The keys of every stored build, bundle of static files and bundle of
    /// native libraries.
    pub fn files(&self) -> Result<Vec<String>, String> {
        let mut keys = Vec::new();
        for (dir, ext) in [("builds/", ".aot"), ("assets/", ".tar"), ("libs/", ".tar")] {
            let files = self.store.children(dir)?.into_iter().filter(|f| f.strip_suffix(ext).is_some_and(is_sha256));
            keys.extend(files.map(|f| format!("{dir}{f}")));
        }
        Ok(keys)
    }

    /// The keys of the files that some version of some app needs. An error if
    /// any version can't be read: what it needs isn't known.
    pub fn used_files(&self) -> Result<HashSet<String>, String> {
        let mut used = HashSet::new();
        for app in self.store.children("apps/")? {
            if valid_name(&app) {
                let all = self.versions(&app)?.into_iter().chain(self.current(&app)?);
                used.extend(all.flat_map(|m| m.files()));
            }
        }
        Ok(used)
    }

    /// Deletes a file of [`Bucket::files`].
    pub fn delete_file(&self, key: &str) -> Result<(), String> {
        self.store.delete(key)
    }

    /// Whether nodes should delete what this offline app stored.
    pub fn erased(&self, app: &str) -> Result<bool, String> {
        check_app(app)?;
        Ok(!self.store.exists(&current_key(app))? && self.store.exists(&erased_key(app))?)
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
    fn an_apps_domains_stay_with_it() {
        let (b, root) = setup("domains");
        let (one, two) = (snapshot(&root, "1.aot", b"one"), snapshot(&root, "2.aot", b"two"));
        let v1 = b.deploy("shop", &one, "").unwrap().manifest;
        let d = Domains { all: vec!["example.com".into(), "www.example.com".into()], main: "example.com".into() };
        assert!(b.set_domains("shop", &d).unwrap());
        let live = || b.current("shop").unwrap().unwrap();
        assert_eq!((live().domains, live().main_domain), (d.all.clone(), d.main.clone()));
        assert_eq!(live().revision(), format!("{}+example.com", v1.version), "restarts with its new APP_URL");
        // Through a deploy, going offline and a rollback.
        b.deploy("shop", &two, "").unwrap();
        assert_eq!(live().domains, d.all);
        b.remove("shop").unwrap();
        b.rollback("shop", Some(&v1.version), None).unwrap();
        assert_eq!(live().main_domain, "example.com");
        // Offline, they change for later. None left: as if there never were.
        b.remove("shop").unwrap();
        assert!(!b.set_domains("shop", &Domains::default()).unwrap());
        b.rollback("shop", None, None).unwrap();
        assert!(live().domains.is_empty() && !live().revision().contains('+'));
        b.set_domains("shop", &d).unwrap();
        b.remove("shop").unwrap();
        b.delete_app("shop").unwrap();
        assert_eq!(b.domains("shop").unwrap(), Domains::default());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_deleted_app_leaves_only_files_others_use() {
        let (b, root) = setup("delete");
        let (one, two) = (snapshot(&root, "1.aot", b"one"), snapshot(&root, "2.aot", b"two"));
        let shared = b.deploy("shop", &one, "").unwrap().manifest;
        let own = b.deploy("shop", &two, "").unwrap().manifest;
        b.deploy("blog", &one, "").unwrap();
        b.put_env("shop", 1, b"sealed").unwrap();

        assert!(!b.delete_version("shop", &own.version).unwrap(), "live");
        assert!(!b.delete_app("shop").unwrap(), "live");
        assert_eq!(b.versions("shop").unwrap().len(), 2);
        b.remove("shop").unwrap();
        assert!(b.delete_app("shop").unwrap() && b.delete_app("shop").unwrap(), "again is fine");
        assert!(b.versions("shop").unwrap().is_empty());
        assert_eq!(b.get_env("shop", 1).unwrap(), None);
        assert!(b.erased("shop").unwrap(), "nodes delete their copies");

        // The mark goes later, unless the app still exists (it was only erased).
        let later = now_secs() + 1;
        b.forget_deleted(&HashSet::new(), 1).unwrap();
        b.forget_deleted(&HashSet::from(["shop".to_string()]), later).unwrap();
        assert!(b.erased("shop").unwrap());
        b.forget_deleted(&HashSet::new(), later).unwrap();
        assert!(!b.erased("shop").unwrap());

        assert_eq!(b.files().unwrap().len(), 2);
        assert_eq!(b.used_files().unwrap(), HashSet::from_iter(shared.files()));
        // What a broken version needs isn't known, so it isn't guessed.
        b.store.put("apps/blog/versions/bad.json", b"{").unwrap();
        assert!(b.used_files().is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn each_rollback_goes_one_version_further_back() {
        let (b, root) = setup("back");
        let mut ids = Vec::new();
        for n in ["a", "b", "c"] {
            let aot = snapshot(&root, &format!("{n}.aot"), n.as_bytes());
            ids.push(b.deploy("shop", &aot, "").unwrap().manifest.version);
            std::thread::sleep(Duration::from_millis(1100)); // order by deployed_at
        }
        let back = || b.rollback("shop", None, None).map(|(_, to)| to.version);
        assert_eq!(back().unwrap(), ids[1]);
        assert_eq!(back().unwrap(), ids[0], "not the newest again");
        assert!(back().unwrap_err().contains("no earlier version"));
        // Offline: the newest one.
        b.remove("shop").unwrap();
        assert_eq!(back().unwrap(), ids[2]);
        let _ = std::fs::remove_dir_all(&root);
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

        let (from, to) = b.rollback("hello", None, None).unwrap();
        assert_eq!(from.unwrap().version, d2.manifest.version);
        assert_eq!(to.version, d1.manifest.version);
        assert_eq!(b.current("hello").unwrap().unwrap().version, d1.manifest.version);
        assert!(b.rollback("hello", Some("nope"), None).is_err());

        // The secrets revision survives deploys and rollbacks unless set.
        assert!(b.set_secrets("hello", 3).unwrap());
        assert_eq!(b.current("hello").unwrap().unwrap().revision(), format!("{}+env3", d1.manifest.version));
        let (_, to) = b.rollback("hello", Some(&d2.manifest.version), None).unwrap();
        assert_eq!(to.secrets, 3);
        assert_eq!(b.deploy("hello", &v1, "").unwrap().manifest.secrets, 3);
        let (_, to) = b.rollback("hello", Some(&d2.manifest.version), Some(4)).unwrap();
        assert_eq!(to.secrets, 4);
        assert!(!b.set_secrets("nope", 1).unwrap());

        // Sealed env files: the newest stays, older ones go.
        b.put_env("hello", 1, b"one").unwrap();
        b.put_env("hello", 2, b"two").unwrap();
        assert_eq!(b.get_env("hello", 2).unwrap().as_deref(), Some(b"two".as_slice()));
        assert_eq!(b.get_env("hello", 1).unwrap(), None);
        assert_eq!(b.apps().unwrap(), vec!["hello", "other"], "env files aren't apps");

        assert!(b.remove("hello").unwrap());
        assert!(!b.remove("hello").unwrap());
        assert_eq!(b.apps().unwrap(), vec!["other"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_restart_stays_with_the_app() {
        let (b, root) = setup("restart");
        let (one, two) = (snapshot(&root, "1.aot", b"one"), snapshot(&root, "2.aot", b"two"));
        assert_eq!(b.restart("shop").unwrap(), None);
        let v1 = b.deploy("shop", &one, "").unwrap().manifest;
        assert_eq!(b.restart("shop").unwrap().unwrap().revision(), format!("{}+r1", v1.version));
        b.restart("shop").unwrap();
        // The same version again isn't a reason to restart once more.
        assert_eq!(b.deploy("shop", &one, "").unwrap().manifest.revision(), format!("{}+r2", v1.version));
        let v2 = b.deploy("shop", &two, "").unwrap().manifest;
        assert_eq!(v2.revision(), format!("{}+r2", v2.version));
        assert_eq!(b.rollback("shop", Some(&v1.version), None).unwrap().1.restarts, 2);
        // It is the app's, not the version's.
        assert!(b.versions("shop").unwrap().iter().all(|m| m.restarts == 0));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_version_says_where_its_last_deploy_came_from() {
        let (b, root) = setup("source");
        let (sha, size, _) = b.upload_build(&snapshot(&root, "1.aot", b"one")).unwrap();
        let prepared = || b.prepare("shop", &sha, size, "", &Built::default(), None, None, None, None).unwrap();
        prepared();
        assert!(b.current("shop").unwrap().is_none() && b.versions("shop").unwrap().is_empty(), "nothing is written yet");
        let deploy = |note: &str| {
            let source = Some(Source { note: note.into(), by: Some(7), ..Default::default() });
            b.make_live(Manifest { source, ..prepared() }).unwrap().manifest
        };
        let first = deploy("one");
        assert_eq!(deploy("two").version, first.version);
        assert_eq!(b.versions("shop").unwrap()[0].source.as_ref().unwrap().note, "two");
        // As written before there was any of this.
        let old = r#"{"app":"a","version":"v","build":"","size":0,"deployed_at":1}"#;
        assert_eq!(serde_json::from_str::<Manifest>(old).unwrap().source, None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_short_version_must_fit_only_one() {
        let (b, root) = setup("prefix");
        let file = root.join("v1.aot");
        std::fs::write(&file, b"\x7fELFone").unwrap();
        let m = b.deploy("hello", &file, "").unwrap().manifest;
        let named = |v: &str| Manifest { version: v.into(), ..m.clone() };
        let versions = [named("a1b2"), named("a1c3"), named("a1"), named("ff00")];
        let pick = |v: &str| pick_version(&versions, v).map(|m| m.map(|m| m.version.clone()));
        assert_eq!(pick("ff").unwrap().as_deref(), Some("ff00"));
        assert_eq!(pick("a1").unwrap().as_deref(), Some("a1"), "all of a version's name");
        assert_eq!(pick("b").unwrap(), None);
        let e = pick("a").unwrap_err();
        assert!(e.contains("a1b2, a1c3, a1") && e.contains("more characters"), "{e}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn assets_go_with_a_version() {
        let (b, root) = setup("assets");
        let v1 = snapshot(&root, "v1.aot", b"one");
        let bundle = root.join("site.tar");
        std::fs::write(&bundle, b"not checked here").unwrap();
        let plain = b.deploy("site", &v1, "").unwrap().manifest;
        assert!(plain.assets.is_empty());

        let (sha, size, uploaded) = b.upload_assets(&bundle).unwrap();
        assert!(uploaded && !b.upload_assets(&bundle).unwrap().2);
        assert!(b.has_assets(&sha).unwrap());
        let a = Assets { sha: sha.clone(), size };
        let with = b.publish("site", &plain.build, plain.size, "", &Built::default(), None, Some(&a), None).unwrap().manifest;
        assert_eq!((with.assets.as_str(), with.assets_size), (sha.as_str(), size));
        assert_ne!(with.version, plain.version, "other files: another version");
        let fetched = root.join("fetched.tar");
        assert!(b.fetch_assets(&sha, &fetched).unwrap());
        assert_eq!(std::fs::read(fetched).unwrap(), b"not checked here");

        let missing = Assets { sha: "0".repeat(64), size: 1 };
        let err = b.publish("site", &plain.build, plain.size, "", &Built::default(), None, Some(&missing), None).unwrap_err();
        assert!(err.contains("not in the bucket"), "{err}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn libs_go_with_a_version() {
        let (b, root) = setup("libs");
        let v1 = snapshot(&root, "v1.aot", b"one");
        let bundle = root.join("libs.tar");
        std::fs::write(&bundle, b"native").unwrap();
        let plain = b.deploy("ffi", &v1, "").unwrap().manifest;
        assert!(plain.libs.is_empty());

        let (sha, size, uploaded) = b.upload_libs(&bundle).unwrap();
        assert!(uploaded && !b.upload_libs(&bundle).unwrap().2);
        assert!(b.has_libs(&sha).unwrap() && !b.has_assets(&sha).unwrap(), "kept apart from static files");
        let l = Assets { sha: sha.clone(), size };
        let with = b.publish("ffi", &plain.build, plain.size, "", &Built::default(), None, None, Some(&l)).unwrap().manifest;
        assert_eq!((with.libs.as_str(), with.libs_size), (sha.as_str(), size));
        assert_ne!(with.version, plain.version, "other libraries: another version");
        let fetched = root.join("fetched.tar");
        assert!(b.fetch_libs(&sha, &fetched).unwrap());
        assert_eq!(std::fs::read(fetched).unwrap(), b"native");

        // Back and forth: each version keeps its own libraries.
        let (_, to) = b.rollback("ffi", Some(&plain.version), None).unwrap();
        assert!(to.libs.is_empty());
        let (_, to) = b.rollback("ffi", Some(&with.version), None).unwrap();
        assert_eq!(to.libs, sha);

        let missing = Assets { sha: "0".repeat(64), size: 1 };
        let err = b.publish("ffi", &plain.build, plain.size, "", &Built::default(), None, None, Some(&missing)).unwrap_err();
        assert!(err.contains("not in the bucket"), "{err}");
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
