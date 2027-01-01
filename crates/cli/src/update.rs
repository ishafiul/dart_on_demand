//! `dod update`: replaces this program with the newest release, and the line
//! that says when that's due.

use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use sha2::Digest;
use store::VERSION;
use ureq::Agent;

const RELEASES: &str = "https://github.com/ishafiul/dart_on_demand/releases";
/// A release is some MB; more isn't one.
const MOST_BYTES: u64 = 200 << 20;

static SERVER: OnceLock<String> = OnceLock::new();

/// Remembers which version the service says it is.
pub fn server_is(headers: &ureq::http::HeaderMap) {
    if let Some(v) = headers.get(store::VERSION_HEADER).and_then(|v| v.to_str().ok()) {
        let _ = SERVER.set(v.to_string());
    }
}

/// Says that the server is newer than this program, to a person at a
/// terminal only: a script's output and an assistant's stay as they are.
pub fn notice() {
    let Some(server) = SERVER.get().filter(|v| store::newer(v, VERSION)) else { return };
    let person = std::io::stdout().is_terminal() && std::io::stderr().is_terminal();
    if person && std::env::var_os("CI").is_none_or(|v| v.is_empty()) {
        eprintln!("\nThe server is {server}, and this dod {VERSION}. To update it: dod update");
    }
}

pub fn run() -> Result<(), String> {
    let me = std::env::current_exe().and_then(std::fs::canonicalize).map_err(|e| format!("can't find dod itself: {e}"))?;
    if me.starts_with("/opt/dod") {
        return Err(format!("{} belongs to the server on this machine, and is updated with it: in the console under Fleet, or with the installer", me.display()));
    }
    if store::release(VERSION).is_none() {
        return Err(format!("this dod is a development build ({VERSION}): build it again from its source (cargo install --path crates/cli), or install a release over it"));
    }
    match replace(RELEASES, VERSION, &store::bucket::host_target(), &me)? {
        Some(v) => println!("dod is {v} now (was {VERSION}). An assistant that uses dod has it after a restart."),
        None => println!("dod {VERSION} is the newest release"),
    }
    Ok(())
}

/// Puts the newest of `releases` in the place of `me`, which is `current`.
/// None if there's no newer one. `me` stays as it is until the new one is
/// there, checked and known to run.
fn replace(releases: &str, current: &str, platform: &str, me: &Path) -> Result<Option<String>, String> {
    let agent: Agent = Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(600))).build().into();
    let newest = newest(&agent, releases)?;
    if !store::newer(&newest, current) {
        return Ok(None);
    }
    // Before the download: whether this user may change it at all.
    let mut new = New::beside(me)?;
    let file = format!("dod-cli-{platform}.tar.gz");
    println!("downloading dod {newest} for {platform}");
    let sums = download(&agent, &format!("{releases}/download/{newest}/SHA256SUMS"))?;
    let want = sum_of(&String::from_utf8_lossy(&sums), &file).ok_or_else(|| format!("release {newest} has no dod for {platform}"))?;
    let packed = download(&agent, &format!("{releases}/download/{newest}/{file}"))?;
    let got: String = sha2::Sha256::digest(&packed).iter().map(|b| format!("{b:02x}")).collect();
    if got != want {
        return Err(format!("{file} isn't what the release says it is (its SHA-256 differs), so nothing was changed. Try again"));
    }
    new.write(&program(&packed)?)?;
    let says = std::process::Command::new(&new.path).arg("--version").output().map_err(|e| format!("the new dod doesn't run here ({e}), so nothing was changed"))?;
    if !says.status.success() || !String::from_utf8_lossy(&says.stdout).contains(&newest) {
        return Err("the new dod doesn't run here, so nothing was changed".into());
    }
    std::fs::rename(&new.path, me).map_err(|e| format!("{}: {e}", me.display()))?;
    Ok(Some(newest))
}

/// The newest release's version: where `<releases>/latest` leads.
fn newest(agent: &Agent, releases: &str) -> Result<String, String> {
    let r = agent.get(format!("{releases}/latest")).config().max_redirects(0).max_redirects_will_error(false).build().call();
    let r = r.map_err(|e| format!("can't reach {releases}: {e}"))?;
    let to = r.headers().get("location").and_then(|l| l.to_str().ok()).unwrap_or_default();
    let tag = to.rsplit('/').next().unwrap_or_default();
    match store::release(tag) {
        Some(_) => Ok(tag.to_string()),
        None => Err(format!("{releases} doesn't say which release is the newest (status {}): try again later", r.status().as_u16())),
    }
}

fn download(agent: &Agent, url: &str) -> Result<Vec<u8>, String> {
    let mut r = agent.get(url).call().map_err(|e| format!("can't download {url}: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("can't download {url}: status {}", r.status().as_u16()));
    }
    r.body_mut().with_config().limit(MOST_BYTES).read_to_vec().map_err(|e| format!("can't download {url}: {e}"))
}

/// The hash of `file` in a SHA256SUMS: `<hash>  <file>` a line.
fn sum_of(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (hash, name) = l.split_once(char::is_whitespace)?;
        (name.trim_start().trim_start_matches('*') == file).then(|| hash.to_ascii_lowercase())
    })
}

