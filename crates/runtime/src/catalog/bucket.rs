//! The node's view of a bucket of deployed apps (see `store::bucket` for the
//! layout and the CLI that writes it).
//!
//! It keeps every app's live manifest in memory, so `exists` and `revision`
//! never touch the bucket. With a deploy service (`RUNTIME_API`), the node
//! waits for it to name the apps that changed and re-reads only those; the
//! whole bucket is re-read every 5 minutes as a safety net, and every 30 s
//! while the service is unreachable. Without one, it re-reads everything
//! every `RUNTIME_DEPLOY_POLL`. Each read is an S3/R2 request, which R2 bills.
//! On a cold start it reads the app's `current.json` and downloads the build
//! into a local cache keyed by hash, checking the hash. An app's static
//! files are downloaded the same way, and unpacked into `<cache>/assets/<sha256>/`.
//! A build with native libraries runs from `<cache>/run/<build>-<libs>/`:
//! the snapshot in `bin/` and the libraries unpacked into `lib/`, where the
//! snapshot looks for them, so each version loads its own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use store::blob::BlobStore;
use store::bucket::{sha256_file, Bucket, Built, Manifest};
use store::envseal::EnvKey;
use store::settings::{parse_settings, RequestRules};

use super::secrets::SecretsClient;
use super::{AppSpec, Catalog, Files, Limits, Removals, Revision, Site};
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
    /// Apps by their own domains: from the index, whenever that changes.
    domains: RwLock<HashMap<String, String>>,
    /// The deploy service, for apps with secrets when the bucket can't
    /// give them; None if this node has no access.
    secrets: Option<SecretsClient>,
    /// Opens the secrets sealed in the bucket ([`store::envseal`]): kept in
    /// RUNTIME_DATA, from the deploy service. None until it's known.
    env_key: RwLock<Option<EnvKey>>,
    /// Told when apps are removed.
    removals: std::sync::OnceLock<Arc<dyn Removals>>,
    /// The whole bucket was read at least once.
    loaded: std::sync::atomic::AtomicBool,
    /// Each app's `[log]` settings, and the version they're of.
    request_rules: RwLock<HashMap<String, (String, Arc<RequestRules>)>>,
    /// Static files unpacked on disk, by id: requests check this, not the disk.
    assets_ready: RwLock<HashMap<String, Files>>,
    /// One download of each bundle at a time.
    assets_fetching: OneEach,
    /// One set-up of a build with native libraries at a time.
    libs_fetching: OneEach,
}

/// Work of which one runs at a time for each name, and none while the cache
/// is cleaned.
#[derive(Default)]
struct OneEach {
    running: RwLock<()>,
    names: std::sync::Mutex<HashMap<String, Arc<std::sync::Mutex<()>>>>,
}

impl OneEach {
    fn run<T>(&self, name: &str, work: impl FnOnce() -> T) -> T {
        let _running = self.running.read().unwrap_or_else(|e| e.into_inner());
        let mine = self.names.lock().unwrap().entry(name.to_string()).or_default().clone();
        let out = {
            let _one = mine.lock().unwrap_or_else(|e| e.into_inner());
            work()
        };
        let mut names = self.names.lock().unwrap();
        if Arc::strong_count(&mine) == 2 {
            names.remove(name); // nobody else waits for it
        }
        out
    }

    /// None while something runs.
    fn stop(&self) -> Option<std::sync::RwLockWriteGuard<'_, ()>> {
        self.running.try_write().ok()
    }
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// The snapshot's name in a run folder's `bin/`.
const RUN_SNAPSHOT: &str = "app.aot";

/// A run folder's name: which build with which libraries.
fn run_name(m: &Manifest) -> String {
    format!("{}-{}", m.build.get(..24).unwrap_or(&m.build), m.libs.get(..24).unwrap_or(&m.libs))
}

