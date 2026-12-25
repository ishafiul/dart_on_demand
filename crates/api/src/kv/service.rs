use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::Deserialize;
use store::blob::BlobStore;
use store::bucket::Bucket;
use store::kv::{self, View};

use super::cache::{Cache, Summary};
use super::model::{KeysQuery, KvEntry, KvEntryPage, KvKey, KvKeyPage, KvLive, KvObjects, KvOverview, KvStore, KvValue};
use crate::error::{blocking, ApiError, ApiResult};

/// Writes allowed per app per month when no node has said otherwise (the
/// nodes' default, `RUNTIME_KV_WRITE_LIMIT`).
pub const DEFAULT_WRITE_LIMIT: u64 = 30_000;

/// Most bytes of keys and values in one page of entries, about.
const PAGE_BYTES: usize = 2 << 20;
/// Most of a value shown as text.
const SHOW_TEXT: usize = 64 << 10;
/// Most of a binary value shown, in bytes.
const SHOW_HEX: usize = 256;

#[derive(Clone)]
pub struct KvService {
    bucket: Arc<Bucket>,
    /// Stores read lately: one that didn't change isn't downloaded again.
    cache: Arc<Mutex<Cache>>,
}

/// A store as read: who serves it, and its contents.
pub(crate) struct Read {
    pub node: Option<String>,
    pub view: Arc<View>,
}

#[derive(Deserialize, Default)]
struct SettingsFile {
    #[serde(default)]
    kv: Vec<Binding>,
    #[serde(default)]
    durable_objects: Vec<Binding>,
}

#[derive(Deserialize)]
struct Binding {
    binding: String,
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// The UTC month of `ms` (`2026-11`), and the day the next one starts
/// (`2026-12-01`).
pub(crate) fn this_month(ms: u64) -> (String, String) {
    let (y, m) = year_month(ms);
    let next = if m == 12 { format!("{}-01-01", y + 1) } else { format!("{y}-{:02}-01", m + 1) };
    (format!("{y}-{m:02}"), next)
}

/// The UTC year and month of `ms`.
fn year_month(ms: u64) -> (i64, u32) {
    let z = (ms / 86_400_000) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m)
}

/// An expiry that hasn't passed.
pub(crate) fn live(at: u64, now: u64) -> bool {
    at == 0 || at > now
}

impl KvService {
    pub fn new(bucket: Arc<Bucket>) -> KvService {
        KvService { bucket, cache: Default::default() }
    }

    fn store(&self) -> Arc<dyn BlobStore> {
        self.bucket.store.clone()
    }

    /// The live version's `[[kv]]` and `[[durable_objects]]` bindings.
    async fn declared(&self, app: &str) -> ApiResult<(Vec<String>, Vec<String>)> {
        let (b, a) = (self.bucket.clone(), app.to_string());
        let current = blocking(move || b.current(&a)).await?;
        let f = current.and_then(|m| toml::from_str::<SettingsFile>(&m.settings).ok()).unwrap_or_default();
        let names = |v: Vec<Binding>| v.into_iter().map(|b| b.binding).collect();
        Ok((names(f.kv), names(f.durable_objects)))
    }

    /// A store's contents; None if it was never written.
    async fn read(&self, app: &str, binding: &str) -> ApiResult<Option<Read>> {
        if !store::settings::valid_binding(binding) {
            return Err(ApiError::NotFound(format!("no store {binding:?}")));
        }
        self.read_cell(app, binding).await
    }

    /// Any cell's contents, by its name in the bucket.
    pub(crate) async fn read_cell(&self, app: &str, binding: &str) -> ApiResult<Option<Read>> {
        let (st, cache, key) = (self.store(), self.cache.clone(), (app.to_string(), binding.to_string()));
        blocking(move || {
            // A segment can vanish between finding and reading it (the node
            // compacted): look again.
            for _ in 0..3 {
                let Some(found) = kv::find(&*st, &key.0, &key.1)? else { return Ok(None) };
                let node = Some(found.owner.node.clone()).filter(|n| !n.is_empty());
                if let Some(view) = cache.lock().unwrap().view(&key, &found.keys) {
                    return Ok(Some(Read { node, view }));
                }
                match kv::read(&*st, &found) {
                    Ok(view) => {
                        let view = Arc::new(view);
                        cache.lock().unwrap().keep(key.clone(), found.keys, view.clone());
                        return Ok(Some(Read { node, view }));
                    }
                    Err(e) if e.contains("vanished") => continue,
                    Err(e) => return Err(e),
                }
            }
            Err("the store kept changing while it was read; try again".into())
        })
        .await
    }

