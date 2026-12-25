//! Bundles of files that go with a build: an app's static files (a folder,
//! `assets = "public"` in `app.toml`, that nodes serve without waking the
//! app), and its native libraries (what its packages' build hooks made,
//! which the app loads at run time).
//!
//! A bundle is a plain tar of regular files, made the same way every time
//! (sorted, no owners, times or modes), so the same folder always gives the
//! same bundle and hash, and is uploaded once.

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

/// Most files in one bundle of static files.
pub const MAX_FILES: usize = 10_000;
/// Largest single static file.
pub const MAX_FILE: u64 = 25 << 20;
/// Largest bundle of static files, all files together.
pub const MAX_BUNDLE: u64 = 100 << 20;

/// What a kind of bundle may hold.
#[derive(Clone, Copy, Debug)]
pub struct Caps {
    /// What the bundle is, for messages: `static files`.
    pub what: &'static str,
    pub files: usize,
    /// Largest single file.
    pub file: u64,
    /// All files together.
    pub total: u64,
}

impl Caps {
    /// The most an upload of such a bundle can be: the files, plus the tar's
    /// own headers.
    pub fn max_tar(&self) -> u64 {
        self.total + (self.files as u64) * 1024 + (1 << 20)
    }
}

/// An app's static files.
pub const ASSETS: Caps = Caps { what: "static files", files: MAX_FILES, file: MAX_FILE, total: MAX_BUNDLE };

/// An app's native libraries: few files, some of them large.
pub const LIBS: Caps = Caps { what: "native libraries", files: 256, file: 256 << 20, total: 512 << 20 };

/// What [`pack`] put in a bundle.
#[derive(Debug, PartialEq, Eq)]
pub struct Packed {
    pub files: usize,
    /// The files' bytes, without the tar's own.
    pub bytes: u64,
}