/// `dod` out of a release's archive.
fn program(packed: &[u8]) -> Result<Vec<u8>, String> {
    let bad = |e: std::io::Error| format!("the release's archive can't be read: {e}");
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(packed));
    for entry in archive.entries().map_err(bad)? {
        let entry = entry.map_err(bad)?;
        if entry.header().entry_type().is_file() && entry.path().is_ok_and(|p| p.file_name().is_some_and(|n| n == "dod")) {
            let mut program = Vec::new();
            entry.take(MOST_BYTES).read_to_end(&mut program).map_err(bad)?;
            return Ok(program);
        }
    }
    Err("the release's archive has no dod in it".into())
}

/// The new program, in the folder of the old one so that it can take its
/// place at once. Goes away unless it did.
struct New {
    path: PathBuf,
    file: Option<std::fs::File>,
}

impl New {
    fn beside(me: &Path) -> Result<New, String> {
        let path = me.with_file_name(format!(".dod-update-{}", std::process::id()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o755);
        match options.open(&path) {
            Ok(file) => Ok(New { path, file: Some(file) }),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                Err(format!("you may not change {}. Run this instead: sudo {} update", me.display(), me.display()))
            }
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    /// Also closes it: an open program can't be run.
    fn write(&mut self, program: &[u8]) -> Result<(), String> {
        let mut file = self.file.take().expect("written once");
        file.write_all(program).and_then(|_| file.sync_all()).map_err(|e| format!("{}: {e}", self.path.display()))
    }
}

impl Drop for New {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader};

    /// A server of a release page: `latest` leads to `tag`.
    fn releases(tag: &'static str, files: HashMap<String, Vec<u8>>) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut lines = BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok);
                let path = lines.next().unwrap_or_default().split(' ').nth(1).unwrap_or_default().to_string();
                lines.take_while(|l| !l.is_empty()).for_each(drop);
                let (head, body) = match files.get(path.rsplit('/').next().unwrap()) {
                    _ if path == "/latest" => (format!("302 Found\r\nlocation: /tag/{tag}"), vec![]),
                    Some(f) if path.starts_with(&format!("/download/{tag}/")) => ("200 OK".into(), f.clone()),
                    _ => ("404 Not Found".into(), vec![]),
                };
                let _ = write!(s, "HTTP/1.1 {head}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
        });
        at
    }

    fn archive(script: &str) -> Vec<u8> {
        let mut t = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        let mut h = tar::Header::new_gnu();
        h.set_size(script.len() as u64);
        h.set_mode(0o755);
        t.append_data(&mut h, "dod", script.as_bytes()).unwrap();
        t.into_inner().unwrap().finish().unwrap()
    }

    fn sums(of: &[u8]) -> Vec<u8> {
        let hash: String = sha2::Sha256::digest(of).iter().map(|b| format!("{b:02x}")).collect();
        format!("{}  dod-cli-linux-x64.tar.gz\n{hash}  dod-cli-test.tar.gz\n", "0".repeat(64)).into_bytes()
    }

    #[test]
    fn replaces_itself_with_a_newer_release_that_runs() {
        let dir = std::env::temp_dir().join(format!("dod-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let me = dir.join("dod");
        std::fs::write(&me, "old").unwrap();
        let good = archive("#!/bin/sh\necho dod v1.2.3\n");
        let with = |packed: &[u8], sums: Vec<u8>| {
            releases("v1.2.3", [("dod-cli-test.tar.gz".to_string(), packed.to_vec()), ("SHA256SUMS".to_string(), sums)].into())
        };
        let at = with(&good, sums(&good));
        // Given the newest already, or a newer one, then nothing happens.
        assert_eq!(replace(&at, "v1.2.3", "test", &me), Ok(None));
        assert_eq!(replace(&at, "v1.3.0", "test", &me), Ok(None));
        // Given a file that isn't the release's, one that doesn't run, or
        // none for this platform, then the old one stays.
        let other = archive("#!/bin/sh\necho dod v1.2.3; true\n");
        assert!(replace(&with(&other, sums(&good)), "v1.0.0", "test", &me).unwrap_err().contains("SHA-256"));
        let broken = archive("#!/bin/sh\nexit 1\n");
        assert!(replace(&with(&broken, sums(&broken)), "v1.0.0", "test", &me).unwrap_err().contains("doesn't run"));
        assert!(replace(&at, "v1.0.0", "plan9-x64", &me).unwrap_err().contains("no dod for plan9-x64"));
        assert_eq!(std::fs::read(&me).unwrap(), b"old");
        // Otherwise the new one is there, and nothing else is left.
        assert_eq!(replace(&at, "v1.0.0", "test", &me), Ok(Some("v1.2.3".into())));
        assert!(std::fs::read_to_string(&me).unwrap().contains("v1.2.3"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_page_without_releases_is_an_error() {
        let at = releases("nightly", HashMap::new());
        assert!(replace(&at, "v1.0.0", "test", Path::new("/nonexistent/dod")).unwrap_err().contains("newest"));
    }
}