    /// What the overview shows of a store, and its node. Its contents are only
    /// read when it changed since the last time.
    async fn summary(&self, app: &str, binding: &str, month: &str, now: u64) -> ApiResult<Option<(Summary, Option<String>)>> {
        let cell = (app.to_string(), binding.to_string());
        let (st, c) = (self.store(), cell.clone());
        let Some(found) = blocking(move || kv::find(&*st, &c.0, &c.1)).await? else { return Ok(None) };
        if let Some(s) = self.cache.lock().unwrap().summary(&cell, &found.keys, month, now) {
            return Ok(Some((s, Some(found.owner.node).filter(|n| !n.is_empty()))));
        }
        let Some(r) = self.read(app, binding).await? else { return Ok(None) };
        let mut s =
            Summary { keys: 0, bytes: 0, writes: r.view.counts.get(month).copied().unwrap_or(0), month: month.into(), until: None };
        for (k, (at, v)) in r.view.data.iter().filter(|(_, (at, _))| live(*at, now)) {
            s.keys += 1;
            s.bytes += (k.len() + v.len()) as u64;
            if *at != 0 {
                s.until = Some(s.until.map_or(*at, |t| t.min(*at)));
            }
        }
        self.cache.lock().unwrap().keep_summary(cell, found.keys, s.clone());
        Ok(Some((s, r.node)))
    }

    /// Lets go of stores nobody looked at for a while.
    pub fn drop_unused(&self) {
        self.cache.lock().unwrap().drop_unused();
    }

    /// `reported`: the writes nodes counted this month (they include
    /// durable objects, which aren't read here).
    /// `sockets`: open WebSockets the nodes reported (the app's own, and its
    /// objects' per binding).
    pub async fn overview(
        &self,
        app: &str,
        write_limit: Option<Option<u64>>,
        reported: Option<u64>,
        sockets: (u64, std::collections::BTreeMap<String, u64>),
    ) -> ApiResult<KvOverview> {
        let now = now_ms();
        let (month, resets_on) = this_month(now);

        let (declared, declared_objects) = self.declared(app).await?;
        let (st, a) = (self.store(), app.to_string());
        let cells = blocking(move || kv::bindings(&*st, &a)).await?;
        // Pending alarms: one wake entry each, named with the due time.
        let (st, a) = (self.store(), app.to_string());
        let wakes: Vec<(String, u64)> = blocking(move || {
            Ok(st.children(kv::ALARMS)?.iter().filter_map(|n| kv::parse_wake(n)).filter(|w| w.0 == a && !kv::reserved(&w.1)).map(|w| (w.1, w.3)).collect())
        })
        .await?;

        // Object cells are `<BINDING>.<id>`; stores have no dot.
        let mut per_namespace: std::collections::BTreeMap<String, u64> =
            declared_objects.iter().map(|b| (b.clone(), 0)).collect();
        let mut names = Vec::new();
        for c in cells {
            match c.split_once('.') {
                Some((b, _)) if kv::reserved(b) => {} // `[[cron]]` jobs and `[[queue]]`s, not the app's own objects
                Some((ns, _)) => *per_namespace.entry(ns.to_string()).or_default() += 1,
                None => names.push(c),
            }
        }
        for (b, _) in &wakes {
            per_namespace.entry(b.clone()).or_default();
        }
        for b in sockets.1.keys() {
            per_namespace.entry(b.clone()).or_default();
        }
        let objects: Vec<KvObjects> = per_namespace
            .into_iter()
            .map(|(binding, objects)| {
                let due: Vec<u64> = wakes.iter().filter(|w| w.0 == binding).map(|w| w.1).collect();
                KvObjects {
                    declared: declared_objects.contains(&binding),
                    websockets: sockets.1.get(&binding).copied().unwrap_or(0),
                    alarms: due.len() as u64,
                    next_alarm: due.iter().min().copied(),
                    binding,
                    objects,
                }
            })
            .collect();
        let now_live = KvLive {
            websockets: sockets.0,
            object_websockets: sockets.1.values().sum(),
            alarms: wakes.len() as u64,
            next_alarm: wakes.iter().map(|w| w.1).min(),
        };
        names.extend(declared.iter().cloned());
        names.sort();
        names.dedup();

        let mut stores = Vec::new();
        for b in names {
            if !store::settings::valid_binding(&b) {
                return Err(ApiError::NotFound(format!("no store {b:?}")));
            }
            let (keys, bytes, writes, node) = match self.summary(app, &b, &month, now).await? {
                Some((s, node)) => (s.keys, s.bytes, s.writes, node),
                None => (0, 0, 0, None),
            };
            stores.push(KvStore { declared: declared.contains(&b), binding: b, keys, bytes, writes, node });
        }
        let in_stores: u64 = stores.iter().map(|s| s.writes).sum();
        Ok(KvOverview {
            writes: in_stores.max(reported.unwrap_or(0)),
            objects,
            live: now_live,
            write_limit: write_limit.unwrap_or(Some(DEFAULT_WRITE_LIMIT)),
            month,
            resets_on,
            stores,
        })
    }

