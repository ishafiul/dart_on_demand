//! An S3-compatible bucket: RustFS (the local container in `compose.yaml`),
//! MinIO, Cloudflare R2, AWS S3.
//!
//! `s3://<bucket>`, with the connection from the environment (`.env`):
//!
//! | Var | |
//! |---|---|
//! | `S3_ENDPOINT` | `http://127.0.0.1:9000` for the local RustFS; default AWS for the region |
//! | `AWS_REGION` | `us-east-1` by default |
//! | `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` | required |
//!
//! Requests are signed (SigV4, by `rusty-s3`) and sent with a blocking HTTP
//! client (`ureq`), with path-style URLs (`<endpoint>/<bucket>/<key>`), which
//! every S3-compatible server accepts. A single PUT is atomic, so readers see
//! the old or the new object.

use std::path::Path;
use std::time::Duration;

use rusty_s3::actions::{DeleteObjectsResponse, ListObjectsV2, ObjectIdentifier};
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle};
use ureq::Agent;

use super::{check_key, BlobStore};

/// How long a signed URL is valid; requests are sent right away.
const SIGN_FOR: Duration = Duration::from_secs(300);

/// How long the bucket may say nothing before a request fails.
const IDLE: Duration = Duration::from_secs(60);
/// The longest any request may take.
const LONGEST: Duration = Duration::from_secs(3600);

pub struct S3Store {
    bucket: Bucket,
    creds: Credentials,
    agent: Agent,
    endpoint: String,
}

/// A big file may take long on a slow connection, as long as it moves: what
/// ends a request is silence for `idle`.
fn agent(idle: Duration) -> Agent {
    Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(idle))
        .timeout_per_read(Some(idle))
        .timeout_per_write(Some(idle))
        .timeout_global(Some(LONGEST))
        .build()
        .into()
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// Where an S3-compatible bucket is, and the keys to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct S3Config {
    pub endpoint: String,
    pub region: String,
    pub access_key_id: String,
    pub secret_access_key: String,
}

impl S3Config {
    /// From `S3_ENDPOINT`, `AWS_REGION`, `AWS_ACCESS_KEY_ID` and
    /// `AWS_SECRET_ACCESS_KEY`, each read as `<prefix><name>`: no prefix for
    /// the bucket in use, `TO_` for the one `api bucket copy` copies to.
    pub fn from_env_prefixed(prefix: &str) -> Result<S3Config, String> {
        let var = |n: &str| env(&format!("{prefix}{n}"));
        let region = var("AWS_REGION").or_else(|| var("AWS_DEFAULT_REGION")).unwrap_or_else(|| "us-east-1".into());
        let endpoint = var("S3_ENDPOINT").unwrap_or_else(|| format!("https://s3.{region}.amazonaws.com"));
        let access_key_id =
            var("AWS_ACCESS_KEY_ID").ok_or(format!("{prefix}AWS_ACCESS_KEY_ID is not set (put it in .env, see .env.example)"))?;
        let secret_access_key = var("AWS_SECRET_ACCESS_KEY")
            .ok_or(format!("{prefix}AWS_SECRET_ACCESS_KEY is not set (put it in .env, see .env.example)"))?;
        Ok(S3Config { endpoint, region, access_key_id, secret_access_key })
    }
}

impl S3Store {
    /// The bucket `name`, with the endpoint and credentials from the environment.
    pub fn from_env(name: &str) -> Result<S3Store, String> {
        S3Store::new(name, &S3Config::from_env_prefixed("")?)
    }

    /// The bucket `name` at `cfg`.
    pub fn new(name: &str, cfg: &S3Config) -> Result<S3Store, String> {
        let (region, endpoint) = (cfg.region.clone(), cfg.endpoint.clone());
        let (key, secret) = (cfg.access_key_id.clone(), cfg.secret_access_key.clone());
        if name.is_empty() || name.contains('/') {
            return Err(format!("bucket \"s3://{name}\": use s3://<bucket-name>"));
        }
        let url = endpoint.parse().map_err(|e| format!("S3_ENDPOINT={endpoint:?}: {e}"))?;
        let bucket = Bucket::new(url, UrlStyle::Path, name.to_string(), region)
            .map_err(|e| format!("bucket s3://{name} at {endpoint}: {e}"))?;
        let agent = agent(IDLE);
        Ok(S3Store { bucket, creds: Credentials::new(key, secret), agent, endpoint })
    }

