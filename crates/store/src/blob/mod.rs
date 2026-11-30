//! Blob storage: where deployed builds and their manifests live.
//!
//! A store is a flat set of keys like `apps/hello/current.json`, the shape of
//! an S3 bucket. Nothing above this module knows which one it talks to:
//!
//! - [`S3Store`] (`s3://<bucket>`): RustFS, MinIO, R2, AWS S3. The local
//!   setup is the RustFS container in `compose.yaml`.
//! - [`FsStore`] (a path or `file://`): a directory, for tests and offline use.
//!
//! Calls block. The node only uses the store off the request path: in a
//! background poller, and on cold starts through `spawn_blocking`.

mod fs;
mod s3;

use std::path::Path;
use std::sync::Arc;

pub use fs::FsStore;
pub use s3::S3Store;

pub trait BlobStore: Send + Sync {
    /// A small object (a manifest), or None if it doesn't exist.
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, String>;
    /// Writes or replaces an object. Readers see the old or the new bytes,
    /// never a partial write.
    fn put(&self, key: &str, data: &[u8]) -> Result<(), String>;
    /// Uploads a file (a build) as one object, also atomically.
    fn put_file(&self, key: &str, src: &Path) -> Result<(), String>;
    /// Downloads an object into `dest`. Ok(false) if it doesn't exist.
    fn fetch(&self, key: &str, dest: &Path) -> Result<bool, String>;
    fn exists(&self, key: &str) -> Result<bool, String>;
    /// Names directly under `prefix` (which ends in `/`): objects and
    /// "folders" alike, like an S3 listing with `delimiter=/`. Sorted.
    fn children(&self, prefix: &str) -> Result<Vec<String>, String>;
    fn delete(&self, key: &str) -> Result<(), String>;
    /// Deletes many objects; on S3, a thousand per request.
    fn delete_many(&self, keys: &[String]) -> Result<(), String> {
        keys.iter().try_for_each(|k| self.delete(k))
    }
    /// An object and its version tag (an ETag), or None if it doesn't exist.
    fn get_tagged(&self, key: &str) -> Result<Option<(Vec<u8>, String)>, String>;
    /// Writes `data` only if the object is still at version `expect` (None:
    /// only if it doesn't exist). Ok(Some(new tag)) if written, Ok(None) if
    /// someone else wrote or created it first. This is what lets nodes agree
    /// without talking to each other: the bucket picks one winner.
    fn put_if(&self, key: &str, data: &[u8], expect: Option<&str>) -> Result<Option<String>, String>;
    /// Before the first write: creates the bucket if it doesn't exist.
    fn prepare(&self) -> Result<(), String> {
        Ok(())
    }
    /// For logs: `file:///srv/bucket`.
    fn describe(&self) -> String;
}

/// Opens a store from `--bucket` / `RUNTIME_BUCKET`: `s3://<bucket>`, a
/// path, or `file://<path>`.
pub fn open(url: &str) -> Result<Arc<dyn BlobStore>, String> {
    if let Some(name) = url.strip_prefix("s3://") {
        return Ok(Arc::new(S3Store::from_env(name.trim_end_matches('/'))?));
    }
    if let Some(path) = url.strip_prefix("file://") {
        return Ok(Arc::new(FsStore::open(Path::new(path))?));
    }
    if let Some((scheme, _)) = url.split_once("://") {
        return Err(format!("bucket {url:?}: {scheme}:// is not supported (use s3://<bucket>, a path or file://)"));
    }
    Ok(Arc::new(FsStore::open(Path::new(url))?))
}

/// Rejects keys that could escape the store (`..`, absolute, empty parts).
pub(crate) fn check_key(key: &str) -> Result<(), String> {
    let ok = !key.is_empty()
        && !key.starts_with('/')
        && key.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
        && !key.contains('\\')
        && !key.contains('\0');
    if ok {
        Ok(())
    } else {
        Err(format!("bad key {key:?}"))
    }
}

#[cfg(test)]
mod tests {
    use super::check_key;

    #[test]
    fn keys() {
        assert!(check_key("apps/hello/current.json").is_ok());
        assert!(check_key("blobs/ab12.aot").is_ok());
        for bad in ["", "/etc/passwd", "apps/../x", "apps//x", "./x", "a\\b"] {
            assert!(check_key(bad).is_err(), "{bad}");
        }
    }
}