/// With a deploy service: re-read the whole bucket this often anyway.
const FULL_EVERY: Duration = Duration::from_secs(300);
/// With a deploy service that can't be reached: re-read the bucket this often.
const FALLBACK_EVERY: Duration = Duration::from_secs(30);
/// And ask the service again after this long, twice as long each time, up to
/// [`FALLBACK_EVERY`]. A restart takes it a second or two.
const RETRY_FIRST: Duration = Duration::from_secs(1);
/// Cached builds that aren't live are kept this long after their last use.
const KEEP_UNUSED: Duration = Duration::from_secs(7 * 24 * 3600);
/// The cache is pruned at most this often.
const PRUNE_EVERY: Duration = Duration::from_secs(3600);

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
            Arc::new(BucketCatalog {
                bucket: Bucket::new(store),
                cache,
                defaults,
                node,
                index: RwLock::default(),
                domains: RwLock::default(),
                secrets,
                env_key: Default::default(),
                removals: Default::default(),
                loaded: Default::default(),
                request_rules: Default::default(),
                assets_ready: Default::default(),
                assets_fetching: Default::default(),
                libs_fetching: Default::default(),
            });
        // The bucket server may come up after the node: start anyway, the poller retries.
        if let Err(e) = c.refresh(false) {
            log(Event::Warn, "-", format!("{e}; retrying every poll"));
        }
        Ok(c)
    }

    /// Opens sealed secrets in the bucket with this key from now on.
    pub fn set_env_key(&self, key: EnvKey) {
        *self.env_key.write().unwrap() = Some(key);
    }

    /// The key it opens them with now ([`EnvKey::id`]).
    pub fn env_key_id(&self) -> Option<String> {
        self.env_key.read().unwrap().as_ref().map(EnvKey::id)
    }

    /// The app's secrets at `revision`: from the bucket, sealed, when this
    /// node has the env key and the bucket has them; else from the deploy
    /// service.
    fn secrets_of(&self, app: &str, revision: u64) -> Result<std::collections::BTreeMap<String, String>, String> {
        let key = self.env_key.read().unwrap().clone();
        let bucket_err = match &key {
            Some(key) => match self.bucket.get_env(app, revision) {
                Ok(Some(sealed)) => match key.open(app, revision, &sealed) {
                    Ok(env) => return Ok(env),
                    Err(e) => format!("secrets in the bucket: {e}"),
                },
                // Sealed by the deploy service when it next starts.
                Ok(None) => format!("the bucket has no sealed secrets at revision {revision}"),
                Err(e) => format!("secrets in the bucket: {e}"),
            },
            None => "this node has no env key yet (it gets it from the deploy service)".to_string(),
        };
        match &self.secrets {
            Some(client) => client.fetch(app, revision).map_err(|e| format!("{bucket_err}; {e}")),
            None => Err(format!(
                "it has secrets, and {bucket_err}: set RUNTIME_API and RUNTIME_NODE_TOKEN so the node can get them"
            )),
        }
    }

    /// Who to tell when apps go offline or their data is deleted.
    pub fn set_removals(&self, r: Arc<dyn Removals>) {
        if self.removals.set(r).is_ok() && self.loaded.load(Ordering::SeqCst) {
            self.check_stored(true);
        }
    }

    /// Deletes the data here of offline apps whose team deleted it, maybe
    /// while this node was down. `first`: says so if the bucket looks wrong.
    fn check_stored(&self, first: bool) {
        let Some(r) = self.removals.get() else { return };
        let (stored, live) = (r.stored(), self.names());
        if first && live.is_empty() && !stored.is_empty() {
            log(
                Event::Warn,
                "-",
                format!(
                    "{} lists no apps, but this node has data of {}: is RUNTIME_BUCKET right? The data is kept",
                    self.bucket.store.describe(),
                    stored.len()
                ),
            );
        }
        for app in stored.iter().filter(|a| store::valid_name(a) && !live.contains(a)) {
            match self.bucket.erased(app) {
                Ok(true) => r.erase(app),
                Ok(false) => {}
                Err(e) => log(Event::Warn, app, format!("{e}; asking again later whether its data was deleted")),
            }
        }
    }

    /// Re-reads every app's `current.json`. With `report`, logs what changed.
    pub fn refresh(&self, report: bool) -> Result<(), String> {
        let next: HashMap<String, Manifest> = self.bucket.live()?.into_iter().map(|m| (m.app.clone(), m)).collect();
        let first = !self.loaded.swap(true, Ordering::SeqCst);
        let removed: Vec<String> = {
            let index = self.index.read().unwrap();
            index.keys().filter(|a| !next.contains_key(*a)).cloned().collect()
        };
        self.update(next, report);
        if let (Some(r), false) = (self.removals.get(), removed.is_empty()) {
            r.offline(&removed);
        }
        self.check_stored(first);
        Ok(())
    }

    fn update(&self, next: HashMap<String, Manifest>, report: bool) {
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
        self.index_domains(&index);
    }

    fn index_domains(&self, index: &HashMap<String, Manifest>) {
        let next = index.iter().flat_map(|(app, m)| m.domains.iter().map(|d| (d.clone(), app.clone()))).collect();
        *self.domains.write().unwrap() = next;
    }

    /// Re-reads only these apps' `current.json`, as the deploy service named
    /// them. Logs what changed.
    pub fn refresh_apps(&self, apps: &[String]) -> Result<(), String> {
        let mut read = Vec::with_capacity(apps.len());
        let mut erased = Vec::new();
        for app in apps {
            let m = self.bucket.current(app)?;
            if m.is_none() && self.removals.get().is_some() && self.bucket.erased(app)? {
                erased.push(app);
            }
            read.push((app.clone(), m));
        }
        let mut gone = Vec::new();
        let mut index = self.index.write().unwrap();
        for (app, m) in read {
            match (index.get(&app), m) {
                (None, Some(m)) => {
                    log(Event::Info, &app, format!("deployed {} ({})", m.version, crate::telemetry::format::mb(m.size)));
                    index.insert(app, m);
                }
                (Some(old), Some(m)) => {
                    if old.version != m.version {
                        log(Event::Info, &app, format!("new version {} -> {}", old.version, m.version));
                    } else if old.secrets != m.secrets {
                        log(Event::Info, &app, "env changed");
                    }
                    index.insert(app, m);
                }
                (Some(_), None) => {
                    log(Event::Info, &app, "removed from the bucket");
                    index.remove(&app);
                    gone.push(app);
                }
                (None, None) => {}
            }
        }
        self.index_domains(&index);
        drop(index);
        if let (Some(r), false) = (self.removals.get(), gone.is_empty()) {
            r.offline(&gone);
        }
        if let Some(r) = self.removals.get() {
            erased.into_iter().for_each(|app| r.erase(app));
        }
        Ok(())
    }

    /// Keeps the index current on its own thread: told by the deploy service
    /// when it has one, else re-reading the bucket every `every`.
    pub fn watch(self: &Arc<Self>, every: Duration) {
        let cache = self.keep_cache();
        if self.secrets.is_some() {
            let c = self.clone();
            std::thread::Builder::new()
                .name("deploy-changes".into())
                .spawn(move || c.follow_service(cache))
                .expect("spawn deploy watcher");
        } else {
            self.poll(every, cache);
        }
    }

    /// Downloads new builds and prunes old ones each time it's told to, on a
    /// thread of its own: a big download doesn't keep the node from hearing
    /// about other deploys. Told several times meanwhile, it looks once more.
    fn keep_cache(self: &Arc<Self>) -> SyncSender<()> {
        let (tell, told) = std::sync::mpsc::sync_channel(1);
        let c = self.clone();
        std::thread::Builder::new()
            .name("build-cache".into())
            .spawn(move || {
                let mut pruned: Option<Instant> = None;
                while told.recv().is_ok() {
                    c.prefetch(); // only builds not on disk: a file check each
                    if pruned.is_none_or(|t| t.elapsed() >= PRUNE_EVERY) {
                        c.prune();
                        pruned = Some(Instant::now());
                    }
                }
            })
            .expect("spawn build cache");
        tell
    }

    /// Waits on the deploy service for changes and reads only the apps it
    /// names. The whole bucket every [`FULL_EVERY`] as a safety net, and
    /// every [`FALLBACK_EVERY`] while the service can't be reached.
    fn follow_service(&self, cache: SyncSender<()>) {
        let Some(client) = &self.secrets else { return };
        let mut cursor: Option<(String, u64)> = None;
        let mut last_full = Instant::now();
        let mut down: Option<String> = None;
        let mut retry = RETRY_FIRST;
        loop {
            match client.changes(cursor.as_ref().map(|(e, _)| e.as_str()), cursor.as_ref().map(|(_, s)| *s), 25) {
                Ok(c) => {
                    if down.take().is_some() {
                        log(Event::Info, "-", "the deploy service is reachable again");
                    }
                    retry = RETRY_FIRST;
                    let full = c.full || last_full.elapsed() >= FULL_EVERY;
                    let read = if full { self.refresh(true) } else if c.apps.is_empty() { Ok(()) } else { self.refresh_apps(&c.apps) };
                    match read {
                        Ok(()) => {
                            if full || !c.apps.is_empty() {
                                let _ = cache.try_send(());
                            }
                            if full {
                                last_full = Instant::now();
                            }
                            cursor = Some((c.epoch, c.seq));
                        }
                        // The bucket is down: keep the cursor, ask again shortly.
                        Err(e) => {
                            log(Event::Warn, "-", format!("{e}; apps keep their last known version"));
                            std::thread::sleep(Duration::from_secs(2));
                        }
                    }
                }
                // The cursor stays: if the service restarted, it says to read
                // everything again.
                Err(e) => {
                    if down.as_deref() != Some(e.as_str()) {
                        log(Event::Warn, "-", format!("{e}; re-reading the bucket every {}s until it's back", FALLBACK_EVERY.as_secs()));
                        down = Some(e);
                    }
                    std::thread::sleep(retry);
                    retry = (retry * 2).min(FALLBACK_EVERY);
                    if last_full.elapsed() >= FALLBACK_EVERY && self.refresh(true).is_ok() {
                        let _ = cache.try_send(());
                        last_full = Instant::now();
                    }
                }
            }
        }
    }

    /// Refreshes the index every `every`, on its own thread. While the bucket
    /// can't be read, apps keep their last known version; an error is logged
    /// when it changes, and once when the bucket is back.
    fn poll(self: &Arc<Self>, every: Duration, cache: SyncSender<()>) {
        let c = self.clone();
        std::thread::Builder::new()
            .name("deploy-poll".into())
            .spawn(move || {
                let mut last_err: Option<String> = None;
                loop {
                    std::thread::sleep(every);
                    match c.refresh(true) {
                        Ok(()) => {
                            let _ = cache.try_send(());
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
    // `runs_on` asks the same for another node.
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

    /// Downloads the builds of live versions that aren't on disk yet, so the
    /// first request after a deploy doesn't wait for a download.
    pub fn prefetch(&self) {
        let missing: Vec<(String, Manifest)> = self
            .index
            .read()
            .unwrap()
            .iter()
            .filter(|(_, m)| !m.is_static() && self.check_compatible(m).is_ok() && (!self.has_build(m) || !self.has_run_dir(m)))
            .map(|(a, m)| (a.clone(), m.clone()))
            .collect();
        let assets: Vec<(String, Manifest)> = self
            .index
            .read()
            .unwrap()
            .iter()
            .filter(|(_, m)| !m.assets.is_empty() && !self.assets_ready.read().unwrap().contains_key(&m.assets))
            .map(|(a, m)| (a.clone(), m.clone()))
            .collect();
        for (app, m) in assets {
            let t0 = Instant::now();
            match self.fetch_assets(&m.assets) {
                Ok(_) => log(
                    Event::Info,
                    &app,
                    format!(
                        "static files {} ready ({}) in {}",
                        &m.assets[..12],
                        crate::telemetry::format::mb(m.assets_size),
                        crate::telemetry::format::ms(t0.elapsed())
                    ),
                ),
                Err(e) => log(Event::Warn, &app, format!("{e}; they download on the next request for one")),
            }
        }
        for (app, m) in missing {
            let t0 = Instant::now();
            match self.local_run(&m) {
                Ok(_) => log(
                    Event::Info,
                    &app,
                    format!(
                        "downloaded build {} ({}{}) in {}",
                        &m.build[..12],
                        crate::telemetry::format::mb(m.size + m.libs_size),
                        if m.libs.is_empty() { "" } else { " with native libraries" },
                        crate::telemetry::format::ms(t0.elapsed())
                    ),
                ),
                Err(e) => log(Event::Warn, &app, format!("{e}; it downloads on its next start")),
            }
        }
    }

    /// Deletes cached builds that aren't live and weren't used for
    /// [`KEEP_UNUSED`] (a rollback to one downloads it again), and leftover
    /// partial downloads.
    pub fn prune(&self) {
        let live: std::collections::HashSet<String> =
            self.index.read().unwrap().values().map(|m| format!("{}.aot", m.build)).collect();
        let Ok(dir) = std::fs::read_dir(&self.cache) else { return };
        let (mut n, mut bytes) = (0, 0);
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(md) = e.metadata() else { continue };
            let age = md.modified().ok().and_then(|t| t.elapsed().ok()).unwrap_or_default();
            let stale = if name.starts_with(".tmp-") {
                age > Duration::from_secs(3600)
            } else {
                name.ends_with(".aot") && !live.contains(&name) && age > KEEP_UNUSED
            };
            if stale && std::fs::remove_file(e.path()).is_ok() {
                n += 1;
                bytes += md.len();
            }
        }
        if n > 0 {
            log(Event::Info, "-", format!("removed {n} unused build(s) from the cache ({})", crate::telemetry::format::mb(bytes)));
        }
        self.prune_assets();
        self.prune_runs();
    }

    /// Downloads and unpacks static files `id`, unless they're there.
    fn download_assets(&self, id: &str) -> Result<Files, String> {
        let dir = self.assets_dir(id);
        if dir.is_dir() {
            return Ok(self.files_ready(id, dir));
        }
        let root = self.cache.join("assets");
        std::fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let (tar, tmp) = (root.join(format!(".tmp-{}-{seq}.tar", std::process::id())), root.join(format!(".tmp-{}-{seq}", std::process::id())));
        let result = (|| {
            if !self.bucket.fetch_assets(id, &tar)? {
                return Err(format!("static files {} are missing from the bucket", &id[..12]));
            }
            let (sha, _) = sha256_file(&tar)?;
            if sha != id {
                return Err(format!("static files {} are corrupt in the bucket (got {})", &id[..12], &sha[..12]));
            }
            store::assets::unpack(&tar, &tmp)?;
            std::fs::rename(&tmp, &dir).map_err(|e| format!("{}: {e}", dir.display()))
        })();
        let _ = std::fs::remove_file(&tar);
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        result?;
        Ok(self.files_ready(id, dir))
    }

    /// Deletes run folders (builds with native libraries) that aren't live
    /// and weren't used for [`KEEP_UNUSED`], and leftovers of set-ups that
    /// broke off.
    fn prune_runs(&self) {
        let live: std::collections::HashSet<String> =
            self.index.read().unwrap().values().filter(|m| !m.libs.is_empty()).map(run_name).collect();
        let Ok(dir) = std::fs::read_dir(self.cache.join("run")) else { return };
        let Some(_none) = self.libs_fetching.stop() else { return }; // next time
        let mut n = 0;
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let age = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).unwrap_or_default();
            let stale = name.starts_with(".tmp-") || (!live.contains(&name) && age > KEEP_UNUSED);
            if stale && (std::fs::remove_dir_all(e.path()).is_ok() || std::fs::remove_file(e.path()).is_ok()) {
                n += 1;
            }
        }
        if n > 0 {
            log(Event::Info, "-", format!("removed {n} unused build(s) with native libraries from the cache"));
        }
    }

    /// Deletes unpacked static files that aren't live and were unpacked more
    /// than [`KEEP_UNUSED`] ago, and leftovers of unpacks that broke off.
    fn prune_assets(&self) {
        let live: std::collections::HashSet<String> = self.index.read().unwrap().values().map(|m| m.assets.clone()).collect();
        let Ok(dir) = std::fs::read_dir(self.cache.join("assets")) else { return };
        let Some(_none) = self.assets_fetching.stop() else { return }; // next time
        let mut n = 0;
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let age = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).unwrap_or_default();
            // `<id>`, or its gzip copies in `<id>.gz` (`<id>.gz.tmp` while they're made).
            let id = name.split('.').next().unwrap_or_default();
            let stale = name.starts_with(".tmp-") || (!live.contains(id) && age > KEEP_UNUSED);
            if stale {
                self.assets_ready.write().unwrap().remove(&name);
                if std::fs::remove_dir_all(e.path()).is_ok() || std::fs::remove_file(e.path()).is_ok() {
                    n += 1;
                }
            }
        }
        if n > 0 {
            log(Event::Info, "-", format!("removed {n} unused set(s) of static files from the cache"));
        }
    }

    fn run_dir(&self, m: &Manifest) -> PathBuf {
        self.cache.join("run").join(run_name(m))
    }

    /// The build's run folder is set up, or it needs none.
    fn has_run_dir(&self, m: &Manifest) -> bool {
        m.libs.is_empty() || self.run_dir(m).is_dir()
    }

    /// Where the version runs from: its snapshot, and the folder with `bin/`
    /// and `lib/` when it has native libraries. Downloads and unpacks what's
    /// missing.
    fn local_run(&self, m: &Manifest) -> Result<(PathBuf, Option<PathBuf>), String> {
        let build = self.local_build(m)?;
        if m.libs.is_empty() {
            return Ok((build, None));
        }
        if !store::bucket::is_sha256(&m.libs) {
            return Err(format!("version {}: bad native libraries hash", m.version));
        }
        let dir = self.run_dir(m);
        let artifact = dir.join("bin").join(RUN_SNAPSHOT);
        if dir.is_dir() {
            // Mark it used, so pruning keeps it while it still starts.
            let _ = std::fs::File::open(&dir).and_then(|f| f.set_modified(std::time::SystemTime::now()));
            return Ok((artifact, Some(dir)));
        }
        self.libs_fetching.run(&run_name(m), || self.set_up_run(m, &build, &dir))?;
        Ok((artifact, Some(dir)))
    }

    /// Downloads the version's native libraries and puts them with its build
    /// in `dir`, unless that's done.
    fn set_up_run(&self, m: &Manifest, build: &Path, dir: &Path) -> Result<(), String> {
        if dir.is_dir() {
            return Ok(());
        }
        let root = self.cache.join("run");
        std::fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let (tar, tmp) = (root.join(format!(".tmp-{}-{seq}.tar", std::process::id())), root.join(format!(".tmp-{}-{seq}", std::process::id())));
        let result = (|| {
            if !self.bucket.fetch_libs(&m.libs, &tar)? {
                return Err(format!("native libraries {} are missing from the bucket", &m.libs[..12]));
            }
            let (sha, _) = sha256_file(&tar)?;
            if sha != m.libs {
                return Err(format!("native libraries {} are corrupt in the bucket (got {})", &m.libs[..12], &sha[..12]));
            }
            std::fs::create_dir(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
            store::assets::unpack_with(&tar, &tmp.join("lib"), &store::assets::LIBS)?;
            let bin = tmp.join("bin");
            std::fs::create_dir(&bin).map_err(|e| format!("{}: {e}", bin.display()))?;
            // Same disk: a link costs nothing; else a copy.
            let snap = bin.join(RUN_SNAPSHOT);
            std::fs::hard_link(build, &snap)
                .or_else(|_| std::fs::copy(build, &snap).map(|_| ()))
                .map_err(|e| format!("{}: {e}", snap.display()))?;
            std::fs::rename(&tmp, dir).map_err(|e| format!("{}: {e}", dir.display()))
        })();
        let _ = std::fs::remove_file(&tar);
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        result
    }

    fn has_build(&self, m: &Manifest) -> bool {
        std::fs::metadata(self.cache.join(format!("{}.aot", m.build))).is_ok_and(|md| md.len() == m.size)
    }

    /// The build on local disk, downloaded and checked if needed.
    fn local_build(&self, m: &Manifest) -> Result<PathBuf, String> {
        if m.build.len() != 64 || !m.build.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("version {}: bad build hash", m.version));
        }
        let path = self.cache.join(format!("{}.aot", m.build));
        if self.has_build(m) {
            // Mark it used, so pruning keeps builds that still start.
            let _ = std::fs::File::options().append(true).open(&path).and_then(|f| f.set_modified(std::time::SystemTime::now()));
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

/// Makes gzip copies of static files `id` in the background, unless they're
/// there: until they are, the files go out as they are.
fn make_gzipped(id: &str, files: &Files) {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let (dir, dest) = (files.dir.clone(), files.gzipped());
    if dest.is_dir() {
        return;
    }
    let short = id.get(..12).unwrap_or(id).to_string();
    let work = move || {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        if dest.is_dir() {
            return;
        }
        let tmp = dest.with_extension("gz.tmp");
        let _ = std::fs::remove_dir_all(&tmp); // from a node that stopped halfway
        let made = store::assets::compress(&dir, &tmp)
            .and_then(|c| std::fs::rename(&tmp, &dest).map(|_| c).map_err(|e| format!("{}: {e}", dest.display())));
        match made {
            Ok(c) if c.files > 0 => {
                let mb = crate::telemetry::format::mb;
                log(Event::Info, "-", format!("static files {short}: compressed {} files, {} to {}", c.files, mb(c.from), mb(c.to)));
            }
            Ok(_) => {}
            Err(e) => {
                let _ = std::fs::remove_dir_all(&tmp);
                log(Event::Warn, "-", format!("static files {short}: not compressed: {e}"));
            }
        }
    };
    if let Err(e) = std::thread::Builder::new().name("gzip".into()).spawn(work) {
        log(Event::Warn, "-", format!("static files aren't compressed: {e}"));
    }
}

impl BucketCatalog {
    fn assets_dir(&self, id: &str) -> PathBuf {
        self.cache.join("assets").join(id)
    }
}

impl BucketCatalog {
    /// Static files `id` are in `dir`: reads their rules, once.
    fn files_ready(&self, id: &str, dir: PathBuf) -> Files {
        if let Some(f) = self.assets_ready.read().unwrap().get(id) {
            return f.clone();
        }
        let (rules, problems) = store::rules::Rules::read(&dir);
        for p in problems {
            // Deployed before deploys checked them.
            log(Event::Warn, "-", format!("static files {}: {p}; left out", &id[..12]));
        }
        let files = Files { dir, rules: Arc::new(rules) };
        self.assets_ready.write().unwrap().insert(id.to_string(), files.clone());
        make_gzipped(id, &files);
        files
    }
}

impl Catalog for BucketCatalog {
    fn all_settings(&self) -> std::collections::BTreeMap<String, String> {
        let index = self.index.read().unwrap();
        index.iter().filter(|(_, m)| !m.is_static()).map(|(a, m)| (a.clone(), m.settings.clone())).collect()
    }

    fn is_preview(&self, name: &str) -> bool {
        self.index.read().unwrap().get(name).is_some_and(|m| m.preview)
    }

    fn request_rules(&self, name: &str) -> Arc<RequestRules> {
        let index = self.index.read().unwrap();
        let Some(m) = index.get(name) else { return Default::default() };
        if let Some((v, r)) = self.request_rules.read().unwrap().get(name) {
            if *v == m.version {
                return r.clone();
            }
        }
        let rules = Arc::new(store::settings::request_rules(&m.settings));
        let mut known = self.request_rules.write().unwrap();
        known.retain(|app, _| index.contains_key(app));
        known.insert(name.to_string(), (m.version.clone(), rules.clone()));
        rules
    }

    fn runs_on(&self, name: &str, target: &str, dart: &str) -> bool {
        let index = self.index.read().unwrap();
        index.get(name).is_some_and(|m| {
            (m.target.is_empty() || m.target == target) && (m.dart.is_empty() || dart.is_empty() || m.dart == dart)
        })
    }

    fn site(&self, name: &str) -> Option<Site> {
        let index = self.index.read().unwrap();
        let m = index.get(name).filter(|m| !m.assets.is_empty())?;
        Some(Site { assets: m.assets.clone(), spa: m.spa, only: m.is_static() })
    }

    fn assets_ready(&self, id: &str) -> Option<Files> {
        self.assets_ready.read().unwrap().get(id).cloned()
    }

    fn fetch_assets(&self, id: &str) -> Result<Files, String> {
        if !store::bucket::is_sha256(id) {
            return Err(format!("bad static files id {id:?}"));
        }
        self.assets_fetching.run(id, || self.download_assets(id))
    }

    fn exists(&self, name: &str) -> bool {
        self.index.read().unwrap().contains_key(name)
    }

    fn load(&self, name: &str) -> Result<Option<AppSpec>, String> {
        // The index is current (the deploy service names changed apps at
        // once), so a cold start costs no bucket request. Only an app the
        // index doesn't know yet is read from the bucket.
        let known = self.index.read().unwrap().get(name).cloned();
        let m = match known {
            Some(m) => m,
            None => match self.bucket.current(name)? {
                Some(m) => m,
                None => return Ok(None),
            },
        };
        let spec = self.load_version(&m)?;
        self.index.write().unwrap().entry(name.to_string()).or_insert(m);
        Ok(Some(spec))
    }

    fn load_version(&self, m: &Manifest) -> Result<AppSpec, String> {
        if m.is_static() {
            return Err(format!("version {} is a static site: it has no server to start", m.version));
        }
        self.check_compatible(m)?;
        let s = parse_settings(&m.settings, &self.defaults).map_err(|e| format!("version {}: {e}", m.version))?;
        let mut env = s.env;
        if m.secrets > 0 {
            env.extend(self.secrets_of(&m.app, m.secrets)?); // over the settings file's [env]
        }
        let (artifact, root) = self.local_run(m)?;
        let version = Some(m.revision());
        let main_domain = Some(m.main_domain.clone()).filter(|d| !d.is_empty());
        let kv_of = Some(m.kv_of.clone()).filter(|a| !a.is_empty());
        Ok(AppSpec {
            name: m.app.clone(),
            artifact,
            root,
            limits: s.limits,
            env,
            listen: s.listen,
            args: s.args,
            idle_timeout: s.idle_timeout,
            max_copies: s.max_copies,
            max_in_flight: s.max_in_flight,
            request_timeout: s.request_timeout,
            kv_of,
            kv: s.kv,
            objects: s.objects,
            queues: s.queue.into_iter().map(|q| q.name).collect(),
            postgres: s.postgres,
            version,
            main_domain,
        })
    }

    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.index.read().unwrap().keys().cloned().collect();
        v.sort();
        v
    }

    fn describe(&self) -> String {
        self.bucket.store.describe()
    }

    fn by_domain(&self, host: &str) -> Option<String> {
        let domains = self.domains.read().unwrap();
        if domains.is_empty() {
            return None;
        }
        domains.get(host).cloned()
    }

    fn main_domain(&self, name: &str) -> Option<String> {
        let index = self.index.read().unwrap();
        index.get(name).map(|m| &m.main_domain).filter(|d| !d.is_empty()).cloned()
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
    fn hears_of_a_deploy_soon_after_the_service_failed_once() {
        use std::io::{Read, Write};
        let (b, root) = setup("retry");
        let node = Built { dart: String::new(), target: String::new() };
        // Given a deploy service whose first answer is an error
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            let answers = [
                "HTTP/1.1 502 Bad Gateway\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                "HTTP/1.1 200 OK\r\ncontent-length: 44\r\nconnection: close\r\n\r\n{\"epoch\":\"e\",\"seq\":1,\"apps\":[],\"full\":true }",
            ];
            for a in answers {
                let (mut s, _) = l.accept().unwrap();
                let _ = s.read(&mut [0u8; 4096]);
                s.write_all(a.as_bytes()).unwrap();
            }
        });
        let c = BucketCatalog::open(b.store.clone(), root.join("cache"), Limits::default(), node, Some(SecretsClient::new(url.as_str(), "t"))).unwrap();
        let d = b.deploy("shop", &snapshot(&root, "v1.aot", b"one"), "").unwrap();
        // When the node follows it, then it knows the app and has its build long before 30 s
        c.watch(Duration::from_secs(60));
        let (t0, build) = (Instant::now(), root.join("cache").join(format!("{}.aot", d.manifest.build)));
        while !(c.exists("shop") && build.exists()) {
            assert!(t0.elapsed() < Duration::from_secs(10), "not told");
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn prefetches_starts_from_memory_and_prunes() {
        let (b, root) = setup("prefetch");
        let v1 = snapshot(&root, "v1.aot", b"one");
        let v2 = snapshot(&root, "v2.aot", b"two");
        let d1 = b.deploy("shop", &v1, "").unwrap();
        let node = Built { dart: String::new(), target: String::new() };
        let c = BucketCatalog::open(b.store.clone(), root.join("cache"), Limits::default(), node, None).unwrap();
        let cached = |m: &Manifest| root.join("cache").join(format!("{}.aot", m.build));

        // Told of a deploy: the build is on disk before any request.
        assert!(!cached(&d1.manifest).exists());
        c.prefetch();
        assert!(cached(&d1.manifest).exists());

        // A cold start reads nothing from the bucket: it works with the
        // bucket's copy of current.json gone.
        let current = root.join("bucket/apps/shop/current.json");
        let saved = std::fs::read(&current).unwrap();
        std::fs::remove_file(&current).unwrap();
        assert!(c.load("shop").unwrap().is_some());
        std::fs::write(&current, saved).unwrap();

        // A new version: the old build is kept until it's unused for a week.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let d2 = b.deploy("shop", &v2, "").unwrap();
        c.refresh_apps(&["shop".to_string()]).unwrap();
        c.prefetch();
        std::fs::write(root.join("cache/.tmp-1-1"), b"partial").unwrap();
        c.prune();
        assert!(cached(&d1.manifest).exists() && cached(&d2.manifest).exists(), "recent: kept");
        let week_ago = std::time::SystemTime::now() - KEEP_UNUSED - Duration::from_secs(60);
        for f in [cached(&d1.manifest), cached(&d2.manifest), root.join("cache/.tmp-1-1")] {
            std::fs::File::options().append(true).open(&f).unwrap().set_modified(week_ago).unwrap();
        }
        c.prune();
        assert!(!cached(&d1.manifest).exists(), "old and not live: removed");
        assert!(cached(&d2.manifest).exists(), "live: kept however old");
        assert!(!root.join("cache/.tmp-1-1").exists(), "a partial download: removed");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn request_rules_follow_the_live_version() {
        let (b, root) = setup("logrules");
        let v1 = snapshot(&root, "v1.aot", b"one");
        b.deploy("shop", &v1, "[log]\nquery = false\n").unwrap();
        let c = BucketCatalog::open(b.store.clone(), root.join("cache"), Limits::default(), Built::default(), None).unwrap();
        c.refresh(false).unwrap();
        assert!(!c.request_rules("shop").log.query && c.request_rules("shop").log.requests);
        b.deploy("shop", &v1, "[log]\nrequests = false\n").unwrap();
        c.refresh(false).unwrap();
        assert!(c.request_rules("shop").log.query && !c.request_rules("shop").log.requests);
        assert_eq!(*c.request_rules("nope"), RequestRules::default());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn starts_apps_with_secrets_from_the_bucket_alone() {
        let (b, root) = setup("sealed");
        let v1 = snapshot(&root, "v1.aot", b"one");
        b.deploy("shop", &v1, "[env]\nMODE = \"plain\"\nKEY = \"from settings\"\n").unwrap();
        let key = EnvKey::from_hex(&"ab".repeat(32)).unwrap();
        let env = std::collections::BTreeMap::from([("KEY".to_string(), "sealed".to_string())]);
        b.put_env("shop", 2, &key.seal("shop", 2, &env)).unwrap();
        b.set_secrets("shop", 2).unwrap();
        // No deploy service at all.
        let c = BucketCatalog::open(b.store.clone(), root.join("cache"), Limits::default(), Built::default(), None).unwrap();

        // No key yet: can't start, and says why.
        let err = c.load("shop").unwrap_err();
        assert!(err.contains("no env key"), "{err}");

        c.set_env_key(key.clone());
        let spec = c.load("shop").unwrap().unwrap();
        assert_eq!(spec.env["KEY"], "sealed", "secrets win over the settings file");
        assert_eq!(spec.env["MODE"], "plain");

        // A revision the bucket has no sealed copy of: not started with older values.
        b.set_secrets("shop", 3).unwrap();
        c.refresh_apps(&["shop".to_string()]).unwrap();
        assert!(c.load("shop").unwrap_err().contains("revision 3"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_slow_download_holds_up_only_its_own() {
        let all = Arc::new(OneEach::default());
        let (began, go) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        let slow = std::thread::spawn({
            let all = all.clone();
            move || all.run("a", || (began.0.send(()).unwrap(), go.1.recv().unwrap()))
        });
        began.1.recv().unwrap();
        assert_eq!(all.run("b", || 1), 1, "another name doesn't wait");
        assert!(all.stop().is_none(), "no cleaning meanwhile");
        let same = std::thread::spawn({
            let all = all.clone();
            move || all.run("a", || 2)
        });
        std::thread::sleep(Duration::from_millis(50));
        assert!(!same.is_finished(), "the same name does");
        go.0.send(()).unwrap();
        slow.join().unwrap();
        assert_eq!(same.join().unwrap(), 2);
        assert!(all.stop().is_some() && all.names.lock().unwrap().is_empty());
    }

    #[test]
    fn fetches_and_prunes_static_files() {
        let (b, root) = setup("assets");
        let v1 = snapshot(&root, "v1.aot", b"one");
        let site = root.join("site");
        std::fs::create_dir_all(site.join("css")).unwrap();
        std::fs::write(site.join("index.html"), "<h1>hi</h1>").unwrap();
        std::fs::write(site.join("css/site.css"), "body{}").unwrap();
        store::assets::pack(&site, &root.join("site.tar")).unwrap();
        let (sha, size, _) = b.upload_assets(&root.join("site.tar")).unwrap();
        let plain = b.deploy("shop", &v1, "").unwrap().manifest;
        let a = store::bucket::Assets { sha: sha.clone(), size };
        b.publish("shop", &plain.build, plain.size, "", &Built::default(), None, Some(&a), None).unwrap();
        let node = Built { dart: String::new(), target: String::new() };
        let c = BucketCatalog::open(b.store.clone(), root.join("cache"), Limits::default(), node, None).unwrap();

        assert_eq!(c.site("shop").map(|s| s.assets), Some(sha.clone()));
        assert_eq!(c.site("nope"), None);
        assert!(c.assets_ready(&sha).is_none(), "not downloaded yet");
        c.prefetch();
        let dir = c.assets_ready(&sha).expect("ready after prefetch").dir;
        assert_eq!(std::fs::read_to_string(dir.join("css/site.css")).unwrap(), "body{}");
        assert_eq!(c.fetch_assets(&sha).unwrap().dir, dir, "already there: no download");

        // A new version without them: kept a week, then removed.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        b.deploy("shop", &v1, "memory = \"64MB\"\n").unwrap();
        c.refresh(false).unwrap();
        assert_eq!(c.site("shop"), None);
        c.prune();
        assert!(dir.is_dir(), "recent: kept");
        let week_ago = std::time::SystemTime::now() - KEEP_UNUSED - Duration::from_secs(60);
        std::fs::File::open(&dir).unwrap().set_modified(week_ago).unwrap();
        c.prune();
        assert!(!dir.exists() && c.assets_ready(&sha).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn serves_static_sites_without_a_build() {
        let (b, root) = setup("static");
        let site = root.join("site");
        std::fs::create_dir_all(&site).unwrap();
        std::fs::write(site.join("index.html"), "<h1>hi</h1>").unwrap();
        store::assets::pack(&site, &root.join("site.tar")).unwrap();
        let (sha, size, _) = b.upload_assets(&root.join("site.tar")).unwrap();
        let a = store::bucket::Assets { sha: sha.clone(), size };
        assert!(b.publish("blog", "", 0, "", &Built::default(), None, None, None).unwrap_err().contains("static files"));
        b.publish("blog", "", 0, "spa = true\n", &Built::default(), None, Some(&a), None).unwrap();
        let node = Built { dart: "3.14.1".into(), target: "linux-x64".into() };
        let c = BucketCatalog::open(b.store.clone(), root.join("cache"), Limits::default(), node, None).unwrap();

        assert_eq!(c.site("blog"), Some(Site { assets: sha.clone(), spa: true, only: true }));
        c.prefetch();
        assert!(c.assets_ready(&sha).is_some(), "its files are fetched");
        assert!(c.load("blog").unwrap_err().contains("static site"), "nothing to start");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn runs_builds_with_their_own_native_libraries() {
        let (b, root) = setup("libs");
        let v1 = snapshot(&root, "v1.aot", b"one");
        let upload = |name: &str, body: &[u8]| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("librust_http.so"), body).unwrap();
            let tar = root.join(format!("{name}.tar"));
            store::assets::pack_with(&dir, &tar, &store::assets::LIBS).unwrap();
            let (sha, size, _) = b.upload_libs(&tar).unwrap();
            store::bucket::Assets { sha, size }
        };
        let (old, new) = (upload("abi5", b"ABI 5"), upload("abi6", b"ABI 6"));
        let plain = b.deploy("old", &v1, "").unwrap().manifest;
        b.publish("old", &plain.build, plain.size, "", &Built::default(), None, None, Some(&old)).unwrap();
        b.publish("new", &plain.build, plain.size, "", &Built::default(), None, None, Some(&new)).unwrap();
        let node = Built { dart: String::new(), target: String::new() };
        let c = BucketCatalog::open(b.store.clone(), root.join("cache"), Limits::default(), node, None).unwrap();

        // The same build, each with the libraries it was deployed with.
        let lib = |app: &str| {
            let spec = c.load(app).unwrap().unwrap();
            let dir = spec.root.clone().expect("runs from a folder");
            assert_eq!(spec.artifact, dir.join("bin/app.aot"));
            assert_eq!(std::fs::read(&spec.artifact).unwrap(), std::fs::read(&v1).unwrap());
            (dir.clone(), std::fs::read_to_string(dir.join("lib/librust_http.so")).unwrap())
        };
        let (old_dir, old_lib) = lib("old");
        let (new_dir, new_lib) = lib("new");
        assert_eq!((old_lib.as_str(), new_lib.as_str()), ("ABI 5", "ABI 6"));
        assert_ne!(old_dir, new_dir);
        assert_eq!(lib("old").0, old_dir, "set up once");

        // Without libraries: just the snapshot, as before.
        b.deploy("plain", &v1, "").unwrap();
        c.refresh(false).unwrap();
        assert!(c.load("plain").unwrap().unwrap().root.is_none());

        // Unused for a week: removed, and set up again when needed.
        b.deploy("old", &v1, "memory = \"64MB\"\n").unwrap();
        c.refresh(false).unwrap();
        let week_ago = std::time::SystemTime::now() - KEEP_UNUSED - Duration::from_secs(60);
        std::fs::File::open(&old_dir).unwrap().set_modified(week_ago).unwrap();
        std::fs::File::open(&new_dir).unwrap().set_modified(week_ago).unwrap();
        c.prune();
        assert!(!old_dir.exists(), "not live: removed");
        assert!(new_dir.is_dir(), "live: kept");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// What a catalog said about removed apps.
    #[derive(Default)]
    struct Heard(std::sync::Mutex<Vec<String>>);

    impl Removals for Heard {
        fn offline(&self, apps: &[String]) {
            self.0.lock().unwrap().push(format!("offline {}", apps.join(",")));
        }
        fn erase(&self, app: &str) {
            self.0.lock().unwrap().push(format!("erase {app}"));
        }
        fn stored(&self) -> Vec<String> {
            vec!["shop".into(), "chat".into(), "gone".into()]
        }
    }

    #[test]
    fn tells_which_apps_went_offline_and_whose_data_goes() {
        let (b, root) = setup("removals");
        let v1 = snapshot(&root, "v1.aot", b"one");
        b.deploy("shop", &v1, "").unwrap();
        b.deploy("chat", &v1, "").unwrap();
        let node = Built { dart: String::new(), target: String::new() };
        let c = BucketCatalog::open(b.store.clone(), root.join("cache"), Limits::default(), node, None).unwrap();
        let heard = Arc::new(Heard::default());
        c.set_removals(heard.clone());
        // `gone` isn't in the bucket: no reason to delete what it stored.
        assert!(heard.0.lock().unwrap().is_empty());
        assert!(!b.erase("chat").unwrap(), "live");
        b.remove("chat").unwrap();
        c.refresh_apps(&["chat".to_string()]).unwrap();
        b.deploy("blog", &v1, "").unwrap();
        b.remove("shop").unwrap();
        c.refresh(false).unwrap();
        assert_eq!(*heard.0.lock().unwrap(), ["offline chat", "offline shop"]);
        // Its team deletes the data: only that does, here or after a restart.
        assert!(b.erase("chat").unwrap());
        c.refresh_apps(&["chat".to_string()]).unwrap();
        c.refresh(false).unwrap();
        assert_eq!(heard.0.lock().unwrap()[2..], ["erase chat", "erase chat"]);
        // Back again: what it stores now is new.
        b.deploy("chat", &v1, "").unwrap();
        b.remove("chat").unwrap();
        c.refresh(false).unwrap();
        assert_eq!(heard.0.lock().unwrap().len(), 4);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refresh_apps_reads_only_the_apps_named() {
        let (b, root) = setup("named");
        let v1 = snapshot(&root, "v1.aot", b"one");
        let v2 = snapshot(&root, "v2.aot", b"two");
        b.deploy("shop", &v1, "").unwrap();
        b.deploy("chat", &v1, "").unwrap();
        let node = Built { dart: String::new(), target: String::new() };
        let c = BucketCatalog::open(b.store.clone(), root.join("cache"), Limits::default(), node, None).unwrap();
        let version = |app: &str| c.index.read().unwrap().get(app).map(|m| m.version.clone());
        let shop_v1 = version("shop").unwrap();

        std::thread::sleep(std::time::Duration::from_millis(1100)); // versions sort by second
        b.deploy("shop", &v2, "").unwrap();
        b.remove("chat").unwrap();
        c.refresh_apps(&["shop".to_string()]).unwrap();
        assert_ne!(version("shop").unwrap(), shop_v1, "shop was named: re-read");
        assert!(version("chat").is_some(), "chat wasn't named: untouched");
        c.refresh_apps(&["chat".to_string(), "never_deployed".to_string()]).unwrap();
        assert!(version("chat").is_none(), "removed");
        let _ = std::fs::remove_dir_all(&root);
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

        // Removed: once the node is told, it's gone.
        b.remove("hello").unwrap();
        c.refresh_apps(&["hello".to_string()]).unwrap();
        assert!(c.load("hello").unwrap().is_none());
        assert!(!c.exists("hello"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