    fn call<B>(&self, what: &str, r: Result<ureq::http::Response<B>, ureq::Error>) -> Result<ureq::http::Response<B>, String> {
        r.map_err(|e| format!("{what}: cannot reach {}: {e} (is the bucket server running? `docker compose up -d`)", self.endpoint))
    }

    /// Turns a non-2xx answer into an error, with the S3 error code.
    fn check(&self, what: &str, mut resp: ureq::http::Response<ureq::Body>) -> Result<ureq::http::Response<ureq::Body>, String> {
        let status = resp.status().as_u16();
        if (200..300).contains(&status) {
            return Ok(resp);
        }
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        let code = between(&body, "<Code>", "</Code>").unwrap_or("");
        let hint = match (status, code) {
            (403, _) | (_, "InvalidAccessKeyId" | "SignatureDoesNotMatch") => {
                " (check AWS_ACCESS_KEY_ID / AWS_SECRET_ACCESS_KEY)"
            }
            (_, "NoSuchBucket") => " (it's created on the first `dod deploy`)",
            _ => "",
        };
        Err(format!("{what}: {} answered {status} {code}{hint}", self.describe()))
    }

    /// Creates the bucket if it doesn't exist.
    fn create_if_missing(&self) -> Result<(), String> {
        let url = self.bucket.head_bucket(Some(&self.creds)).sign(SIGN_FOR);
        let resp = self.call("check bucket", self.agent.head(url.as_str()).call())?;
        match resp.status().as_u16() {
            200..=299 => Ok(()),
            404 => {
                let action = self.bucket.create_bucket(&self.creds);
                let body = action.body();
                let url = action.sign(SIGN_FOR);
                let resp = self.call("create bucket", self.agent.put(url.as_str()).send(body.as_bytes()))?;
                self.check("create bucket", resp).map(|_| ())
            }
            _ => self.check("check bucket", resp).map(|_| ()),
        }
    }
}

/// An object of any size: ureq reads 10 MB at most unless told otherwise, and
/// a store's snapshot can be larger.
fn whole(resp: &mut ureq::http::Response<ureq::Body>) -> Result<Vec<u8>, ureq::Error> {
    resp.body_mut().with_config().limit(u64::MAX).read_to_vec()
}

fn etag<B>(resp: &ureq::http::Response<B>) -> Option<String> {
    resp.headers().get("etag")?.to_str().ok().map(str::to_string)
}

fn between<'a>(s: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = s.find(open)? + open.len();
    let end = s[start..].find(close)? + start;
    Some(&s[start..end])
}

impl BlobStore for S3Store {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, String> {
        check_key(key)?;
        let url = self.bucket.get_object(Some(&self.creds), key).sign(SIGN_FOR);
        let resp = self.call(key, self.agent.get(url.as_str()).call())?;
        if resp.status().as_u16() == 404 {
            return Ok(None);
        }
        let mut resp = self.check(key, resp)?;
        whole(&mut resp).map(Some).map_err(|e| format!("{key}: {e}"))
    }

    fn put(&self, key: &str, data: &[u8]) -> Result<(), String> {
        check_key(key)?;
        let url = self.bucket.put_object(Some(&self.creds), key).sign(SIGN_FOR);
        let resp = self.call(key, self.agent.put(url.as_str()).send(data))?;
        self.check(key, resp).map(|_| ())
    }

    fn put_file(&self, key: &str, src: &Path) -> Result<(), String> {
        check_key(key)?;
        // Sent as it's read, with its length first, which S3 needs: a bundle
        // can be hundreds of MB.
        let file = std::fs::File::open(src).map_err(|e| format!("{}: {e}", src.display()))?;
        let url = self.bucket.put_object(Some(&self.creds), key).sign(SIGN_FOR);
        let resp = self.call(key, self.agent.put(url.as_str()).send(&file))?;
        self.check(key, resp).map(|_| ())
    }

    fn fetch(&self, key: &str, dest: &Path) -> Result<bool, String> {
        check_key(key)?;
        let url = self.bucket.get_object(Some(&self.creds), key).sign(SIGN_FOR);
        let resp = self.call(key, self.agent.get(url.as_str()).call())?;
        if resp.status().as_u16() == 404 {
            return Ok(false);
        }
        let resp = self.check(key, resp)?;
        let mut file = std::fs::File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        let mut reader = resp.into_body().into_reader();
        std::io::copy(&mut reader, &mut file).map_err(|e| format!("{key} -> {}: {e}", dest.display()))?;
        Ok(true)
    }