    pub async fn keys(&self, app: &str, binding: &str, q: KeysQuery) -> ApiResult<KvKeyPage> {
        let Some(r) = self.read(app, binding).await? else { return Ok(KvKeyPage { keys: vec![], cursor: None }) };
        let now = now_ms();
        let prefix = q.prefix.unwrap_or_default();
        let limit = q.limit.unwrap_or(100).clamp(1, 1000);
        let start = q.cursor.unwrap_or_default();
        let mut keys = Vec::new();
        for (k, (at, v)) in r.view.data.range(prefix.as_bytes().to_vec()..) {
            if !k.starts_with(prefix.as_bytes()) {
                break;
            }
            if !start.is_empty() && k.as_slice() <= start.as_bytes() || !live(*at, now) {
                continue;
            }
            if keys.len() == limit {
                let cursor = keys.last().map(|k: &KvKey| k.name.clone());
                return Ok(KvKeyPage { keys, cursor });
            }
            keys.push(KvKey {
                name: String::from_utf8_lossy(k).into_owned(),
                size: v.len() as u64,
                expires_at: (*at != 0).then_some(*at),
            });
        }
        Ok(KvKeyPage { keys, cursor: None })
    }

    /// Like [`KvService::keys`], with the whole values. A page also ends once
    /// it has [`PAGE_BYTES`].
    pub async fn entries(&self, app: &str, binding: &str, q: KeysQuery) -> ApiResult<KvEntryPage> {
        let mut page = KvEntryPage { entries: vec![], cursor: None };
        let Some(r) = self.read(app, binding).await? else { return Ok(page) };
        let (now, prefix) = (now_ms(), q.prefix.unwrap_or_default());
        let (limit, start) = (q.limit.unwrap_or(100).clamp(1, 1000), q.cursor.unwrap_or_default());
        let mut size = 0;
        for (k, (at, v)) in r.view.data.range(prefix.as_bytes().to_vec()..).take_while(|(k, _)| k.starts_with(prefix.as_bytes())) {
            if !start.is_empty() && k.as_slice() <= start.as_bytes() || !live(*at, now) {
                continue;
            }
            if page.entries.len() == limit || size >= PAGE_BYTES {
                page.cursor = page.entries.last().map(|e| e.key.clone());
                break;
            }
            size += k.len() + v.len();
            let text = String::from_utf8(v.clone()).ok();
            page.entries.push(KvEntry {
                key: String::from_utf8_lossy(k).into_owned(),
                base64: text.is_none().then(|| STANDARD.encode(v)),
                value: text,
                expires_at: (*at != 0).then_some(*at),
                ttl: None,
            });
        }
        Ok(page)
    }

    /// The node that has the store now. An error if the app has no such
    /// store: a mistyped name would make one.
    pub(crate) async fn owner(&self, app: &str, binding: &str) -> ApiResult<Option<String>> {
        let none = || ApiError::NotFound(format!("the app has no store {binding:?}"));
        if !store::settings::valid_binding(binding) {
            return Err(none());
        }
        let (st, a, b) = (self.store(), app.to_string(), binding.to_string());
        match blocking(move || kv::owner(&*st, &a, &b)).await? {
            Some(o) => Ok(Some(o.node).filter(|n| !n.is_empty())),
            None if self.declared(app).await?.0.iter().any(|b| b == binding) => Ok(None),
            None => Err(none()),
        }
    }

