//! A bucket that is a directory: key `a/b.json` is the file `<root>/a/b.json`.
//!
//! Writes go to a temporary file in the same directory and are renamed into
//! place, so a reader never sees half an object.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

use super::{check_key, BlobStore};

pub struct FsStore {
    root: PathBuf,
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Conditional writes check and write while holding a lock on this file, so
/// they are atomic between processes too: several nodes on one machine can
/// share a directory, as several machines share a real bucket.
const CAS_LOCK: &str = ".cas-lock";

fn tag(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

impl FsStore {
    /// Creates the directory if needed.
    pub fn open(root: &Path) -> Result<FsStore, String> {
        std::fs::create_dir_all(root).map_err(|e| format!("bucket {}: {e}", root.display()))?;
        let root = std::fs::canonicalize(root).map_err(|e| format!("bucket {}: {e}", root.display()))?;
        Ok(FsStore { root })
    }

    fn path(&self, key: &str) -> Result<PathBuf, String> {
        check_key(key)?;
        Ok(self.root.join(key))
    }

    /// Writes through `write` into a temp file next to `dest`, then renames.
    fn atomic(&self, dest: &Path, write: impl FnOnce(&Path) -> std::io::Result<()>) -> Result<(), String> {
        let dir = dest.parent().unwrap();
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let tmp = dir.join(format!(
            ".tmp-{}-{}",
            std::process::id(),
            TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let r = write(&tmp).and_then(|_| std::fs::rename(&tmp, dest));
        if let Err(e) = r {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("{}: {e}", dest.display()));
        }
        Ok(())
    }
}

impl BlobStore for FsStore {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, String> {
        let p = self.path(key)?;
        match std::fs::read(&p) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{}: {e}", p.display())),
        }
    }

    fn put(&self, key: &str, data: &[u8]) -> Result<(), String> {
        let p = self.path(key)?;
        self.atomic(&p, |tmp| std::fs::write(tmp, data))
    }

    fn put_file(&self, key: &str, src: &Path) -> Result<(), String> {
        let p = self.path(key)?;
        self.atomic(&p, |tmp| std::fs::copy(src, tmp).map(|_| ()))
    }

    fn fetch(&self, key: &str, dest: &Path) -> Result<bool, String> {
        let p = self.path(key)?;
        match std::fs::copy(&p, dest) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(format!("{} -> {}: {e}", p.display(), dest.display())),
        }
    }

    fn exists(&self, key: &str) -> Result<bool, String> {
        Ok(self.path(key)?.is_file())
    }

    fn children(&self, prefix: &str) -> Result<Vec<String>, String> {
        // "" lists the top of the bucket.
        let dir = if prefix.is_empty() { self.root.clone() } else { self.path(prefix.trim_end_matches('/'))? };
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            // An object, not a "folder": like S3, nothing under it.
            Err(_) if dir.is_file() => return Ok(Vec::new()),
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| !n.starts_with('.'))
            .collect();
        names.sort();
        Ok(names)
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        let p = self.path(key)?;
        if p.is_dir() {
            // A "folder": no object to delete, like S3. Tidy it if empty.
            let _ = std::fs::remove_dir(&p);
            return Ok(());
        }
        match std::fs::remove_file(&p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("{}: {e}", p.display())),
        }
    }

    fn get_tagged(&self, key: &str) -> Result<Option<(Vec<u8>, String)>, String> {
        Ok(self.get(key)?.map(|b| {
            let t = tag(&b);
            (b, t)
        }))
    }

    fn put_if(&self, key: &str, data: &[u8], expect: Option<&str>) -> Result<Option<String>, String> {
        let lock = self.root.join(CAS_LOCK);
        let err = |e: std::io::Error| format!("{}: {e}", lock.display());
        let held = std::fs::File::options().create(true).append(true).open(&lock).map_err(err)?;
        held.lock().map_err(err)?; // until it's dropped
        let now = self.get(key)?.map(|b| tag(&b));
        if now.as_deref() != expect {
            return Ok(None);
        }
        self.put(key, data)?;
        Ok(Some(tag(data)))
    }

    fn describe(&self) -> String {
        format!("file://{}", self.root.display())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_get_list_delete() {
        let root = std::env::temp_dir().join(format!("fsstore-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let s = FsStore::open(&root).unwrap();
        assert_eq!(s.get("apps/a/current.json").unwrap(), None);
        s.put("apps/a/current.json", b"1").unwrap();
        s.put("apps/a/current.json", b"2").unwrap();
        s.put("apps/b/current.json", b"x").unwrap();
        assert_eq!(s.get("apps/a/current.json").unwrap().as_deref(), Some(&b"2"[..]));
        assert_eq!(s.children("apps/").unwrap(), vec!["a", "b"]);
        assert_eq!(s.children("nothing/").unwrap(), Vec::<String>::new());
        s.delete("apps/a/current.json").unwrap();
        assert!(!s.exists("apps/a/current.json").unwrap());
        assert!(s.get("../escape").is_err());
        // Conditional writes: one winner.
        let t = s.put_if("lock.json", b"a", None).unwrap().unwrap();
        assert_eq!(s.put_if("lock.json", b"b", None).unwrap(), None);
        assert_eq!(s.put_if("lock.json", b"b", Some("stale")).unwrap(), None);
        let t2 = s.put_if("lock.json", b"b", Some(&t)).unwrap().unwrap();
        assert_eq!(s.get_tagged("lock.json").unwrap(), Some((b"b".to_vec(), t2)));
        assert_eq!(s.children("").unwrap(), ["apps", "lock.json"], "the lock file isn't an object");
        // However many try at once.
        let won = std::thread::scope(|t| {
            let all: Vec<_> = (0..16u8).map(|i| t.spawn({ let s = &s; move || s.put_if("race.json", &[i], None).unwrap().is_some() })).collect();
            all.into_iter().map(|h| h.join().unwrap()).filter(|won| *won).count()
        });
        assert_eq!(won, 1);
        std::fs::remove_dir_all(root).unwrap();
    }
}