    fn exists(&self, key: &str) -> Result<bool, String> {
        check_key(key)?;
        let url = self.bucket.head_object(Some(&self.creds), key).sign(SIGN_FOR);
        let resp = self.call(key, self.agent.head(url.as_str()).call())?;
        match resp.status().as_u16() {
            404 => Ok(false),
            _ => self.check(key, resp).map(|_| true),
        }
    }

    fn children(&self, prefix: &str) -> Result<Vec<String>, String> {
        // "" lists the top of the bucket.
        if !prefix.is_empty() {
            check_key(prefix.trim_end_matches('/'))?;
        }
        let mut names = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut action = self.bucket.list_objects_v2(Some(&self.creds));
            if !prefix.is_empty() {
                action.with_prefix(prefix);
            }
            action.with_delimiter("/");
            if let Some(t) = &token {
                action.with_continuation_token(t.clone());
            }
            let url = action.sign(SIGN_FOR);
            let resp = self.call(prefix, self.agent.get(url.as_str()).call())?;
            if resp.status().as_u16() == 404 {
                return Err(format!("{}: the bucket doesn't exist yet (it's created on the first `dod deploy`)", self.describe()));
            }
            let mut resp = self.check(prefix, resp)?;
            let text = resp.body_mut().read_to_string().map_err(|e| format!("{prefix}: {e}"))?;
            let list = ListObjectsV2::parse_response(&text).map_err(|e| format!("{prefix}: bad listing: {e}"))?;
            let strip = |k: &str| k.strip_prefix(prefix).map(|n| n.trim_end_matches('/').to_string());
            names.extend(list.contents.iter().filter_map(|c| strip(&c.key)));
            names.extend(list.common_prefixes.iter().filter_map(|p| strip(&p.prefix)));
            match list.next_continuation_token {
                Some(t) => token = Some(t),
                None => break,
            }
        }
        names.retain(|n| !n.is_empty() && !n.contains('/'));
        names.sort();
        names.dedup();
        Ok(names)
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        check_key(key)?;
        let url = self.bucket.delete_object(Some(&self.creds), key).sign(SIGN_FOR);
        let resp = self.call(key, self.agent.delete(url.as_str()).call())?;
        match resp.status().as_u16() {
            404 => Ok(()),
            _ => self.check(key, resp).map(|_| ()),
        }
    }

    fn delete_many(&self, keys: &[String]) -> Result<(), String> {
        for chunk in keys.chunks(1000) {
            chunk.iter().try_for_each(|k| check_key(k))?;
            let ids: Vec<ObjectIdentifier> = chunk.iter().map(|k| ObjectIdentifier::new(k.clone())).collect();
            let mut action = self.bucket.delete_objects(Some(&self.creds), ids.iter());
            action.set_quiet(true);
            let url = action.sign(SIGN_FOR);
            let (body, md5) = action.body_with_md5();
            let what = format!("delete {} objects", chunk.len());
            let resp = self.call(&what, self.agent.post(url.as_str()).header("Content-MD5", &md5).send(body.as_bytes()))?;
            let mut resp = self.check(&what, resp)?;
            let text = resp.body_mut().read_to_string().map_err(|e| format!("{what}: {e}"))?;
            if let Ok(r) = DeleteObjectsResponse::parse(&text) {
                if let Some(e) = r.errors.first() {
                    return Err(format!("{what}: {} {}: {}", e.key, e.code, e.message));
                }
            }
        }
        Ok(())
    }

    fn get_tagged(&self, key: &str) -> Result<Option<(Vec<u8>, String)>, String> {
        check_key(key)?;
        let url = self.bucket.get_object(Some(&self.creds), key).sign(SIGN_FOR);
        let resp = self.call(key, self.agent.get(url.as_str()).call())?;
        if resp.status().as_u16() == 404 {
            return Ok(None);
        }
        let mut resp = self.check(key, resp)?;
        let tag = etag(&resp).ok_or_else(|| format!("{key}: {} sent no ETag", self.describe()))?;
        let data = whole(&mut resp).map_err(|e| format!("{key}: {e}"))?;
        Ok(Some((data, tag)))
    }

    fn put_if(&self, key: &str, data: &[u8], expect: Option<&str>) -> Result<Option<String>, String> {
        check_key(key)?;
        let url = self.bucket.put_object(Some(&self.creds), key).sign(SIGN_FOR);
        let req = match expect {
            None => self.agent.put(url.as_str()).header("If-None-Match", "*"),
            Some(t) => self.agent.put(url.as_str()).header("If-Match", t),
        };
        let resp = self.call(key, req.send(data))?;
        match resp.status().as_u16() {
            // 412: the condition failed. 409: another conditional write to
            // the same key was in flight; it may win, so this one lost.
            412 | 409 => Ok(None),
            _ => {
                let resp = self.check(key, resp)?;
                etag(&resp).map(Some).ok_or_else(|| format!("{key}: {} sent no ETag", self.describe()))
            }
        }
    }

    fn prepare(&self) -> Result<(), String> {
        self.create_if_missing()
    }

    fn describe(&self) -> String {
        format!("s3://{} at {}", self.bucket.name(), self.endpoint)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use super::*;

    /// Reads a file of 10 bytes from a server that sends `sent` of them, one
    /// every 60 ms, with 300 ms of silence allowed.
    fn read_slowly(sent: usize) -> Result<Vec<u8>, ureq::Error> {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", l.local_addr().unwrap());
        let (done, wait) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let _ = s.read(&mut [0u8; 4096]);
            s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 10\r\n\r\n").unwrap();
            for _ in 0..sent {
                std::thread::sleep(Duration::from_millis(60));
                s.write_all(b"x").unwrap();
            }
            let _ = wait.recv();
        });
        let got = agent(Duration::from_millis(300)).get(&url).call().and_then(|mut r| r.body_mut().read_to_vec());
        drop(done);
        server.join().unwrap();
        got
    }

    #[test]
    fn a_slow_file_is_fine_a_silent_one_is_not() {
        assert_eq!(read_slowly(10).unwrap(), b"xxxxxxxxxx", "600 ms in all");
        assert!(read_slowly(2).is_err());
    }

    #[test]
    fn an_object_over_10_mb_is_read_whole() {
        const SIZE: usize = 11 << 20;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut s, _) = l.accept().unwrap();
                let _ = s.read(&mut [0u8; 4096]);
                s.write_all(format!("HTTP/1.1 200 OK\r\netag: \"a\"\r\nconnection: close\r\ncontent-length: {SIZE}\r\n\r\n").as_bytes()).unwrap();
                s.write_all(&vec![b'x'; SIZE]).unwrap();
            }
        });
        let cfg = S3Config { endpoint, region: "auto".into(), access_key_id: "k".into(), secret_access_key: "s".into() };
        let store = S3Store::new("b", &cfg).unwrap();
        assert_eq!(store.get("big").unwrap().unwrap().len(), SIZE);
        assert_eq!(store.get_tagged("big").unwrap().unwrap().0.len(), SIZE);
        server.join().unwrap();
    }

    #[test]
    fn a_file_is_sent_with_its_length() {
        const SIZE: usize = 3 << 20;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            [SIZE, 0].map(|size| {
                let (mut s, _) = l.accept().unwrap();
                let (mut got, mut b) = (Vec::new(), [0u8; 65536]);
                let end = loop {
                    let n = s.read(&mut b).unwrap();
                    assert!(n > 0, "cut short");
                    got.extend_from_slice(&b[..n]);
                    let end = got.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4);
                    if let Some(end) = end.filter(|e| got.len() >= e + size) {
                        break end;
                    }
                };
                s.write_all(b"HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 0\r\n\r\n").unwrap();
                (String::from_utf8(got[..end].to_vec()).unwrap().to_lowercase(), got.split_off(end))
            })
        });
        let cfg = S3Config { endpoint, region: "auto".into(), access_key_id: "k".into(), secret_access_key: "s".into() };
        let store = S3Store::new("b", &cfg).unwrap();
        let data: Vec<u8> = (0..SIZE).map(|i| (i % 251) as u8).collect();
        let file = std::env::temp_dir().join(format!("dod-s3-put-{}", std::process::id()));
        for d in [&data[..], &[]] {
            std::fs::write(&file, d).unwrap();
            store.put_file("big", &file).unwrap();
        }
        let _ = std::fs::remove_file(&file);
        for ((head, body), want) in server.join().unwrap().into_iter().zip([&data[..], &[]]) {
            assert!(head.contains(&format!("content-length: {}\r\n", want.len())) && !head.contains("chunked"), "{head}");
            assert!(body == want);
        }
    }
}