    pub async fn value(&self, app: &str, binding: &str, key: &str) -> ApiResult<KvValue> {
        let missing = || ApiError::NotFound(format!("no key {key:?} in {binding}"));
        let r = self.read(app, binding).await?.ok_or_else(missing)?;
        let (at, v) = r.view.data.get(key.as_bytes()).filter(|(at, _)| live(*at, now_ms())).ok_or_else(missing)?;
        let (text, hex, truncated) = match std::str::from_utf8(v) {
            Ok(t) => {
                let mut end = t.len().min(SHOW_TEXT);
                while !t.is_char_boundary(end) {
                    end -= 1;
                }
                (Some(t[..end].to_string()), None, end < t.len())
            }
            Err(_) => {
                let shown = &v[..v.len().min(SHOW_HEX)];
                (None, Some(shown.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")), shown.len() < v.len())
            }
        };
        Ok(KvValue { key: key.to_string(), size: v.len() as u64, expires_at: (*at != 0).then_some(*at), text, hex, truncated })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use store::blob::FsStore;
    use store::kv::{encode_ops, Epoch, LogName, Op, Owner, Segment};

    /// A bucket with one store written the way a node writes it.
    fn bucket(dir: &std::path::Path) -> Arc<Bucket> {
        let st: Arc<dyn BlobStore> = Arc::new(FsStore::open(dir).unwrap());
        let prefix = kv::cell_prefix("shop", "CACHE");
        let owner = Owner { node: "n1".into(), epoch: 1, history: vec![Epoch { epoch: 1, from: 1 }] };
        st.put(&format!("{prefix}owner.json"), &serde_json::to_vec(&owner).unwrap()).unwrap();
        let (y, m) = year_month(now_ms());
        let log = |first, last, ops: Vec<Op>| {
            let mut enc = Vec::new();
            encode_ops(&ops, &mut enc);
            st.put(&LogName { first, last, epoch: 1 }.key(&prefix), &Segment::encode(false, 1, first, last, &enc)).unwrap();
        };
        log(1, 1, vec![
            Op::Put(b"user:1".to_vec(), 0, b"Ada".to_vec()),
            Op::Put(b"user:2".to_vec(), 0, vec![0xff, 0x00]),
            Op::Put(b"old".to_vec(), 1, b"expired".to_vec()),
            Op::Count(format!("{y}-{m:02}"), 3),
        ]);
        log(2, 2, vec![Op::Delete(b"user:3".to_vec()), Op::Put(b"user:3".to_vec(), 0, b"Bo".to_vec()), Op::Count(format!("{y}-{m:02}"), 5)]);
        Arc::new(Bucket::new(st))
    }

    #[tokio::test]
    async fn shows_usage_keys_and_values() {
        let dir = tempfile::tempdir().unwrap();
        let kv = KvService::new(bucket(dir.path()));

        let o = kv.overview("shop", Some(Some(30_000)), None, Default::default()).await.unwrap();
        assert_eq!((o.writes, o.write_limit), (5, Some(30_000)));
        assert_eq!(o.stores.len(), 1);
        let s = &o.stores[0];
        assert_eq!((s.binding.as_str(), s.keys, s.writes, s.node.as_deref(), s.declared), ("CACHE", 3, 5, Some("n1"), false));
        // Nothing changed: the same again, without its contents.
        let again = kv.overview("shop", Some(Some(30_000)), None, Default::default()).await.unwrap();
        assert_eq!((again.stores[0].keys, again.stores[0].bytes, again.stores[0].writes), (s.keys, s.bytes, s.writes));
        // No node reported yet: the default.
        assert_eq!(kv.overview("shop", None, None, Default::default()).await.unwrap().write_limit, Some(DEFAULT_WRITE_LIMIT));

        let page = kv.keys("shop", "CACHE", KeysQuery { prefix: Some("user:".into()), cursor: None, limit: Some(2) }).await.unwrap();
        assert_eq!(page.keys.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), ["user:1", "user:2"]);
        let next = KeysQuery { prefix: Some("user:".into()), cursor: page.cursor, limit: Some(2) };
        let page = kv.keys("shop", "CACHE", next).await.unwrap();
        assert_eq!((page.keys.len(), page.cursor), (1, None));

        let v = kv.value("shop", "CACHE", "user:1").await.unwrap();
        assert_eq!((v.text.as_deref(), v.hex, v.size), (Some("Ada"), None, 3));
        let v = kv.value("shop", "CACHE", "user:2").await.unwrap();
        assert_eq!((v.text, v.hex.as_deref()), (None, Some("ff 00")));
        assert!(kv.value("shop", "CACHE", "old").await.is_err()); // expired
        assert!(kv.value("shop", "CACHE", "nope").await.is_err());
        // An app without stores.
        assert!(kv.overview("blog", None, None, Default::default()).await.unwrap().stores.is_empty());
    }

    #[test]
    fn months() {
        assert_eq!(year_month(1_796_083_199_000), (2026, 11));
        assert_eq!(year_month(1_796_083_200_000), (2026, 12));
        assert_eq!(year_month(951_782_400_000), (2000, 2));
        assert_eq!(this_month(1_796_083_200_000), ("2026-12".into(), "2027-01-01".into()));
        assert_eq!(this_month(1_796_083_199_000), ("2026-11".into(), "2026-12-01".into()));
    }
}
