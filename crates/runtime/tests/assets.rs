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
    // A new connection each time: the node closes one whose request body it
    // didn't need to read, maybe just as the next request goes out on it.
    ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).max_idle_connections(0).build().into()
}

/// (status, content-type, body) of a request to app `site`.
fn call(req: ureq::RequestBuilder<ureq::typestate::WithoutBody>) -> (u16, String, String) {
    call_app("site", req)
}

/// (status, content-type, body) of a request to `app`.
fn call_app(app: &str, req: ureq::RequestBuilder<ureq::typestate::WithoutBody>) -> (u16, String, String) {
    let mut r = req.header("x-app", app).call().unwrap();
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

/// Deploys static files from `files` as `app`: a static site (no build)
/// with `settings`, or with `build`, an app that can't start.
fn deploy_site(root: &Path, app: &str, files: &[(&str, &str)], settings: &str, build: bool) {
    let bucket = Bucket::new(Arc::new(FsStore::open(&root.join("bucket")).unwrap()) as Arc<dyn BlobStore>);
    let site = root.join(format!("{app}-files"));
    for (path, body) in files {
        write(&site, path, body);
    }
    let tar = root.join(format!("{app}.tar"));
    store::assets::pack(&site, &tar).unwrap();
    let (sha, size, _) = bucket.upload_assets(&tar).unwrap();
    let assets = Assets { sha, size };
    let (build, size) = if build {
        let aot = root.join(format!("{app}.aot"));
        std::fs::write(&aot, b"\x7fELF not really a snapshot").unwrap();
        let d = bucket.deploy(app, &aot, "").unwrap().manifest;
        (d.build, d.size)
    } else {
        (String::new(), 0)
    };
    bucket.publish(app, &build, size, settings, &Built::default(), None, Some(&assets), None).unwrap();
}

#[test]
fn serves_static_sites_and_single_page_apps() {
    // Given a static site, a static single-page app, and an app with a
    // single-page front end, none of which can start a process
    let dir = std::env::temp_dir().join(format!("runtime-sites-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    deploy_site(&dir, "blog", &[("index.html", "<h1>blog</h1>"), ("404.html", "<h1>lost</h1>")], "", false);
    deploy_site(&dir, "plain", &[("index.html", "<h1>plain</h1>")], "", false);
    deploy_site(&dir, "web", &[("index.html", "<h1>web</h1>"), ("main.dart.js", "main()")], "spa = true\n", false);
    deploy_site(&dir, "full", &[("index.html", "<h1>full</h1>")], "spa = true\n", true);
    let (_node, base) = start(&dir);
    let a = agent();
    let page = |app: &str, path: &str| call_app(app, a.get(format!("{base}{path}")).header("accept", "text/html,*/*"));

    // A static site serves its files, and its 404.html for the rest
    assert_eq!(page("blog", "/").2, "<h1>blog</h1>");
    let (s, ct, body) = page("blog", "/nope");
    assert_eq!((s, ct.as_str(), body.as_str()), (404, "text/html; charset=utf-8", "<h1>lost</h1>"));
    assert_eq!(call_app("plain", a.get(format!("{base}/nope"))).0, 404, "no 404.html: plain 404");
    let r = a.post(format!("{base}/")).header("x-app", "blog").send("x").unwrap();
    assert_eq!(r.status().as_u16(), 405, "nothing to post to");

    // A single-page app answers pages with index.html, not missing files
    assert_eq!(page("web", "/users/42").2, "<h1>web</h1>");
    assert_eq!(call_app("web", a.get(format!("{base}/main.dart.js"))).2, "main()");
    assert_eq!(call_app("web", a.get(format!("{base}/missing.js"))).0, 404, "a script isn't a page");

    // With an app behind it, pages get index.html and API calls the app
    assert_eq!(page("full", "/settings").2, "<h1>full</h1>");
    let api = a.get(format!("{base}/api/todos")).header("x-app", "full").header("accept", "application/json").call().unwrap();
    assert_eq!(api.status().as_u16(), 502, "the app is asked (and can't start)");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn applies_headers_and_redirects_without_starting_the_app() {
    // Given a static site and an app that can't start, both with rules
    let dir = std::env::temp_dir().join(format!("runtime-rules-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let headers = "/*\n  X-Frame-Options: DENY\n  X-Tag: a\n/static/*\n  Cache-Control: public, max-age=31536000, immutable\n  X-Tag: b\n  ! X-Content-Type-Options\n";
    let redirects = "/old/* /docs/:splat 301\n/api/v1/* https://api.example.com/:splat 308\n/shown /docs/ 200\n/bare /docs 200\n";
    let files = [
        ("index.html", "<h1>home</h1>"),
        ("static/app.js", "app()"),
        ("docs/index.html", "<h1>docs</h1>"),
        ("_headers", headers),
        ("_redirects", redirects),
    ];
    deploy_site(&dir, "blog", &files, "", false);
    deploy_site(&dir, "full", &files, "", true);
    let (_node, base) = start(&dir);
    let a = agent();
    let get = |app: &str, path: &str| a.get(format!("{base}{path}")).header("x-app", app).call().unwrap();
    let h = |r: &ureq::http::Response<ureq::Body>, n: &str| r.headers().get(n).map(|v| v.to_str().unwrap().to_string());

    for app in ["blog", "full"] {
        // Headers: replaced, joined and removed; the same on a 304
        let r = get(app, "/static/app.js");
        assert_eq!(h(&r, "cache-control").as_deref(), Some("public, max-age=31536000, immutable"));
        assert_eq!((h(&r, "x-tag").as_deref(), h(&r, "x-content-type-options")), (Some("a, b"), None));
        assert_eq!(h(&r, "content-type").as_deref(), Some("text/javascript; charset=utf-8"));
        let etag = h(&r, "etag").unwrap();
        let r = a.get(format!("{base}/static/app.js")).header("x-app", app).header("if-none-match", &etag).call().unwrap();
        assert_eq!((r.status().as_u16(), h(&r, "x-tag").as_deref()), (304, Some("a, b")));
        assert_eq!(h(&get(app, "/"), "cache-control").as_deref(), Some("public, max-age=0, must-revalidate"));

        // Redirects, for other methods too, and another page at an address
        let r = get(app, "/old/a?x=1");
        assert_eq!((r.status().as_u16(), h(&r, "location").as_deref()), (301, Some("/docs/a?x=1")));
        let r = a.post(format!("{base}/api/v1/pay")).header("x-app", app).send("x").unwrap();
        assert_eq!((r.status().as_u16(), h(&r, "location").as_deref()), (308, Some("https://api.example.com/pay")));
        assert_eq!(get(app, "/shown").body_mut().read_to_string().unwrap(), "<h1>docs</h1>");
        assert_eq!(h(&get(app, "/bare"), "location").as_deref(), Some("/docs/"));
    }
    // The rules themselves aren't served, and a missing file isn't kept for a year
    let r = get("blog", "/_headers");
    assert_eq!((r.status().as_u16(), h(&r, "x-frame-options").as_deref()), (404, Some("DENY")));
    assert_eq!(get("full", "/_redirects").status().as_u16(), 502, "the app is asked");
    let r = get("blog", "/static/gone.js");
    assert_eq!((r.status().as_u16(), h(&r, "cache-control")), (404, None));
    // A path too long to check against the rules is refused, not let past them
    assert_eq!(get("blog", &format!("/{}", "a".repeat(5000))).status().as_u16(), 414);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sends_parts_of_files_and_compressed_ones() {
    // Given a site with a large file that doesn't compress, a stylesheet that
    // does, and one a rule keeps as it is
    let dir = std::env::temp_dir().join(format!("runtime-parts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let video: String = (0..60_000).map(|i| format!("{i:05}")).collect();
    let css = "body { color: red }\n".repeat(500);
    let rules = "/kept.css\n  ! Content-Encoding\n/site.css\n  Vary: Origin\n";
    deploy_site(&dir, "tube", &[("a.mp4", &video), ("site.css", &css), ("kept.css", &css), ("_headers", rules)], "", false);
    let (_node, base) = start(&dir);
    // As it comes over the wire: ureq unpacks gzip by itself.
    let get = |path: &str, headers: &[(&str, &str)]| {
        use std::io::{Read, Write};
        let mut c = std::net::TcpStream::connect(base.trim_start_matches("http://")).unwrap();
        let more: String = headers.iter().map(|(n, v)| format!("{n}: {v}\r\n")).collect();
        write!(c, "GET {path} HTTP/1.1\r\nhost: localhost\r\nx-app: tube\r\nconnection: close\r\n{more}\r\n").unwrap();
        let mut all = Vec::new();
        c.read_to_end(&mut all).unwrap();
        let end = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let body = all.split_off(end + 4);
        let head = String::from_utf8(all).unwrap();
        let h = |n: &str| {
            let of = head.lines().filter_map(|l| l.split_once(": ")).filter(|(k, _)| k.eq_ignore_ascii_case(n));
            of.map(|(_, v)| v).collect::<Vec<_>>().join(", ")
        };
        let status: u16 = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, h("content-range"), h("etag"), h("content-encoding"), h("vary"), h("accept-ranges"), body)
    };

    // Then the whole file comes in one piece, and says parts are possible
    let (status, range, etag, _, vary, accepts, body) = get("/a.mp4", &[]);
    assert_eq!((status, range.as_str(), accepts.as_str(), vary.as_str()), (200, "", "bytes", ""));
    assert!(body == video.as_bytes());

    // Parts: small, large, to the end, the last bytes, and none
    for (range, from, to) in [("bytes=0-1", 0, 2), ("bytes=7-250000", 7, 250_001), ("bytes=299990-", 299_990, 300_000), ("bytes=-5", 299_995, 300_000)] {
        let (status, got, _, _, _, _, body) = get("/a.mp4", &[("range", range)]);
        assert_eq!((status, got), (206, format!("bytes {from}-{}/300000", to - 1)), "{range}");
        assert!(body == video.as_bytes()[from..to], "{range}");
    }
    let (status, got, ..) = get("/a.mp4", &[("range", "bytes=300000-")]);
    assert_eq!((status, got.as_str()), (416, "bytes */300000"));
    // A download goes on only with the version it began with
    assert_eq!(get("/a.mp4", &[("range", "bytes=5-"), ("if-range", &etag)]).0, 206);
    assert_eq!(get("/a.mp4", &[("range", "bytes=5-"), ("if-range", "\"other\"")]).0, 200);
    assert_eq!(get("/a.mp4", &[("range", "bytes=5-"), ("if-none-match", &etag)]).0, 304);
    assert_eq!(get("/none", &[("range", "bytes=0-1")]).0, 404);

    // The compressed copy, once the node has made it
    let t0 = Instant::now();
    while get("/site.css", &[("accept-encoding", "gzip")]).3 != "gzip" {
        assert!(t0.elapsed() < Duration::from_secs(10), "never compressed");
        std::thread::sleep(Duration::from_millis(20));
    }
    let (status, _, zipped, _, vary, _, body) = get("/site.css", &[("accept-encoding", "br, gzip")]);
    assert_eq!((status, vary.as_str()), (200, "Origin, accept-encoding"));
    assert!(body.len() < css.len() / 10, "{}", body.len());
    let (_, _, plain, encoding, vary, _, body) = get("/site.css", &[]);
    assert_eq!((encoding.as_str(), vary.as_str()), ("", "Origin, accept-encoding"));
    assert!(body == css.as_bytes() && plain != zipped);
    // Each kind has its own ETag, and a part is of the file itself
    assert_eq!(get("/site.css", &[("accept-encoding", "gzip"), ("if-none-match", &zipped)]).0, 304);
    assert_eq!(get("/site.css", &[("accept-encoding", "gzip"), ("if-none-match", &plain)]).0, 200);
    let (status, _, _, encoding, _, _, body) = get("/site.css", &[("accept-encoding", "gzip"), ("range", "bytes=0-3")]);
    assert_eq!((status, encoding.as_str(), body.as_slice()), (206, "", &b"body"[..]));
    let kept = get("/kept.css", &[("accept-encoding", "gzip")]);
    assert_eq!((kept.3.as_str(), kept.4.as_str(), kept.6.len()), ("", "", css.len()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_apps_own_domains_reach_it_and_lead_to_the_main_one() {
    // Given a static site with two domains of its own
    let dir = std::env::temp_dir().join(format!("runtime-domains-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    deploy_site(&dir, "shop", &[("index.html", "<h1>shop</h1>")], "", false);
    let bucket = Bucket::new(Arc::new(FsStore::open(&dir.join("bucket")).unwrap()) as Arc<dyn BlobStore>);
    let all = vec!["shop.com".to_string(), "www.shop.com".to_string()];
    bucket.set_domains("shop", &store::bucket::Domains { all: all.clone(), main: String::new() }).unwrap();
    let (_node, base) = start(&dir);
    let a = agent();
    let get = |host: &str| {
        let mut r = a.get(format!("{base}/?a=1")).header("host", host).call().unwrap();
        let to = r.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        (r.status().as_u16(), to, r.body_mut().read_to_string().unwrap())
    };
    // Then each address serves it, and no other name does
    for host in ["shop.com", "WWW.shop.com", "shop.localhost"] {
        assert_eq!(get(host), (200, String::new(), "<h1>shop</h1>".into()), "{host}");
    }
    assert_eq!(get("www.other.com").0, 404);
    // When one is the main address, then the others lead there
    bucket.set_domains("shop", &store::bucket::Domains { all, main: "shop.com".into() }).unwrap();
    let t0 = Instant::now();
    while get("www.shop.com").0 != 308 {
        assert!(t0.elapsed() < Duration::from_secs(10), "the node didn't notice");
        std::thread::sleep(Duration::from_millis(50));
    }
    for host in ["www.shop.com", "shop.localhost"] {
        let (status, to, _) = get(host);
        assert_eq!((status, to.starts_with("http://shop.com"), to.ends_with("/?a=1")), (308, true, true), "{host}: {to}");
    }
    assert_eq!(get("shop.com").0, 200);
    let _ = std::fs::remove_dir_all(&dir);
}