/// A file path inside a bundle, `css/site.css`: relative, `/`-separated,
/// with no empty, `.` or `..` part, no `\` and no NUL. URLs map onto these,
/// so nothing that could reach outside the folder passes.
pub fn valid_path(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 1024
        && !p.contains(['\\', '\0'])
        && p.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Hidden files and folders (`.git`, `.DS_Store`) stay out of a bundle, all
/// but `.well-known`, which sites need for things like domain checks.
fn skipped(name: &str) -> bool {
    name.starts_with('.') && name != ".well-known"
}

/// The files under `dir`, as (path in the bundle, file), sorted by path.
fn list(dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let mut out = Vec::new();
    let mut stack = vec![(String::new(), dir.to_path_buf())];
    while let Some((prefix, d)) = stack.pop() {
        let entries = std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        for e in entries {
            let e = e.map_err(|e| format!("{}: {e}", d.display()))?;
            let name = e.file_name().into_string().map_err(|n| format!("{}: the name {n:?} isn't UTF-8", d.display()))?;
            if skipped(&name) {
                continue;
            }
            let path = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            let ft = e.file_type().map_err(|err| format!("{}: {err}", e.path().display()))?;
            if ft.is_symlink() {
                return Err(format!("{}: links aren't supported in assets; copy the file in", e.path().display()));
            } else if ft.is_dir() {
                stack.push((path, e.path()));
            } else if ft.is_file() {
                if !valid_path(&path) {
                    return Err(format!("{}: can't be served under that name", e.path().display()));
                }
                out.push((path, e.path()));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Packs the static files under `dir` into the bundle `out`.
pub fn pack(dir: &Path, out: &Path) -> Result<Packed, String> {
    pack_with(dir, out, &ASSETS)
}

/// Packs the files under `dir` into the bundle `out`, within `caps`.
pub fn pack_with(dir: &Path, out: &Path, caps: &Caps) -> Result<Packed, String> {
    pack_except(dir, out, caps, &[])
}

/// [`pack_with`], leaving out the files at the paths in `except` (a static
/// site's own `app.toml`, when the site is its whole folder).
pub fn pack_except(dir: &Path, out: &Path, caps: &Caps, except: &[&str]) -> Result<Packed, String> {
    if !dir.is_dir() {
        return Err(format!("{}: no such folder", dir.display()));
    }
    let mut files = list(dir)?;
    files.retain(|(path, _)| !except.contains(&path.as_str()));
    if files.len() > caps.files {
        return Err(format!("{}: {} files, at most {} {} can go in one bundle", dir.display(), files.len(), caps.files, caps.what));
    }
    if caps.what == ASSETS.what {
        crate::rules::check(dir)?;
    }
    let f = File::create(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut tar = tar::Builder::new(BufWriter::new(f));
    let mut bytes = 0u64;
    for (path, file) in &files {
        let src = File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let size = src.metadata().map_err(|e| format!("{}: {e}", file.display()))?.len();
        if size > caps.file {
            return Err(format!("{}: {} MB, {} can be at most {} MB each", file.display(), size >> 20, caps.what, caps.file >> 20));
        }
        bytes += size;
        if bytes > caps.total {
            return Err(format!("{}: more than {} MB of {}", dir.display(), caps.total >> 20, caps.what));
        }
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Regular);
        h.set_size(size);
        h.set_mode(0o644);
        h.set_mtime(0);
        h.set_uid(0);
        h.set_gid(0);
        tar.append_data(&mut h, path, src.take(size)).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    let mut w = tar.into_inner().map_err(|e| format!("{}: {e}", out.display()))?;
    w.flush().map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(Packed { files: files.len(), bytes })
}

/// Unpacks a bundle of static files into `dest` (see [`unpack_with`]).
pub fn unpack(bundle: &Path, dest: &Path) -> Result<Packed, String> {
    unpack_with(bundle, dest, &ASSETS)
}

/// Unpacks a bundle into `dest`, which must not exist yet. Takes only
/// regular files with [`valid_path`] names, within `caps`; anything else
/// fails the whole bundle.
pub fn unpack_with(bundle: &Path, dest: &Path, caps: &Caps) -> Result<Packed, String> {
    let f = File::open(bundle).map_err(|e| format!("{}: {e}", bundle.display()))?;
    std::fs::create_dir(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut tar = tar::Archive::new(f);
    let (mut files, mut bytes) = (0usize, 0u64);
    for entry in tar.entries().map_err(|e| format!("{}: {e}", bundle.display()))? {
        let mut entry = entry.map_err(|e| format!("{}: {e}", bundle.display()))?;
        let path = entry.path().map_err(|e| format!("{}: {e}", bundle.display()))?.to_string_lossy().into_owned();
        if entry.header().entry_type() != tar::EntryType::Regular || !valid_path(&path) {
            return Err(format!("{}: {path:?} isn't a plain file with a safe name", bundle.display()));
        }
        let size = entry.size();
        files += 1;
        bytes += size;
        if files > caps.files || size > caps.file || bytes > caps.total {
            return Err(format!("{}: over the limits for {}", bundle.display(), caps.what));
        }
        let to = dest.join(&path);
        // valid_path already rules this out; checked again where it counts.
        if !to.components().skip(dest.components().count()).all(|c| matches!(c, Component::Normal(_))) {
            return Err(format!("{}: {path:?} is outside the folder", bundle.display()));
        }
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut out = File::create(&to).map_err(|e| format!("{}: {e}", to.display()))?;
        let copied = std::io::copy(&mut (&mut entry).take(size), &mut out).map_err(|e| format!("{}: {e}", to.display()))?;
        if copied != size {
            return Err(format!("{}: {path:?} is cut short", bundle.display()));
        }
    }
    Ok(Packed { files, bytes })
}

/// Smaller files aren't compressed: they fit in a packet or two anyway.
const COMPRESS_FROM: u64 = 1024;

/// Whether a file with this content type gets smaller: images, video and
/// archives are compressed already.
pub fn compressible(content_type: &str) -> bool {
    content_type.starts_with("text/")
        || matches!(
            content_type,
            "application/json" | "application/manifest+json" | "application/xml" | "application/yaml" | "application/wasm"
                | "image/svg+xml" | "font/ttf" | "font/otf"
        )
}

/// What [`compress`] did.
#[derive(Debug, PartialEq, Eq)]
pub struct Compressed {
    pub files: usize,
    /// Their bytes before and after.
    pub from: u64,
    pub to: u64,
}

/// Makes a gzip copy of each file in `dir` that gets at least a tenth
/// smaller, at the same path in `dest`, which must not exist yet.
pub fn compress(dir: &Path, dest: &Path) -> Result<Compressed, String> {
    std::fs::create_dir(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut done = Compressed { files: 0, from: 0, to: 0 };
    for (path, file) in list(dir)? {
        let fail = |e: std::io::Error| format!("{}: {e}", file.display());
        let from = file.metadata().map_err(fail)?.len();
        if from < COMPRESS_FROM || !compressible(content_type(&path)) || crate::rules::is_rules_file(&path) {
            continue;
        }
        let to = dest.join(&path);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut src = File::open(&file).map_err(fail)?;
        let out = File::create(&to).map_err(|e| format!("{}: {e}", to.display()))?;
        let mut gz = flate2::write::GzEncoder::new(BufWriter::new(out), flate2::Compression::new(6));
        std::io::copy(&mut src, &mut gz).map_err(fail)?;
        gz.finish().and_then(|mut w| w.flush()).map_err(|e| format!("{}: {e}", to.display()))?;
        let size = to.metadata().map_err(|e| format!("{}: {e}", to.display()))?.len();
        if size > from / 10 * 9 {
            std::fs::remove_file(&to).map_err(|e| format!("{}: {e}", to.display()))?;
            continue;
        }
        done = Compressed { files: done.files + 1, from: done.from + from, to: done.to + size };
    }
    Ok(done)
}

/// The `content-type` for a file, by its extension.
pub fn content_type(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "webmanifest" => "application/manifest+json",
        "txt" | "md" => "text/plain; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "xml" => "application/xml",
        "yaml" | "yml" => "application/yaml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "pdf" => "application/pdf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("assets-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(root: &Path, path: &str, body: &str) {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    #[test]
    fn packs_the_same_folder_the_same_way() {
        let root = dir("pack");
        let site = root.join("public");
        write(&site, "index.html", "<h1>hi</h1>");
        write(&site, "css/site.css", "body{}");
        write(&site, ".well-known/security.txt", "Contact: x");
        write(&site, ".DS_Store", "junk");
        write(&site, ".git/HEAD", "ref");

        let (a, b) = (root.join("a.tar"), root.join("b.tar"));
        assert_eq!(pack(&site, &a).unwrap(), Packed { files: 3, bytes: 27 });
        // Newer times on disk: still the same bundle.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        File::options().append(true).open(site.join("index.html")).unwrap().set_modified(later).unwrap();
        pack(&site, &b).unwrap();
        assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());

        let out = root.join("out");
        assert_eq!(unpack(&a, &out).unwrap(), Packed { files: 3, bytes: 27 });
        assert_eq!(std::fs::read_to_string(out.join("css/site.css")).unwrap(), "body{}");
        assert!(out.join(".well-known/security.txt").is_file());
        assert!(!out.join(".DS_Store").exists() && !out.join(".git").exists());
        assert!(unpack(&a, &out).is_err(), "the folder exists already");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn compresses_what_gets_smaller() {
        let root = dir("gz");
        let site = root.join("public");
        let long = "body { color: red }\n".repeat(200);
        write(&site, "css/site.css", &long);
        write(&site, "small.css", "body{}");
        write(&site, "photo.png", &long);
        write(&site, "_headers", &long);
        // Text by its name, but it doesn't get smaller.
        let mut noise = vec![0u8; 4096];
        getrandom::fill(&mut noise).unwrap();
        std::fs::write(site.join("noise.txt"), noise).unwrap();

        let out = root.join("gz");
        let done = compress(&site, &out).unwrap();
        assert_eq!((done.files, done.from), (1, long.len() as u64));
        let mut text = String::new();
        flate2::read::GzDecoder::new(File::open(out.join("css/site.css")).unwrap()).read_to_string(&mut text).unwrap();
        assert_eq!(text, long);
        for not in ["small.css", "photo.png", "_headers", "noise.txt"] {
            assert!(!out.join(not).exists(), "{not}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refuses_what_could_escape() {
        let root = dir("escape");
        for bad in ["", "/etc/passwd", "a/../b", "a//b", "./a", "a\\b", "..", "a\0b"] {
            assert!(!valid_path(bad), "{bad:?}");
        }
        assert!(valid_path("index.html") && valid_path(".well-known/x") && valid_path("a/b/c.js"));

        // A tar with "../x" in it: refused, and nothing is written outside.
        let bundle = root.join("bad.tar");
        let mut tar = tar::Builder::new(File::create(&bundle).unwrap());
        let mut h = tar::Header::new_gnu();
        h.set_size(1);
        h.set_entry_type(tar::EntryType::Regular);
        let name = b"../evil";
        h.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name);
        h.set_cksum();
        tar.append(&h, &b"x"[..]).unwrap();
        tar.finish().unwrap();
        drop(tar);
        assert!(unpack(&bundle, &root.join("out")).is_err());
        assert!(!root.join("evil").exists());

        #[cfg(unix)]
        {
            let site = root.join("site");
            std::fs::create_dir_all(&site).unwrap();
            std::os::unix::fs::symlink("/etc/passwd", site.join("passwd")).unwrap();
            assert!(pack(&site, &root.join("s.tar")).unwrap_err().contains("links"));
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn content_types() {
        assert_eq!(content_type("index.html"), "text/html; charset=utf-8");
        assert_eq!(content_type("a/B.SVG"), "image/svg+xml");
        assert_eq!(content_type("favicon.ico"), "image/x-icon");
        assert_eq!(content_type("LICENSE"), "application/octet-stream");
    }
}
