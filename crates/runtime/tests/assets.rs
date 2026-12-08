//! A node serving an app's static files from the bucket, without starting
//! the app: the runtime binary, a bucket in a temp folder, real HTTP.

use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use store::blob::{BlobStore, FsStore};
use store::bucket::{Assets, Bucket, Built};

struct Node(Child);

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn write(root: &Path, path: &str, body: &str) {
    let p = root.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

/// Deploys app `site`: a build that can't start, with static files.
fn deploy(root: &Path) -> String {
    let bucket = Bucket::new(Arc::new(FsStore::open(&root.join("bucket")).unwrap()) as Arc<dyn BlobStore>);
    let aot = root.join("site.aot");
    std::fs::write(&aot, b"\x7fELF not really a snapshot").unwrap();
    let site = root.join("public");
    write(&site, "index.html", "<h1>home</h1>");
    write(&site, "css/site.css", "body{}");
    write(&site, "docs/index.html", "<h1>docs</h1>");
    store::assets::pack(&site, &root.join("site.tar")).unwrap();
    let (sha, size, _) = bucket.upload_assets(&root.join("site.tar")).unwrap();
    let d = bucket.deploy("site", &aot, "").unwrap().manifest;
    let assets = Assets { sha: sha.clone(), size };
    bucket.publish("site", &d.build, d.size, "", &Built::default(), None, Some(&assets), None).unwrap();
    sha
}

fn start(root: &Path) -> (Node, String) {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let child = Command::new(env!("CARGO_BIN_EXE_runtime"))
        .current_dir(root) // away from the repo's .env
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("RUNTIME_AOT_BIN", "/bin/false")
        .env("RUNTIME_SANDBOX", "none")
        .env("RUNTIME_LISTEN", format!("127.0.0.1:{port}"))
        .env("RUNTIME_BUCKET", root.join("bucket"))
        .env("RUNTIME_CACHE", root.join("cache"))
        .env("RUNTIME_DATA", root.join("data"))
        .env("RUNTIME_STARTUP_TIMEOUT", "2")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the runtime");
    let node = Node(child);
    let base = format!("http://127.0.0.1:{port}");
    let t0 = Instant::now();
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(t0.elapsed() < Duration::from_secs(20), "the node didn't start");
        std::thread::sleep(Duration::from_millis(50));
    }
    (node, base)
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).build().into()
}

/// (status, content-type, body) of a request to app `site`.
fn call(req: ureq::RequestBuilder<ureq::typestate::WithoutBody>) -> (u16, String, String) {
    let mut r = req.header("x-app", "site").call().unwrap();
    let ct = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    (r.status().as_u16(), ct, r.body_mut().read_to_string().unwrap_or_default())
}

#[test]
fn serves_static_files_without_starting_the_app() {
    // Given an app whose build can't start, deployed with static files
    let dir = std::env::temp_dir().join(format!("runtime-assets-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sha = deploy(&dir);
    let (_node, base) = start(&dir);
    let a = agent();

    // When files are asked for, then the node serves them
    let (s, ct, body) = call(a.get(format!("{base}/")));
    assert_eq!((s, ct.as_str(), body.as_str()), (200, "text/html; charset=utf-8", "<h1>home</h1>"));
    let (s, ct, body) = call(a.get(format!("{base}/css/site.css?v=2")));
    assert_eq!((s, ct.as_str(), body.as_str()), (200, "text/css; charset=utf-8", "body{}"));
    assert_eq!(call(a.get(format!("{base}/docs/"))).2, "<h1>docs</h1>");

    // A folder without its slash goes to it, keeping the query
    let r = a.get(format!("{base}/docs?x=1")).header("x-app", "site").call().unwrap();
    assert_eq!(r.status().as_u16(), 308);
    assert_eq!(r.headers().get("location").unwrap(), "/docs/?x=1");

    // HEAD has the length and no body; a known ETag gets 304
    let r = a.head(format!("{base}/css/site.css")).header("x-app", "site").call().unwrap();
    assert_eq!(r.headers().get("content-length").unwrap(), "6");
    let etag = r.headers().get("etag").unwrap().to_str().unwrap().to_string();
    assert_eq!(etag, format!("\"{}\"", &sha[..20]));
    let r = a.get(format!("{base}/css/site.css")).header("x-app", "site").header("if-none-match", &etag).call().unwrap();
    assert_eq!(r.status().as_u16(), 304);

    // Anything else goes to the app, which here can't start: proof it's asked
    for (method, path) in [("GET", "/missing.js"), ("POST", "/"), ("GET", "/../bucket/apps/site/current.json")] {
        let r = match method {
            "POST" => a.post(format!("{base}{path}")).header("x-app", "site").send("x").unwrap(),
            _ => a.get(format!("{base}{path}")).header("x-app", "site").call().unwrap(),
        };
        assert_eq!(r.status().as_u16(), 502, "{method} {path}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
