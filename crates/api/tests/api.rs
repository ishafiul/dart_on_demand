//! The API end to end: router, services, SQLite (in memory) and a bucket in
//! a temp directory.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

use api::state::AppState;
use api::users::model::CreateUser;
use store::blob::{BlobStore, FsStore};
use store::bucket::Bucket;

#[path = "support/dns.rs"]
mod fake_dns;

struct Api {
    router: Router,
    bucket: Bucket,
    tokens: api::tokens::TokenService,
    apps: api::apps::AppService,
    _dir: tempfile::TempDir,
}

/// The first admin, and a token of theirs with every scope.
async fn first_admin(state: &AppState) -> String {
    let admin = state.users.create(None, CreateUser { email: "admin@example.com".into(), admin: true }).await.unwrap();
    state.tokens.issue(admin.user.id, "test").await.unwrap()
}

async fn setup(max_build: u64) -> (Api, String) {
    setup_with(max_build, |s| s).await
}

async fn setup_with(max_build: u64, change: impl FnOnce(AppState) -> AppState) -> (Api, String) {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.path().join("bucket")).unwrap());
    let bucket = Bucket::new(store);
    let db = api::db::open("sqlite::memory:").await.unwrap();
    let master = api::secrets::crypto::MasterKey::from_hex(&"5e".repeat(32)).unwrap();
    let state = AppState::new(db, bucket.clone(), master, dir.path().to_path_buf(), max_build, "http://deploy.test", store::url::AppUrls::parse("https://{app}.apps.test").ok());
    let state = change(state);
    let admin = first_admin(&state).await;
    (Api { tokens: state.tokens.clone(), apps: state.apps.clone(), router: api::app::router(state), bucket, _dir: dir }, admin)
}

impl Api {
    async fn call(&self, method: Method, path: &str, token: Option<&str>, body: Body, ct: &str) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(path).header("content-type", ct);
        if let Some(t) = token {
            req = req.header("authorization", format!("Bearer {t}"));
        }
        let resp = self.router.clone().oneshot(req.body(body).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// A browser request: (status, headers, body text).
    async fn web(&self, method: Method, path: &str, cookie: Option<&str>, form: Option<&str>) -> (StatusCode, axum::http::HeaderMap, String) {
        let mut req = Request::builder().method(method).uri(path);
        if let Some(c) = cookie {
            req = req.header("cookie", c);
        }
        let body = match form {
            Some(f) => {
                req = req.header("content-type", "application/x-www-form-urlencoded");
                Body::from(f.to_string())
            }
            None => Body::empty(),
        };
        let resp = self.router.clone().oneshot(req.body(body).unwrap()).await.unwrap();
        let (status, headers) = (resp.status(), resp.headers().clone());
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, headers, String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn get(&self, path: &str, token: &str) -> (StatusCode, Value) {
        self.call(Method::GET, path, Some(token), Body::empty(), "application/json").await
    }

    async fn patch(&self, path: &str, token: &str, body: Value) -> (StatusCode, Value) {
        self.send(Method::PATCH, path, token, body).await
    }

    async fn send(&self, method: Method, path: &str, token: &str, body: Value) -> (StatusCode, Value) {
        self.call(method, path, Some(token), Body::from(body.to_string()), "application/json").await
    }

    async fn upload(&self, team: &str, token: &str, sha: &str, data: &[u8]) -> (StatusCode, Value) {
        let path = format!("/v1/teams/{team}/builds/{sha}?dart=3.10.4&target=linux-x64");
        self.call(Method::PUT, &path, Some(token), Body::from(data.to_vec()), "application/octet-stream").await
    }

    /// Adds a user as `admin`; returns their token.
    async fn user(&self, admin: &str, email: &str) -> String {
        let (s, v) = self.send(Method::POST, "/v1/users", admin, json!({ "email": email })).await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        assert!(v["token"].is_null(), "an account comes without a token");
        self.tokens.issue(v["user"]["id"].as_i64().unwrap(), "test").await.unwrap()
    }
}

fn snapshot(tag: &str) -> (Vec<u8>, String) {
    let mut data = vec![0x7f, b'E', b'L', b'F'];
    data.extend_from_slice(tag.as_bytes());
    let sha = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    (data, sha)
}

/// A bundle of static files, packed as `dod deploy` packs it.
fn bundle(files: &[(&str, &str)]) -> (Vec<u8>, String) {
    let dir = tempfile::tempdir().unwrap();
    for (path, body) in files {
        let p = dir.path().join("site").join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    let out = dir.path().join("site.tar");
    store::assets::pack(&dir.path().join("site"), &out).unwrap();
    let data = std::fs::read(out).unwrap();
    let sha = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    (data, sha)
}

#[tokio::test]
async fn deploy_with_static_files() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let carol = api.user(&admin, "carol@example.com").await;
    let (v1, sha1) = snapshot("one");
    api.upload("bob", &bob, &sha1, &v1).await;
    let (site, site_sha) = bundle(&[("index.html", "<h1>hi</h1>"), ("css/site.css", "body{}")]);
    let put = |team: &'static str, token: String, sha: String, data: Vec<u8>| {
        let api = &api;
        async move {
            let path = format!("/v1/teams/{team}/assets/{sha}");
            api.call(Method::PUT, &path, Some(&token), Body::from(data), "application/x-tar").await
        }
    };

    // Checked like builds: the hash, the team, and what's inside.
    assert_eq!(put("bob", bob.clone(), sha1.clone(), site.clone()).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(put("bob", carol.clone(), site_sha.clone(), site.clone()).await.0, StatusCode::NOT_FOUND);
    let junk = b"not a tar at all, just text".repeat(40);
    let junk_sha: String = Sha256::digest(&junk).iter().map(|b| format!("{b:02x}")).collect();
    let (s, e) = put("bob", bob.clone(), junk_sha, junk).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{e}");
    assert!(e["error"].as_str().unwrap().starts_with("bad assets"), "{e}");
    // Rules with a mistake, from a `dod` that doesn't check them itself.
    let old = tempfile::tempdir().unwrap();
    let (folder, tar) = (old.path().join("site"), old.path().join("site.tar"));
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("_redirects"), "/ok /fine\n/a /b 404\n").unwrap();
    store::assets::pack_with(&folder, &tar, &store::assets::Caps { what: "files", ..store::assets::ASSETS }).unwrap();
    let bad = std::fs::read(&tar).unwrap();
    let bad_sha: String = Sha256::digest(&bad).iter().map(|b| format!("{b:02x}")).collect();
    let (s, e) = put("bob", bob.clone(), bad_sha, bad).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{e}");
    assert!(e["error"].as_str().unwrap().starts_with("bad assets: _redirects line 2: status"), "{e}");

    let path = format!("/v1/teams/bob/assets/{site_sha}");
    assert_eq!(api.get(&path, &bob).await.0, StatusCode::NOT_FOUND);
    let (s, a) = put("bob", bob.clone(), site_sha.clone(), site.clone()).await;
    assert_eq!((s, a["files"].as_i64()), (StatusCode::OK, Some(2)), "{a}");
    assert_eq!(api.get(&path, &bob).await.0, StatusCode::OK);
    assert!(api.bucket.has_assets(&site_sha).unwrap());

    // Carol can't serve bob's files, even knowing their hash.
    api.upload("carol", &carol, &sha1, &v1).await;
    let (s, _) = api.send(Method::POST, "/v1/apps/shop/deploys", &carol, json!({ "build": sha1, "assets": site_sha })).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    let (s, d) = api.send(Method::POST, "/v1/apps/site/deploys", &bob, json!({ "build": sha1, "assets": site_sha })).await;
    assert_eq!(s, StatusCode::CREATED, "{d}");
    let live = api.bucket.current(&app_id(&d)).unwrap().unwrap();
    assert_eq!(live.assets, site_sha);
    let (_, versions) = api.get("/v1/apps/site/versions", &bob).await;
    assert_eq!(versions[0]["assets"].as_str(), Some(site_sha.as_str()));

    // A static site: files and no build. Without files there's nothing to serve.
    let (s, e) = api.send(Method::POST, "/v1/apps/blog/deploys", &bob, json!({})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{e}");
    let body = json!({ "assets": site_sha, "settings": "spa = true\n" });
    let (s, d) = api.send(Method::POST, "/v1/apps/blog/deploys", &bob, body).await;
    assert_eq!(s, StatusCode::CREATED, "{d}");
    let live = api.bucket.current(&app_id(&d)).unwrap().unwrap();
    assert!(live.is_static() && live.spa, "{live:?}");
    let (_, versions) = api.get("/v1/apps/blog/versions", &bob).await;
    assert_eq!((versions[0]["build"].as_str(), versions[0]["spa"].as_bool()), (Some(""), Some(true)));
}

/// `v` with the string `from` (an app's label in a node's report) as `to`
/// (its id), everywhere: values and keys.
fn rename(v: Value, from: &str, to: &str) -> Value {
    serde_json::from_str(&v.to_string().replace(&format!("\"{from}\""), &format!("\"{to}\""))).unwrap()
}

/// The id of the app a deploy made or changed: `site-k3f9x2`.
fn app_id(deployed: &Value) -> String {
    deployed["app"].as_str().expect("a deploy result").to_string()
}

/// A bundle of native libraries, packed as `dod deploy` packs `lib/`.
fn libs_bundle(files: &[(&str, &[u8])]) -> (Vec<u8>, String) {
    let dir = tempfile::tempdir().unwrap();
    for (path, body) in files {
        let p = dir.path().join("lib").join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    let out = dir.path().join("lib.tar");
    store::assets::pack_with(&dir.path().join("lib"), &out, &store::assets::LIBS).unwrap();
    let data = std::fs::read(out).unwrap();
    let sha = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    (data, sha)
}

#[tokio::test]
async fn deploy_with_native_libraries() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let carol = api.user(&admin, "carol@example.com").await;
    let (v1, sha1) = snapshot("one");
    api.upload("bob", &bob, &sha1, &v1).await;
    let (libs, libs_sha) = libs_bundle(&[("libsqlite3.so", b"\x7fELF sqlite"), ("linux-x64-librust_http.so", b"\x7fELF http")]);
    let put = |team: &'static str, token: String, sha: String, data: Vec<u8>| {
        let api = &api;
        async move {
            let path = format!("/v1/teams/{team}/libs/{sha}");
            api.call(Method::PUT, &path, Some(&token), Body::from(data), "application/x-tar").await
        }
    };

    // Checked like static files: the hash, the team, and what's inside.
    assert_eq!(put("bob", bob.clone(), sha1.clone(), libs.clone()).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(put("bob", carol.clone(), libs_sha.clone(), libs.clone()).await.0, StatusCode::NOT_FOUND);
    let junk = b"not a tar at all, just text".repeat(40);
    let junk_sha: String = Sha256::digest(&junk).iter().map(|b| format!("{b:02x}")).collect();
    let (s, e) = put("bob", bob.clone(), junk_sha, junk).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{e}");
    assert!(e["error"].as_str().unwrap().starts_with("bad native libraries"), "{e}");

    let path = format!("/v1/teams/bob/libs/{libs_sha}");
    assert_eq!(api.get(&path, &bob).await.0, StatusCode::NOT_FOUND);
    let (s, l) = put("bob", bob.clone(), libs_sha.clone(), libs.clone()).await;
    assert_eq!((s, l["files"].as_i64()), (StatusCode::OK, Some(2)), "{l}");
    assert_eq!(api.get(&path, &bob).await.0, StatusCode::OK);
    assert!(api.bucket.has_libs(&libs_sha).unwrap());
    assert!(!api.bucket.has_assets(&libs_sha).unwrap(), "not served as static files");

    // Carol can't load bob's libraries, even knowing their hash.
    api.upload("carol", &carol, &sha1, &v1).await;
    let (s, _) = api.send(Method::POST, "/v1/apps/shop/deploys", &carol, json!({ "build": sha1, "libs": libs_sha })).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    let (s, d) = api.send(Method::POST, "/v1/apps/ffi/deploys", &bob, json!({ "build": sha1, "libs": libs_sha })).await;
    assert_eq!(s, StatusCode::CREATED, "{d}");
    let live = api.bucket.current(&app_id(&d)).unwrap().unwrap();
    assert_eq!((live.libs.as_str(), live.libs_size), (libs_sha.as_str(), libs.len() as u64));
    let (_, versions) = api.get("/v1/apps/ffi/versions", &bob).await;
    assert_eq!(versions[0]["libs"].as_str(), Some(libs_sha.as_str()));
}

#[tokio::test]
async fn tokens_sign_in() {
    let (api, admin) = setup(1 << 20).await;
    let (s, v) = api.call(Method::GET, "/v1/me", None, Body::empty(), "").await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::UNAUTHORIZED, Some("unauthorized")));
    let (s, _) = api.get("/v1/me", "dod_not-a-real-token").await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    let (s, me) = api.get("/v1/me", &admin).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(me["email"], "admin@example.com");
    assert_eq!(me["teams"][0], json!({ "name": "admin", "role": "owner" }));

    // Only admins add users; emails are unique.
    let bob = api.user(&admin, "Bob@Example.com").await;
    let (s, _) = api.send(Method::POST, "/v1/users", &bob, json!({ "email": "eve@example.com" })).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = api.send(Method::POST, "/v1/users", &admin, json!({ "email": "bob@example.com" })).await;
    assert_eq!(s, StatusCode::CONFLICT);

    // A new token works until it's revoked; the list never shows tokens.
    let (s, created) = api.send(Method::POST, "/v1/tokens", &bob, json!({ "name": "ci" })).await;
    assert_eq!(s, StatusCode::CREATED);
    let ci = created["token"].as_str().unwrap().to_string();
    assert_eq!(api.get("/v1/me", &ci).await.1["email"], "bob@example.com");
    let (_, list) = api.get("/v1/tokens", &bob).await;
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert!(!list.to_string().contains(&ci));
    let id = created["id"].as_i64().unwrap();
    let (s, _) = api.call(Method::DELETE, &format!("/v1/tokens/{id}"), Some(&ci), Body::empty(), "").await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(api.get("/v1/me", &ci).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_deploy_cannot_ask_for_more_than_the_server_allows() {
    let dir = tempfile::tempdir().unwrap();
    let bucket = Bucket::new(Arc::new(FsStore::open(&dir.path().join("bucket")).unwrap()));
    let db = api::db::open("sqlite::memory:").await.unwrap();
    let master = api::secrets::crypto::MasterKey::from_hex(&"5e".repeat(32)).unwrap();
    let state = AppState::new(db, bucket.clone(), master, dir.path().to_path_buf(), 1 << 20, "http://deploy.test", None)
        .with_maximums(None, store::settings::Maximums { memory: Some(256 << 20), ..Default::default() });
    let admin = first_admin(&state).await;
    let api = Api { tokens: state.tokens.clone(), apps: state.apps.clone(), router: api::app::router(state), bucket, _dir: dir };
    let (build, sha) = snapshot("one");
    assert_eq!(api.upload("admin", &admin, &sha, &build).await.0, StatusCode::OK);
    let deploy = |memory: &str| json!({ "build": sha, "settings": format!("memory = \"{memory}\"\n") });
    for more in ["none", "257MB"] {
        let (s, v) = api.send(Method::POST, "/v1/apps/hello/deploys", &admin, deploy(more)).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert!(v["error"].as_str().unwrap().contains("at most \"256MB\""), "{v}");
    }
    let (s, v) = api.send(Method::POST, "/v1/apps/hello/deploys", &admin, deploy("256MB")).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
}

#[tokio::test]
async fn deploy_through_the_api() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let carol = api.user(&admin, "carol@example.com").await;
    let (v1, sha1) = snapshot("one");
    let (v2, sha2) = snapshot("two");

    // Uploads are checked: hash, format, and the team must be yours.
    assert_eq!(api.upload("bob", &bob, &sha2, &v1).await.0, StatusCode::BAD_REQUEST);
    let text = b"void main() {}";
    let text_sha: String = Sha256::digest(text).iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(api.upload("bob", &bob, &text_sha, text).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(api.upload("bob", &carol, &sha1, &v1).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.get(&format!("/v1/teams/bob/builds/{sha1}"), &bob).await.0, StatusCode::NOT_FOUND);
    let (s, b) = api.upload("bob", &bob, &sha1, &v1).await;
    assert_eq!((s, b["target"].as_str()), (StatusCode::OK, Some("linux-x64")));
    assert_eq!(api.get(&format!("/v1/teams/bob/builds/{sha1}"), &bob).await.0, StatusCode::OK);
    assert!(api.bucket.has_build(&sha1).unwrap());

    // Carol can't deploy bob's build, even knowing its hash.
    let (s, _) = api.send(Method::POST, "/v1/apps/hello/deploys", &carol, json!({ "build": sha1 })).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    let settings = "memory = \"64MB\"\n[env]\nAPI_KEY = \"s3cret-value\"\n";
    let (s, d1) = api.send(Method::POST, "/v1/apps/hello/deploys", &bob, json!({ "build": sha1, "settings": settings })).await;
    assert_eq!(s, StatusCode::CREATED, "{d1}");
    assert_eq!((d1["team"].as_str(), d1["created"].as_bool()), (Some("bob"), Some(true)));
    // A new app's id is its label and a random suffix: its address.
    let hello = d1["app"].as_str().unwrap().to_string();
    assert!(hello.starts_with("hello-") && hello.len() == "hello-".len() + 6, "{hello}");
    assert_eq!(d1["label"].as_str(), Some("hello"));
    assert_eq!(d1["url"].as_str(), Some(format!("https://{hello}.apps.test").as_str()));
    assert_eq!(api.bucket.current(&hello).unwrap().unwrap().target, "linux-x64");

    // Carol's team can have a hello too, at another address; bob's stays his.
    api.upload("carol", &carol, &sha2, &v2).await;
    let (s, c) = api.send(Method::POST, "/v1/apps/hello/deploys", &carol, json!({ "build": sha2 })).await;
    assert_eq!(s, StatusCode::CREATED, "{c}");
    assert_ne!(c["app"].as_str(), Some(hello.as_str()));
    assert_eq!(api.get(&format!("/v1/apps/{hello}"), &carol).await.0, StatusCode::NOT_FOUND);
    let (s, _) = api.send(Method::POST, &format!("/v1/apps/{hello}/deploys"), &carol, json!({ "build": sha2 })).await;
    assert_eq!(s, StatusCode::CREATED, "an id that isn't hers is a label to her: a new app");
    assert_eq!(api.get("/v1/apps/hello", &carol).await.1["name"], c["app"]);
    assert_eq!(api.get("/v1/apps/hello", &bob).await.1["name"].as_str(), Some(hello.as_str()));

    std::thread::sleep(std::time::Duration::from_millis(1100)); // versions sort by second
    api.upload("bob", &bob, &sha2, &v2).await;
    let (s, d2) = api.send(Method::POST, "/v1/apps/hello/deploys", &bob, json!({ "build": sha2 })).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(d2["previous"], d1["version"]);

    // Versions show env names, never values.
    let (_, versions) = api.get("/v1/apps/hello/versions", &bob).await;
    assert_eq!(versions.as_array().unwrap().len(), 2);
    assert_eq!(versions[0]["live"], true);
    assert_eq!(versions[1]["settings"], json!({ "limits": ["memory"], "env": ["API_KEY"], "kv": [], "durable_objects": [], "queues": [], "cron": [] }));
    assert!(!versions.to_string().contains("s3cret"));

    let (s, r) = api.send(Method::POST, "/v1/apps/hello/rollback", &bob, json!({})).await;
    assert_eq!((s, &r["version"]), (StatusCode::OK, &d1["version"]));
    let (s, _) = api.call(Method::DELETE, "/v1/apps/hello/live", Some(&bob), Body::empty(), "").await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(api.bucket.current(&hello).unwrap().is_none());
    assert_eq!(api.get("/v1/apps/hello", &bob).await.1["live"], Value::Null);

    let (_, events) = api.get("/v1/apps/hello/events", &bob).await;
    let actions: Vec<_> = events.as_array().unwrap().iter().map(|e| e["action"].as_str().unwrap()).collect();
    assert_eq!(actions, ["remove", "rollback", "deploy", "deploy"]);
    assert_eq!(events[0]["by"], "bob@example.com");

    // Bad settings are refused before anything is written.
    let (s, e) = api.send(Method::POST, "/v1/apps/hello/deploys", &bob, json!({ "build": sha2, "settings": "memroy = 1" })).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(e["error"].as_str().unwrap().contains("memroy"));
}

#[tokio::test]
async fn teams_and_limits() {
    let (api, admin) = setup(16).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let carol = api.user(&admin, "carol@example.com").await;

    let (s, _) = api.send(Method::POST, "/v1/teams", &bob, json!({ "name": "acme" })).await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, _) = api.send(Method::POST, "/v1/teams/acme/members", &carol, json!({ "email": "carol@example.com" })).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, m) = api.send(Method::POST, "/v1/teams/acme/members", &bob, json!({ "email": "carol@example.com" })).await;
    assert_eq!((s, &m["pending"]), (StatusCode::OK, &json!(true)));
    assert_eq!(api.send(Method::POST, "/v1/team-invitations/acme", &carol, json!({})).await.0, StatusCode::OK);
    let (_, members) = api.get("/v1/teams/acme/members", &carol).await;
    assert_eq!(members.as_array().unwrap().len(), 2);
    // Members can't manage members; the last owner can't leave.
    let (s, _) = api.send(Method::POST, "/v1/teams/acme/members", &carol, json!({ "email": "admin@example.com" })).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = api.call(Method::DELETE, "/v1/teams/acme/members/bob@example.com", Some(&bob), Body::empty(), "").await;
    assert_eq!(s, StatusCode::CONFLICT);

    // With two teams, a first deploy has to say which.
    let (small, sha) = snapshot("1234567");
    api.upload("acme", &bob, &sha, &small).await;
    let (s, e) = api.send(Method::POST, "/v1/apps/web/deploys", &bob, json!({ "build": sha })).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(e["error"].as_str().unwrap().contains("--team"));
    let (s, acme_web) = api.send(Method::POST, "/v1/apps/web/deploys", &bob, json!({ "build": sha, "team": "acme" })).await;
    assert_eq!(s, StatusCode::CREATED);
    // Carol is in acme too, so she sees it.
    assert_eq!(api.get("/v1/apps", &carol).await.1[0]["label"], "web");

    // Bob's own team can have a web too. Then "web" alone is ambiguous to
    // him, but not with the team, or by id.
    api.upload("bob", &bob, &sha, &small).await;
    let (s, bob_web) = api.send(Method::POST, "/v1/apps/web/deploys", &bob, json!({ "build": sha, "team": "bob" })).await;
    assert_eq!((s, bob_web["created"].as_bool()), (StatusCode::CREATED, Some(true)), "{bob_web}");
    assert_ne!(app_id(&bob_web), app_id(&acme_web));
    let (s, e) = api.get("/v1/apps/web", &bob).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(e["error"].as_str().unwrap().contains(&app_id(&acme_web)), "{e}");
    let (s, again) = api.send(Method::POST, "/v1/apps/web/deploys", &bob, json!({ "build": sha, "team": "acme" })).await;
    assert_eq!((s, again["app"].clone()), (StatusCode::CREATED, acme_web["app"].clone()));
    let path = format!("/v1/apps/{}/deploys", app_id(&acme_web));
    let (s, again) = api.send(Method::POST, &path, &bob, json!({ "build": sha, "team": "acme" })).await;
    assert_eq!((s, again["app"].clone()), (StatusCode::CREATED, acme_web["app"].clone()), "an id in that team");
    assert_eq!(api.get(&format!("/v1/apps/{}", app_id(&bob_web)), &carol).await.0, StatusCode::NOT_FOUND);

    let (big, sha) = snapshot("this one is over sixteen bytes");
    assert_eq!(api.upload("acme", &bob, &sha, &big).await.0, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn env_is_write_only() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let carol = api.user(&admin, "carol@example.com").await;
    let (s, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "eu-1", "allow_http": true })).await;
    assert_eq!(s, StatusCode::CREATED);
    let node = n["token"].as_str().unwrap().to_string();
    assert!(node.starts_with("dodn_"));
    assert_eq!(api.send(Method::POST, "/v1/nodes", &bob, json!({ "name": "x" })).await.0, StatusCode::FORBIDDEN);

    // Env can be set before the first deploy: that claims the name.
    let (s, e) = api.patch("/v1/apps/hello/env", &bob, json!({ "set": { "DB_PASSWORD": "hunter2", "LOG": "debug" } })).await;
    assert_eq!(s, StatusCode::OK, "{e}");
    assert_eq!((e["revision"].as_i64(), e["restarting"].as_bool()), (Some(1), Some(false)));
    assert!(!e.to_string().contains("hunter2"));
    let hello = e["app"].as_str().unwrap().to_string();
    assert!(hello.starts_with("hello-"), "{hello}");
    let (s, list) = api.get("/v1/apps/hello/env", &bob).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list[0]["name"], "DB_PASSWORD");
    assert_eq!(list[0]["updated_by"], "bob@example.com");
    assert!(!list.to_string().contains("hunter2"));

    // Not readable by other teams, by user tokens on the node route, or by
    // node tokens on user routes.
    assert_eq!(api.get(&format!("/v1/apps/{hello}/env"), &carol).await.0, StatusCode::NOT_FOUND);
    // Her own hello is another app.
    let (s, c) = api.patch("/v1/apps/hello/env", &carol, json!({ "set": { "X": "y" } })).await;
    assert_eq!(s, StatusCode::OK);
    assert_ne!(c["app"].as_str(), Some(hello.as_str()));
    assert_eq!(api.get(&format!("/v1/node/apps/{hello}/env"), &bob).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(api.get(&format!("/v1/node/apps/{hello}/env"), &admin).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(api.get("/v1/apps/hello/env", &node).await.0, StatusCode::UNAUTHORIZED);

    // The node gets the values, by the app's id.
    let (s, v) = api.get(&format!("/v1/node/apps/{hello}/env"), &node).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v, json!({ "app": hello, "revision": 1, "env": { "DB_PASSWORD": "hunter2", "LOG": "debug" } }));

    // Deploying writes the revision to the bucket; a change bumps it there.
    let (data, sha) = snapshot("one");
    api.upload("bob", &bob, &sha, &data).await;
    let (s, _) = api.send(Method::POST, "/v1/apps/hello/deploys", &bob, json!({ "build": sha })).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(api.bucket.current(&hello).unwrap().unwrap().secrets, 1);
    let (_, e) = api.patch("/v1/apps/hello/env", &bob, json!({ "set": { "DB_PASSWORD": "new" }, "unset": ["LOG", "NOPE"] })).await;
    assert_eq!((e["revision"].as_i64(), e["restarting"].as_bool()), (Some(2), Some(true)));
    assert_eq!(e["not_set"], json!(["NOPE"]));
    let live = api.bucket.current(&hello).unwrap().unwrap();
    assert_eq!(live.secrets, 2);
    assert!(!serde_json::to_string(&live).unwrap().contains("new"), "values never reach the bucket");
    assert_eq!(api.get(&format!("/v1/node/apps/{hello}/env"), &node).await.1["env"], json!({ "DB_PASSWORD": "new" }));

    // Unsetting only names that aren't set changes nothing: no restart.
    let (_, e) = api.patch("/v1/apps/hello/env", &bob, json!({ "unset": ["NOPE"] })).await;
    assert_eq!((e["revision"].as_i64(), e["restarting"].as_bool()), (Some(2), Some(false)));

    // Bad names and reserved ones are refused; nothing changes.
    for bad in [json!({ "set": { "PATH": "/x" } }), json!({ "set": { "1X": "y" } }), json!({}), json!({ "set": { "A": "1" }, "unset": ["A"] })] {
        assert_eq!(api.patch("/v1/apps/hello/env", &bob, bad).await.0, StatusCode::BAD_REQUEST);
    }
    assert_eq!(api.bucket.current(&hello).unwrap().unwrap().secrets, 2);

    // A removed node can't fetch anymore.
    let (s, _) = api.call(Method::DELETE, "/v1/nodes/eu-1", Some(&admin), Body::empty(), "").await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(api.get(&format!("/v1/node/apps/{hello}/env"), &node).await.0, StatusCode::UNAUTHORIZED);

    let (_, events) = api.get("/v1/apps/hello/events", &bob).await;
    assert_eq!(events[0]["detail"], "set DB_PASSWORD, unset LOG");
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn header(h: &axum::http::HeaderMap, name: &str) -> String {
    h.get(name).map(|v| v.to_str().unwrap().to_string()).unwrap_or_default()
}

/// `dod_session=...` from a Set-Cookie.
fn session_cookie(h: &axum::http::HeaderMap) -> String {
    header(h, "set-cookie").split(';').next().unwrap().to_string()
}

fn between<'a>(s: &'a str, a: &str, b: &str) -> &'a str {
    let i = s.find(a).unwrap_or_else(|| panic!("no {a:?} in {s}")) + a.len();
    &s[i..i + s[i..].find(b).unwrap()]
}

#[tokio::test]
async fn browser_login() {
    use base64::Engine;
    let (api, admin) = setup(1 << 20).await;

    // An admin adds bob; bob sets a password from the invite link.
    let (s, created) = api.send(Method::POST, "/v1/users", &admin, json!({ "email": "bob@example.com" })).await;
    assert_eq!(s, StatusCode::CREATED);
    let url = created["setup_url"].as_str().unwrap();
    assert!(url.starts_with("http://deploy.test/setup?code="));
    let code = url.split("code=").nth(1).unwrap();
    let (s, _, html) = api.web(Method::GET, &format!("/setup?code={code}"), None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(html.contains("bob@example.com"));
    let (s, _, html) = api.web(Method::POST, "/setup", None, Some(&format!("code={code}&password=short&confirm=short"))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(html.contains("at least 10"));
    let form = format!("code={code}&password=correct+horse+battery&confirm=correct+horse+battery");
    let (s, h, _) = api.web(Method::POST, "/setup", None, Some(&form)).await;
    assert_eq!((s, header(&h, "location").as_str()), (StatusCode::SEE_OTHER, "/?ok=password"));
    // The link works once.
    assert_eq!(api.web(Method::POST, "/setup", None, Some(&form)).await.0, StatusCode::NOT_FOUND);

    // `dod login` opens /oauth/authorize; signed out, that goes to sign-in first.
    let verifier = "a-long-random-verifier-made-by-dod-login-0123456789";
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let redirect = "http://127.0.0.1:53682/callback";
    let authorize = format!(
        "/oauth/authorize?response_type=code&client_id=dod&redirect_uri={}&state=xyz&code_challenge={challenge}\
         &code_challenge_method=S256&scope={}&device=bobs-laptop",
        enc(redirect),
        enc("apps:read apps:deploy env:write admin")
    );
    let (s, h, _) = api.web(Method::GET, &authorize, None, None).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let next = header(&h, "location");
    assert!(next.starts_with("/login?next=%2Foauth%2Fauthorize"));
    let (s, _, html) = api.web(Method::POST, "/login", None, Some("email=bob%40example.com&password=wrong&next=%2F")).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert!(html.contains("Wrong email or password"));
    let back = next.split("next=").nth(1).unwrap();
    let (s, h, _) = api.web(Method::POST, "/login", None, Some(&format!("email=bob%40example.com&password=correct+horse+battery&next={back}"))).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert!(header(&h, "location").starts_with("/oauth/authorize?"));
    let cookie = session_cookie(&h);
    assert!(header(&h, "set-cookie").contains("HttpOnly"));
    // An offsite `next` goes home instead.
    let (_, h, _) = api.web(Method::POST, "/login", None, Some("email=bob%40example.com&password=correct+horse+battery&next=%2F%2Fevil.com")).await;
    assert_eq!(header(&h, "location"), "/");
    for away in ["%2F%09%2Fevil.com", "%2F%0A%2Fevil.com", "%2F%5Cevil.com"] {
        let form = format!("email=bob%40example.com&password=correct+horse+battery&next={away}");
        let (s, h, _) = api.web(Method::POST, "/login", None, Some(&form)).await;
        assert_eq!((s, header(&h, "location").as_str()), (StatusCode::SEE_OTHER, "/"), "{away}");
    }
    // An email longer than any is refused like a wrong password, uncounted.
    let long = format!("email={}%40example.com&password=x", "a".repeat(300));
    for _ in 0..12 {
        assert_eq!(api.web(Method::POST, "/login", None, Some(&long)).await.0, StatusCode::UNAUTHORIZED);
    }

    // The consent page: what dod asks for, minus admin (bob isn't one).
    let (s, h, html) = api.web(Method::GET, &authorize, Some(&cookie), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(header(&h, "x-frame-options"), "DENY");
    assert!(html.contains("bobs-laptop") && html.contains("Upload builds, deploy"));
    assert!(!html.contains("Administer"));
    let csrf = between(&html, "name=csrf value=\"", "\"");
    let consent = |csrf: &str, decision: &str| {
        format!(
            "response_type=code&client_id=dod&redirect_uri={}&state=xyz&code_challenge={challenge}&code_challenge_method=S256\
             &scope={}&device=bobs-laptop&csrf={csrf}&decision={decision}",
            enc(redirect),
            enc("apps:read apps:deploy env:write")
        )
    };
    assert_eq!(api.web(Method::POST, "/oauth/authorize", Some(&cookie), Some(&consent("forged", "allow"))).await.0, StatusCode::FORBIDDEN);
    let (s, h, _) = api.web(Method::POST, "/oauth/authorize", Some(&cookie), Some(&consent(csrf, "deny"))).await;
    assert_eq!((s, header(&h, "location")), (StatusCode::SEE_OTHER, format!("{redirect}?error=access_denied&state=xyz")));
    let (s, h, _) = api.web(Method::POST, "/oauth/authorize", Some(&cookie), Some(&consent(csrf, "allow"))).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let to = header(&h, "location");
    assert!(to.starts_with(&format!("{redirect}?code=")) && to.ends_with("&state=xyz"));
    let code = between(&to, "code=", "&");

    // The code is worth nothing without the verifier, and works once.
    let token_form = |code: &str, verifier: &str| {
        format!("grant_type=authorization_code&code={code}&code_verifier={verifier}&redirect_uri={}&client_id=dod", enc(redirect))
    };
    let post_token = |form: String| {
        let api = &api;
        async move { api.call(Method::POST, "/oauth/token", None, Body::from(form), "application/x-www-form-urlencoded").await }
    };
    assert_eq!(post_token(token_form(code, "wrong-verifier")).await.0, StatusCode::BAD_REQUEST);
    let (s, t) = post_token(token_form(code, verifier)).await;
    assert_eq!(s, StatusCode::OK, "{t}");
    assert_eq!((t["email"].as_str(), t["scope"].as_str()), (Some("bob@example.com"), Some("apps:read apps:deploy env:write")));
    let bob = t["access_token"].as_str().unwrap().to_string();
    assert_eq!(post_token(token_form(code, verifier)).await.0, StatusCode::BAD_REQUEST, "replay");

    // The token can do what was approved, and nothing else.
    let (_, me) = api.get("/v1/me", &bob).await;
    assert_eq!(me["scopes"], json!(["apps:read", "apps:deploy", "env:write"]));
    assert_eq!(api.get("/v1/apps", &bob).await.0, StatusCode::OK);
    let (s, e) = api.send(Method::POST, "/v1/teams", &bob, json!({ "name": "acme" })).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert!(e["error"].as_str().unwrap().contains("teams:write"));
    assert_eq!(api.send(Method::POST, "/v1/tokens", &bob, json!({ "name": "x" })).await.0, StatusCode::FORBIDDEN);
    let (_, tokens) = api.get("/v1/tokens", &bob).await;
    assert!(tokens.as_array().unwrap().iter().any(|t| t["name"] == "dod on bobs-laptop" && t["current"] == true));

    // Asking for nothing the account can give is refused, not taken for
    // everything: when the page opens, and when its form comes back.
    let asked = enc("apps:read apps:deploy env:write admin");
    for nothing in [",", "admin"] {
        let (s, _, html) = api.web(Method::GET, &authorize.replace(&asked, &enc(nothing)), Some(&cookie), None).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{nothing}: {html}");
    }
    let (s, _, html) = api.web(Method::GET, &authorize.replace(&asked, ""), Some(&cookie), None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(html.contains("Upload builds, deploy") && !html.contains("Administer"), "all of them, and it says so");
    let form = consent(csrf, "allow");
    for nothing in ["", ",", "admin"] {
        let form = form.replace(&enc("apps:read apps:deploy env:write"), &enc(nothing));
        let (s, h, _) = api.web(Method::POST, "/oauth/authorize", Some(&cookie), Some(&form)).await;
        assert_eq!((s, header(&h, "location").as_str()), (StatusCode::BAD_REQUEST, ""), "{nothing:?}");
    }

    // Broken requests get an error page, never a redirect.
    let bad = authorize.replace(&enc(redirect), &enc("https://evil.com/callback"));
    let (s, h, _) = api.web(Method::GET, &bad, Some(&cookie), None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(header(&h, "location").is_empty());

    // dod logout revokes the token itself (no scope needed).
    let (s, _) = api.call(Method::DELETE, "/v1/tokens/current", Some(&bob), Body::empty(), "").await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(api.get("/v1/me", &bob).await.0, StatusCode::UNAUTHORIZED);

    // A token never gets more than the one that made it.
    let (_, t) = api.send(Method::POST, "/v1/tokens", &admin, json!({ "name": "ci", "scopes": "apps:read" })).await;
    let ci = t["token"].as_str().unwrap().to_string();
    let (s, _) = api.send(Method::POST, "/v1/teams", &ci, json!({ "name": "nope" })).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}

/// A console request with the session cookie; `console` adds the header a
/// request that changes something needs. (status, set-cookie, body).
async fn console(api: &Api, method: Method, path: &str, cookie: Option<&str>, console: bool, body: Option<Value>) -> (StatusCode, Option<String>, Value) {
    let mut req = Request::builder().method(method).uri(path).header("content-type", "application/json");
    if let Some(c) = cookie {
        req = req.header("cookie", c);
    }
    if console {
        req = req.header("x-dod-console", "1");
    }
    let body = body.map_or(Body::empty(), |b| Body::from(b.to_string()));
    let resp = api.router.clone().oneshot(req.body(body).unwrap()).await.unwrap();
    let status = resp.status();
    let set = resp.headers().get("set-cookie").map(|v| v.to_str().unwrap().split(';').next().unwrap().to_string());
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, set, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn console_session() {
    let (api, admin) = setup(1 << 20).await;
    let (s, created) = api.send(Method::POST, "/v1/users", &admin, json!({ "email": "dana@example.com" })).await;
    assert_eq!(s, StatusCode::CREATED, "{created}");
    let code = created["setup_url"].as_str().unwrap().split("code=").nth(1).unwrap().to_string();

    // The invite: who it's for, a weak password refused, then signed in.
    let (s, _, v) = console(&api, Method::GET, &format!("/v1/invites/{code}"), None, false, None).await;
    assert_eq!((s, v["email"].as_str()), (StatusCode::OK, Some("dana@example.com")));
    let path = format!("/v1/invites/{code}");
    let (s, _, _) = console(&api, Method::POST, &path, None, false, Some(json!({ "password": "short" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let pw = "correct horse battery staple";
    let (s, cookie, _) = console(&api, Method::POST, &path, None, false, Some(json!({ "password": pw }))).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let cookie = cookie.expect("a session cookie");
    let (s, _, _) = console(&api, Method::GET, &path, None, false, None).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "an invite works once");

    // The cookie signs requests in; a change also needs the console header.
    let (s, _, me) = console(&api, Method::GET, "/v1/me", Some(&cookie), false, None).await;
    assert_eq!((s, me["email"].as_str()), (StatusCode::OK, Some("dana@example.com")));
    assert!(!me["scopes"].as_array().unwrap().contains(&json!("admin")), "{me}");
    let new_token = Some(json!({ "name": "ci" }));
    let (s, _, _) = console(&api, Method::POST, "/v1/tokens", Some(&cookie), false, new_token.clone()).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "no x-dod-console header");
    let (s, _, _) = console(&api, Method::POST, "/v1/tokens", Some(&cookie), true, new_token).await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, _, _) = console(&api, Method::DELETE, "/v1/tokens/current", Some(&cookie), true, None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "a session is not a token");

    // Sign out ends the session; sign in again with the password.
    let (s, cleared, _) = console(&api, Method::DELETE, "/v1/session", Some(&cookie), true, None).await;
    assert_eq!((s, cleared.as_deref()), (StatusCode::NO_CONTENT, Some("dod_session=")));
    let (s, _, _) = console(&api, Method::GET, "/v1/me", Some(&cookie), false, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let wrong = Some(json!({ "email": "dana@example.com", "password": "not the password" }));
    assert_eq!(console(&api, Method::POST, "/v1/session", None, false, wrong).await.0, StatusCode::UNAUTHORIZED);
    let right = Some(json!({ "email": "Dana@Example.com", "password": pw }));
    let (s, cookie, _) = console(&api, Method::POST, "/v1/session", None, false, right).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, me) = console(&api, Method::GET, "/v1/me", Some(&cookie.unwrap()), false, None).await;
    assert_eq!((s, me["email"].as_str()), (StatusCode::OK, Some("dana@example.com")));

    // Guessing: after 10 failures the account is refused, even the right
    // password, without checking it.
    for _ in 0..10 {
        let wrong = Some(json!({ "email": "dana@example.com", "password": "guess" }));
        assert_eq!(console(&api, Method::POST, "/v1/session", None, false, wrong).await.0, StatusCode::UNAUTHORIZED);
    }
    let right = Some(json!({ "email": "dana@example.com", "password": pw }));
    let (s, _, body) = console(&api, Method::POST, "/v1/session", None, false, right).await;
    assert_eq!((s, body["code"].as_str()), (StatusCode::TOO_MANY_REQUESTS, Some("too_many")));
}

#[tokio::test]
async fn app_list_shows_only_your_teams() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (v1, sha1) = snapshot("mine");
    let (v2, sha2) = snapshot("bobs");
    api.upload("admin", &admin, &sha1, &v1).await;
    api.upload("bob", &bob, &sha2, &v2).await;
    assert_eq!(api.send(Method::POST, "/v1/apps/mine/deploys", &admin, json!({ "build": sha1 })).await.0, StatusCode::CREATED);
    let (s, bobs) = api.send(Method::POST, "/v1/apps/bobs/deploys", &bob, json!({ "build": sha2 })).await;
    assert_eq!(s, StatusCode::CREATED);
    let labels = |v: Value| v.as_array().unwrap().iter().map(|a| a["label"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(labels(api.get("/v1/apps", &admin).await.1), ["mine"], "an admin's list is their own too");
    assert_eq!(labels(api.get("/v1/apps", &bob).await.1), ["bobs"]);
    let path = format!("/v1/apps/{}", app_id(&bobs));
    assert_eq!(api.get(&path, &admin).await.0, StatusCode::OK, "an admin can still open it by its id");
    assert_eq!(api.get("/v1/apps/bobs", &admin).await.0, StatusCode::NOT_FOUND, "labels are per team");
}

#[tokio::test]
async fn adopt_apps_deployed_straight_to_the_bucket() {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.path().join("bucket")).unwrap());
    let bucket = Bucket::new(store);
    let (data, _) = snapshot("old");
    let aot = dir.path().join("old.aot");
    std::fs::write(&aot, &data).unwrap();
    bucket.deploy("old_app", &aot, "").unwrap();
    bucket.deploy("other_app", &aot, "").unwrap();

    let db = api::db::open("sqlite::memory:").await.unwrap();
    let master = api::secrets::crypto::MasterKey::from_hex(&"5e".repeat(32)).unwrap();
    let state = AppState::new(db, bucket, master, dir.path().to_path_buf(), 1 << 20, "http://deploy.test", None);
    let admin = first_admin(&state).await;
    state.users.create(None, CreateUser { email: "bob@example.com".into(), admin: false }).await.unwrap();

    assert!(state.apps.adopt("admin", vec!["nope".into()]).await.is_err(), "not in the bucket");
    assert_eq!(state.apps.adopt("admin", vec!["old_app".into()]).await.unwrap(), ["old_app"]);
    assert!(state.apps.adopt("bob", vec!["old_app".into()]).await.is_err(), "already admin's");
    assert_eq!(state.apps.adopt("admin", vec![]).await.unwrap(), ["other_app"], "the rest");
    assert!(state.apps.adopt("admin", vec![]).await.unwrap().is_empty());

    let router = api::app::router(state);
    let req = Request::get("/v1/apps").header("authorization", format!("Bearer {}", admin)).body(Body::empty()).unwrap();
    let resp = router.oneshot(req).await.unwrap();
    let v: Value = serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let names: Vec<_> = v.as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["old_app", "other_app"]);
}

#[tokio::test]
async fn nodes_report_what_runs_and_teams_see_it() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (v1, sha1) = snapshot("live");
    api.upload("bob", &bob, &sha1, &v1).await;
    let (s, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha1 })).await;
    assert_eq!(s, StatusCode::CREATED);
    // Nodes know apps by their ids.
    let shop = app_id(&d);
    let (s, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "node-1", "allow_http": true })).await;
    assert_eq!(s, StatusCode::CREATED, "{n}");
    let node = n["token"].as_str().unwrap().to_string();
    assert_eq!(api.get("/v1/apps/shop/live", &bob).await.1["state"], "unknown");

    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let minute = now / 60 * 60 - 60;
    let mut latency = vec![0; 14];
    (latency[0], latency[5]) = (95, 5);
    let report = rename(json!({
        "cores": 8, "idle_timeout_secs": 60,
        "apps": [{ "name": "shop", "state": "idle", "version": "abc", "pid": 42, "uptime_secs": 9,
                   "cpu_percent": 1.5, "mem_bytes": 30_000_000, "mem_limit_bytes": 512_000_000,
                   "in_flight": 0, "idle_secs": 12, "requests": 100, "starts": 1, "crashes": 3,
                   "crashing": { "in_a_row": 3, "why": "exited during startup", "wait_secs": 4 } }],
        "requests": { "shop": [{ "at": 1, "method": "GET", "path": "/a", "status": 200, "micros": 400, "note": "" }] },
        "minutes": [{ "app": "shop", "minute": minute, "requests": 100, "s2xx": 97, "s3xx": 0, "s4xx": 2, "s5xx": 1,
                      "cold_starts": 1, "cpu_micros": 5000, "cpu_samples": 10, "latency": latency,
                      "paths": { "/orders": 70, "/health": 30 }, "other_paths": 0,
                      "samples": 30, "cpu_centi_sum": 30 * 1250, "cpu_centi_max": 5000,
                      "mem_sum": 30 * 40_000_000i64, "mem_max": 60_000_000 }]
    }), "shop", &shop);
    assert_eq!(api.send(Method::POST, "/v1/node/report", &bob, report.clone()).await.0, StatusCode::UNAUTHORIZED);
    let (s, answer) = api.send(Method::POST, "/v1/node/report", &node, report).await;
    assert_eq!((s, answer["watch"].clone()), (StatusCode::OK, json!([])), "nobody watches live logs yet");

    let (s, live) = api.get("/v1/apps/shop/live", &bob).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((live["state"].as_str(), live["stops_in_secs"].as_u64()), (Some("idle"), Some(48)));
    assert_eq!(live["crashing"], json!({ "in_a_row": 3, "why": "exited during startup", "wait_secs": 4 }));
    assert_eq!(api.get("/v1/apps", &bob).await.1[0]["runtime"]["state"], "idle");

    let (s, stats) = api.get("/v1/apps/shop/stats?range=1h", &bob).await;
    assert_eq!(s, StatusCode::OK, "{stats}");
    let t = &stats["totals"];
    assert_eq!((t["requests"].as_i64(), t["s5xx"].as_i64(), t["p50_ms"].as_f64(), t["p99_ms"].as_f64()), (Some(100), Some(1), Some(1.0), Some(50.0)));
    assert_eq!(t["cpu_ms"].as_f64(), Some(0.5));
    // CPU and memory while it ran: average and peak.
    assert_eq!((t["cpu_percent"].as_f64(), t["cpu_peak_percent"].as_f64()), (Some(12.5), Some(50.0)));
    assert_eq!((t["mem_bytes"].as_i64(), t["mem_peak_bytes"].as_i64()), (Some(40_000_000), Some(60_000_000)));
    let with_usage: Vec<&Value> = stats["series"].as_array().unwrap().iter().filter(|p| !p["cpu_percent"].is_null()).collect();
    assert_eq!(with_usage.len(), 1, "only the minute it ran");
    assert_eq!(with_usage[0]["mem_bytes"], 40_000_000);
    assert_eq!(stats["series"].as_array().unwrap().len(), 60);
    assert_eq!(stats["series"].as_array().unwrap().iter().map(|p| p["requests"].as_i64().unwrap()).sum::<i64>(), 100);
    assert_eq!(stats["paths"][0], json!({ "path": "/orders", "requests": 70 }));
    assert_eq!(api.get("/v1/apps/shop/stats?range=1y", &bob).await.0, StatusCode::BAD_REQUEST);

    // Live logs: while bob's stream is open, the node is told to send shop's
    // requests, and they reach the stream. Closing it stops them.
    let req = Request::get("/v1/apps/shop/logs/live").header("authorization", format!("Bearer {bob}")).body(Body::empty()).unwrap();
    let resp = api.router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.headers()["content-type"], "text/event-stream");
    let mut body = resp.into_body();
    let line = rename(json!({ "cores": 8, "idle_timeout_secs": 60, "apps": [],
        "requests": { "shop": [{ "at": 2, "method": "POST", "path": "/orders", "status": 201, "micros": 900, "note": "cold start",
            "client_ip": "203.0.113.9", "http_version": "HTTP/1.1",
            "request_headers": [["user-agent", "curl/8"], ["authorization", "[hidden, 14 characters]"]],
            "response_headers": [["content-type", "application/json"]] }] } }), "shop", &shop);
    let (_, answer) = api.send(Method::POST, "/v1/node/report", &node, line).await;
    assert_eq!(answer["watch"], json!([shop]));
    let frame = tokio::time::timeout(std::time::Duration::from_secs(2), body.frame()).await.unwrap().unwrap().unwrap();
    let text = String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap();
    assert!(text.starts_with("event: request") && text.contains("\"path\":\"/orders\""), "{text}");
    assert!(text.contains("\"client_ip\":\"203.0.113.9\"") && text.contains("[\"user-agent\",\"curl/8\"]"), "{text}");
    drop(body);
    let quiet_report = || json!({ "cores": 8, "idle_timeout_secs": 60, "apps": [] });
    assert_eq!(api.send(Method::POST, "/v1/node/report", &node, quiet_report()).await.1["watch"], json!([]), "closed: stopped");

    // What the app printed, and what the node said about it.
    let line = |id: &str, kind: &str, text: &str| json!({ "id": id, "app": shop, "at": 5, "kind": kind, "text": text });
    let mut said = quiet_report();
    said["output"] = json!([line("o1", "start", "pid 7"), line("o2", "err", "Unhandled exception"), line("o3", "out", "bye")]);
    for _ in 0..2 {
        assert_eq!(api.send(Method::POST, "/v1/node/report", &node, said.clone()).await.0, StatusCode::OK);
    }
    let (s, page) = api.send(Method::GET, "/v1/apps/shop/output?limit=2", &bob, Value::Null).await;
    assert_eq!((s, &page["more"]), (StatusCode::OK, &json!(true)));
    assert_eq!((&page["lines"][0]["text"], &page["lines"][1]["text"]), (&json!("Unhandled exception"), &json!("bye")), "kept once");
    let after = format!("/v1/apps/shop/output?kind=problems&after={}", page["lines"][0]["seq"].as_i64().unwrap() - 1);
    let (_, page) = api.send(Method::GET, &after, &bob, Value::Null).await;
    assert_eq!((page["lines"].as_array().unwrap().len(), &page["lines"][0]["kind"]), (1, &json!("err")));
    let (reads, _) = token(&api, &bob, json!({ "name": "no data", "scopes": "apps:read" })).await;
    let (s, e) = api.send(Method::GET, "/v1/apps/shop/output", &reads, Value::Null).await;
    assert!(s == StatusCode::FORBIDDEN && e["error"].as_str().unwrap().contains("data:read"), "{e}");

    // Another team sees none of it.
    let carol = api.user(&admin, "carol@example.com").await;
    assert_eq!(api.get("/v1/apps/shop/live", &carol).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.get("/v1/apps/shop/stats", &carol).await.0, StatusCode::NOT_FOUND);
    let req = Request::get("/v1/apps/shop/logs/live").header("authorization", format!("Bearer {carol}")).body(Body::empty()).unwrap();
    assert_eq!(api.router.clone().oneshot(req).await.unwrap().status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn nodes_hear_about_deploys_rollbacks_and_removals() {
    let (api, admin) = setup(1 << 20).await;
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "node-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();
    let (s, first) = api.get("/v1/node/changes?wait=0", &node).await;
    assert_eq!((s, first["full"].as_bool()), (StatusCode::OK, Some(true)), "{first}");
    let epoch = first["epoch"].as_str().unwrap().to_string();
    let next = |seq: u64| format!("/v1/node/changes?epoch={epoch}&after={seq}&wait=0");
    let (_, quiet) = api.get(&next(0), &node).await;
    assert_eq!(quiet["apps"], json!([]));

    let (v1, sha1) = snapshot("feed1");
    let (v2, sha2) = snapshot("feed2");
    api.upload("admin", &admin, &sha1, &v1).await;
    api.upload("admin", &admin, &sha2, &v2).await;
    let (_, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &admin, json!({ "build": sha1 })).await;
    let shop = app_id(&d);
    let (_, c) = api.get(&next(0), &node).await;
    assert_eq!((c["apps"].clone(), c["full"].as_bool()), (json!([shop]), Some(false)));
    let seq = c["seq"].as_u64().unwrap();

    std::thread::sleep(std::time::Duration::from_millis(1100)); // versions sort by second
    api.send(Method::POST, "/v1/apps/shop/deploys", &admin, json!({ "build": sha2 })).await;
    api.send(Method::POST, "/v1/apps/shop/rollback", &admin, json!({})).await;
    assert_eq!(api.send(Method::DELETE, "/v1/apps/shop/live", &admin, json!({})).await.0, StatusCode::NO_CONTENT);
    let (_, c) = api.get(&next(seq), &node).await;
    assert_eq!((c["apps"].clone(), c["seq"].as_u64()), (json!([shop]), Some(seq + 3)), "three changes, one app");

    // People can't read the feed.
    assert_eq!(api.get("/v1/node/changes?wait=0", &admin).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_same_upload_twice_at_once_works() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (data, sha) = snapshot("twins");
    // When a dozen CI jobs upload one build at once, then all of them succeed
    let all = futures_util::future::join_all((0..12).map(|_| api.upload("bob", &bob, &sha, &data))).await;
    for (s, v) in all {
        assert!(s.is_success(), "{s} {v}");
        assert_eq!(v["sha256"], json!(sha), "{v}");
    }
    assert_eq!(api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await.0, StatusCode::CREATED);
}

#[tokio::test]
async fn a_failed_first_deploy_leaves_no_app() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (data, sha) = snapshot("half");
    api.upload("bob", &bob, &sha, &data).await;
    let build = format!("builds/{sha}.aot");
    // Given a first deploy that can't be published
    api.bucket.store.delete(&build).unwrap();
    assert_eq!(api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await.0, StatusCode::SERVICE_UNAVAILABLE);
    // Then there's no app, and the name is still free
    assert_eq!(api.get("/v1/apps", &bob).await.1, json!([]));
    api.bucket.store.put(&build, &data).unwrap();
    let (s, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await;
    assert_eq!((s, d["created"].clone()), (StatusCode::CREATED, json!(true)), "{d}");
}

#[tokio::test]
async fn data_outlives_going_offline_until_it_is_deleted() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let eve = api.user(&admin, "eve@example.com").await;
    let (data, sha) = snapshot("keeps");
    api.upload("bob", &bob, &sha, &data).await;
    let (_, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await;
    let shop = app_id(&d);
    let bucket = api.bucket.store.clone();
    let key = format!("kv/cells/{shop}/CACHE/owner.json");
    bucket.put(&key, b"{}").unwrap();
    let erase = format!("/v1/apps/{shop}/data");
    // Given a live app, when its data is to be deleted, then it's refused
    let (s, e) = api.send(Method::DELETE, &erase, &bob, json!({})).await;
    assert_eq!(s, StatusCode::CONFLICT, "{e}");
    // When it goes offline, then its data stays
    api.send(Method::DELETE, "/v1/apps/shop/live", &bob, json!({})).await;
    assert!(bucket.exists(&key).unwrap());
    // And only its team can delete it, with a token that may deploy
    assert_eq!(api.send(Method::DELETE, &erase, &eve, json!({})).await.0, StatusCode::NOT_FOUND);
    let (reads, _) = token(&api, &bob, json!({ "name": "reads", "scopes": "apps:read data:read" })).await;
    assert_eq!(api.send(Method::DELETE, &erase, &reads, json!({})).await.0, StatusCode::FORBIDDEN);
    assert!(bucket.exists(&key).unwrap());
    assert_eq!(api.send(Method::DELETE, "/v1/apps/shop/data", &bob, json!({})).await.0, StatusCode::NO_CONTENT);
    assert!(!bucket.exists(&key).unwrap());
    assert!(api.bucket.erased(&shop).unwrap(), "nodes delete their copies");
    // And it can come back
    assert_eq!(api.send(Method::POST, "/v1/apps/shop/rollback", &bob, json!({})).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_domain_goes_to_the_app_whose_code_is_in_dns() {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.path().join("bucket")).unwrap());
    let bucket = Bucket::new(store);
    let records = Arc::new(std::sync::Mutex::new(Vec::new()));
    let dns = api::app_domains::txt::Resolver::at(fake_dns::fake(records.clone(), false).await);
    let db = api::db::open("sqlite::memory:").await.unwrap();
    let master = api::secrets::crypto::MasterKey::from_hex(&"5e".repeat(32)).unwrap();
    let mut state = AppState::new(db, bucket.clone(), master, dir.path().to_path_buf(), 1 << 20, "http://deploy.test", store::url::AppUrls::parse("https://{app}.apps.test").ok());
    state.app_domains = state.app_domains.clone().with_dns(dns);
    let admin = first_admin(&state).await;
    let domains = state.domains.clone();
    let api = Api { tokens: state.tokens.clone(), apps: state.apps.clone(), router: api::app::router(state), bucket, _dir: dir };
    let (bob, eve) = (api.user(&admin, "bob@example.com").await, api.user(&admin, "eve@example.com").await);
    let mut ids = Vec::new();
    for (team, who) in [("bob", &bob), ("eve", &eve)] {
        let (data, sha) = snapshot(team);
        api.upload(team, who, &sha, &data).await;
        ids.push(app_id(&api.send(Method::POST, "/v1/apps/shop/deploys", who, json!({ "build": sha })).await.1));
    }
    let add = |who: &str, d: &str| { let (api, who, d) = (&api, who.to_string(), d.to_string()); async move { api.send(Method::POST, "/v1/apps/shop/domains", &who, json!({ "domain": d })).await } };
    let check = |who: &str| { let (api, who) = (&api, who.to_string()); async move { api.send(Method::POST, "/v1/apps/shop/domains/www.shop.com/check", &who, json!({})).await } };
    let live = |n: usize| api.bucket.current(&ids[n]).unwrap().unwrap();
    // Given names an app can't have
    for bad in ["localhost", "deploy.test", "apps.test", "other.apps.test", "https://x.com", ""] {
        assert_eq!(add(&bob, bad).await.0, StatusCode::BAD_REQUEST, "{bad}");
    }
    // Given two teams that want the same domain
    let (s, bobs) = add(&bob, "WWW.shop.com.").await;
    assert_eq!((s, bobs["domain"].as_str(), bobs["checked"].as_bool()), (StatusCode::CREATED, Some("www.shop.com"), Some(false)), "{bobs}");
    assert_eq!(bobs["records"][0]["name"], "_dod.www.shop.com");
    assert_eq!(bobs["records"][1], json!({ "kind": "CNAME", "name": "www.shop.com", "value": format!("{}.apps.test", ids[0]) }));
    let eves = add(&eve, "www.shop.com").await.1;
    let code = |d: &Value| ("_dod.www.shop.com".to_string(), d["records"][0]["value"].as_str().unwrap().to_string());
    assert_ne!(code(&bobs), code(&eves));
    // When there's no record, or only the other team's, then it isn't theirs
    assert!(check(&bob).await.1["error"].as_str().unwrap().contains("there is none yet"));
    records.lock().unwrap().push(code(&bobs));
    let (s, e) = check(&eve).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{e}");
    assert!(!domains.allows_certificate("www.shop.com").await.unwrap(), "no certificate before a check");
    assert!(live(0).domains.is_empty());
    assert_eq!(api.send(Method::PUT, "/v1/apps/shop/main-domain", &bob, json!({ "domain": "www.shop.com" })).await.0, StatusCode::CONFLICT);
    // When the owner's record is there, then the domain is their app's
    let (s, d) = check(&bob).await;
    assert_eq!((s, d["checked"].as_bool()), (StatusCode::OK, Some(true)), "{d}");
    assert_eq!(live(0).domains, ["www.shop.com"]);
    assert!(domains.allows_certificate("www.shop.com").await.unwrap());
    // And as its main address, it's the one the console shows
    let (s, l) = api.send(Method::PUT, "/v1/apps/shop/main-domain", &bob, json!({ "domain": "www.shop.com" })).await;
    assert_eq!((s, l[0]["main"].as_bool()), (StatusCode::OK, Some(true)), "{l}");
    assert_eq!(api.get("/v1/apps/shop", &bob).await.1["url"], "https://www.shop.com");
    // When another team's code is there too, then it stays with the first
    records.lock().unwrap().push(code(&eves));
    assert_eq!(check(&eve).await.0, StatusCode::CONFLICT);
    // When the first code is gone, then the domain has a new owner
    records.lock().unwrap().remove(0);
    assert_eq!(check(&eve).await.0, StatusCode::OK);
    assert_eq!((live(0).domains.len(), live(0).main_domain.as_str()), (0, ""));
    assert_eq!(live(1).domains, ["www.shop.com"]);
    assert_eq!(api.get("/v1/apps/shop/domains", &bob).await.1, json!([]));
    // When its app is deleted, then nobody has it
    api.send(Method::DELETE, "/v1/apps/shop/live", &eve, json!({})).await;
    assert_eq!(api.send(Method::DELETE, "/v1/apps/shop", &eve, json!({})).await.0, StatusCode::NO_CONTENT);
    assert!(!domains.allows_certificate("www.shop.com").await.unwrap());
}

#[tokio::test]
async fn an_app_is_deleted_for_good_by_an_owner() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let ann = api.user(&admin, "ann@example.com").await;
    api.send(Method::POST, "/v1/teams/bob/members", &admin, json!({ "email": "ann@example.com" })).await;
    let (data, sha) = snapshot("gone");
    api.upload("bob", &bob, &sha, &data).await;
    let (_, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await;
    let shop = app_id(&d);
    let (s, e) = api.send(Method::PATCH, &format!("/v1/apps/{shop}/env"), &bob, json!({ "set": { "KEY": "v" } })).await;
    assert!(s.is_success(), "{e}");
    let path = format!("/v1/apps/{shop}");
    // Given a live app, then nobody can delete it
    assert_eq!(api.send(Method::DELETE, &path, &bob, json!({})).await.0, StatusCode::CONFLICT);
    // When it's offline, then an owner can, and a member can't
    api.send(Method::DELETE, &format!("{path}/live"), &bob, json!({})).await;
    let (s, e) = api.send(Method::DELETE, &path, &ann, json!({})).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{e}");
    let (s, e) = api.send(Method::DELETE, &path, &bob, json!({})).await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{e}");
    // Then nothing of it is left, and nodes delete their copies
    assert_eq!(api.get(&path, &bob).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.get("/v1/apps", &bob).await.1, json!([]));
    assert!(api.bucket.versions(&shop).unwrap().is_empty());
    assert!(api.bucket.store.children(&format!("apps/{shop}/env/")).unwrap().is_empty());
    assert!(api.bucket.erased(&shop).unwrap());
    // And its name makes a new app
    let (s, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await;
    assert_eq!((s, d["created"].clone()), (StatusCode::CREATED, json!(true)), "{d}");
    assert_ne!(app_id(&d), shop);
}

#[tokio::test]
async fn an_app_moves_to_another_team_with_all_it_has() {
    // Given bob's two apps on one build, and acme, which has a shop already
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let ann = api.user(&admin, "ann@example.com").await;
    let (s, e) = api.send(Method::POST, "/v1/teams", &bob, json!({ "name": "acme" })).await;
    assert_eq!(s, StatusCode::CREATED, "{e}");
    let (data, sha) = snapshot("one");
    let (data2, sha2) = snapshot("two");
    for (team, sha, data) in [("bob", &sha, &data), ("bob", &sha2, &data2), ("acme", &sha, &data)] {
        api.upload(team, &bob, sha, data).await;
    }
    let deploy = |label: &str, team: &str, sha: &str| {
        let (path, body) = (format!("/v1/apps/{label}/deploys"), json!({ "build": sha, "team": team }));
        let (api, bob) = (&api, &bob);
        async move { app_id(&api.send(Method::POST, &path, bob, body).await.1) }
    };
    let shop = deploy("shop", "bob", &sha).await;
    deploy("shop", "bob", &sha2).await;
    deploy("blog", "bob", &sha).await;
    deploy("shop", "acme", &sha).await;
    let path = format!("/v1/apps/{shop}");
    api.patch(&format!("{path}/env"), &bob, json!({ "set": { "KEY": "v" } })).await;
    let (_, t) = api.send(Method::POST, "/v1/tokens", &bob, json!({ "name": "ci", "scopes": "apps:read apps:deploy", "app": shop })).await;
    let ci = t["token"].as_str().unwrap();

    // Then someone outside the team, or a token for the app, can't change it
    assert_eq!(api.patch(&path, &ann, json!({ "label": "x" })).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.patch(&path, ci, json!({ "team": "acme" })).await.0, StatusCode::FORBIDDEN);
    // Nor to a team they're not in, one with an app of that name, or a bad name
    assert_eq!(api.patch(&path, &bob, json!({ "team": "ann" })).await.0, StatusCode::NOT_FOUND);
    let (s, e) = api.patch(&path, &bob, json!({ "team": "acme" })).await;
    assert!(s == StatusCode::CONFLICT && e["error"].as_str().unwrap().contains("already has an app named shop"), "{e}");
    assert_eq!(api.patch(&path, &bob, json!({ "label": "a b" })).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(api.patch(&path, &bob, json!({ "label": "blog" })).await.0, StatusCode::CONFLICT);
    // Nor over the team's quota
    api.send(Method::PUT, "/v1/teams/acme/quota", &admin, json!({ "apps": 1 })).await;
    let to = json!({ "label": "store", "team": "acme" });
    assert_eq!(api.patch(&path, &bob, to.clone()).await.0, StatusCode::FORBIDDEN);
    api.send(Method::PUT, "/v1/teams/acme/quota", &admin, json!({})).await;

    // When it moves under another name
    let (s, a) = api.patch(&path, &bob, to).await;
    assert_eq!((s, &a["name"], &a["label"], &a["team"]), (StatusCode::OK, &json!(shop), &json!("store"), &json!("acme")), "{a}");

    // Then it's live as before, with its versions and secrets
    assert!(a["live"].is_object());
    assert_eq!(api.get(&format!("{path}/versions"), &bob).await.1.as_array().unwrap().len(), 2);
    assert_eq!(api.get(&format!("{path}/env"), &bob).await.1[0]["name"], "KEY");
    // Its uploads are acme's; bob's team keeps the one its other app runs
    let has = |team: &'static str, sha: &str| {
        let path = format!("/v1/teams/{team}/builds/{sha}");
        let (api, bob) = (&api, &bob);
        async move { api.get(&path, bob).await.0 == StatusCode::OK }
    };
    assert!(has("acme", &sha).await && has("acme", &sha2).await && has("bob", &sha).await && !has("bob", &sha2).await);
    // Its token still deploys it, and the old name is free
    let (s, d) = api.send(Method::POST, &format!("{path}/deploys"), ci, json!({ "build": sha })).await;
    assert_eq!(s, StatusCode::CREATED, "{d}");
    assert_ne!(deploy("shop", "bob", &sha).await, shop);
}

#[tokio::test]
async fn teams_are_renamed_and_deleted() {
    // Given bob's team acme with ann in it, an app, and a token for it
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let ann = api.user(&admin, "ann@example.com").await;
    api.send(Method::POST, "/v1/teams", &bob, json!({ "name": "acme" })).await;
    api.send(Method::POST, "/v1/teams/acme/members", &admin, json!({ "email": "ann@example.com" })).await;
    let (data, sha) = snapshot("team");
    api.upload("acme", &bob, &sha, &data).await;
    let (_, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha, "team": "acme" })).await;
    let shop = app_id(&d);
    let (_, t) = api.send(Method::POST, "/v1/tokens", &bob, json!({ "name": "ci", "scopes": "apps:read", "team": "acme" })).await;
    let ci = t["token"].as_str().unwrap();

    // Then only an owner renames it, to a name that's free
    assert_eq!(api.patch("/v1/teams/acme", &ann, json!({ "name": "x" })).await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.patch("/v1/teams/acme", &bob, json!({ "name": "ann" })).await.0, StatusCode::CONFLICT);
    assert_eq!(api.patch("/v1/teams/acme", &bob, json!({ "name": "a b" })).await.0, StatusCode::BAD_REQUEST);
    let (s, t) = api.patch("/v1/teams/acme", &bob, json!({ "name": "acme-inc" })).await;
    assert_eq!((s, t), (StatusCode::OK, json!({ "name": "acme-inc", "role": "owner" })));
    assert_eq!(api.get(&format!("/v1/apps/{shop}"), ci).await.1["team"], "acme-inc");
    assert_eq!(api.get("/v1/teams/acme/members", &bob).await.0, StatusCode::NOT_FOUND);

    // And admins, who aren't in it, see it with its apps
    assert_eq!(api.get("/v1/all-teams", &bob).await.0, StatusCode::FORBIDDEN);
    let (_, all) = api.get("/v1/all-teams", &admin).await;
    let team = all.as_array().unwrap().iter().find(|t| t["name"] == "acme-inc").unwrap();
    assert_eq!((&team["owners"], &team["members"]), (&json!(["bob@example.com"]), &json!(2)));
    assert_eq!(team["apps"][0]["label"], "shop");
    assert!(team["apps"][0]["live_since"].is_string());

    // When it's deleted, then only by an owner, once it has no apps
    let gone = |who: String| {
        let api = &api;
        async move { api.send(Method::DELETE, "/v1/teams/acme-inc", &who, json!({})).await.0 }
    };
    assert_eq!(gone(ann.clone()).await, StatusCode::FORBIDDEN);
    assert_eq!(gone(bob.clone()).await, StatusCode::CONFLICT);
    api.send(Method::DELETE, &format!("/v1/apps/{shop}/live"), &bob, json!({})).await;
    api.send(Method::DELETE, &format!("/v1/apps/{shop}"), &bob, json!({})).await;
    assert_eq!(gone(bob.clone()).await, StatusCode::NO_CONTENT);
    // Then nobody is in it, and its token is gone
    assert_eq!(api.get("/v1/teams", &ann).await.1.as_array().unwrap().len(), 1);
    assert_eq!(api.get("/v1/apps", ci).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_audit_log_says_who_did_what() {
    // Given bob's team acme with ann in it, and an app
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let ann = api.user(&admin, "ann@example.com").await;
    api.send(Method::POST, "/v1/teams", &bob, json!({ "name": "acme" })).await;
    api.send(Method::POST, "/v1/teams/acme/members", &admin, json!({ "email": "ann@example.com" })).await;
    let (data, sha) = snapshot("log");
    api.upload("acme", &bob, &sha, &data).await;
    let (_, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha, "team": "acme" })).await;
    let shop = app_id(&d);
    let (_, t) = api.send(Method::POST, "/v1/tokens", &bob, json!({ "name": "ci", "scopes": "apps:read", "team": "acme" })).await;
    api.send(Method::DELETE, &format!("/v1/tokens/{}", t["id"].as_i64().unwrap_or_else(|| t["info"]["id"].as_i64().unwrap())), &bob, json!({})).await;

    // Then its owner reads the team's log, a member can't, and only admins
    // read the server's
    let (s, log) = api.get("/v1/teams/acme/audit-log", &bob).await;
    let actions: Vec<_> = log.as_array().unwrap().iter().map(|e| e["action"].as_str().unwrap()).collect();
    assert_eq!((s, actions), (StatusCode::OK, vec!["token.revoke", "token.create", "deploy", "build.upload", "team.member", "team.create"]));
    assert_eq!((&log[2]["by"], &log[2]["team"], &log[2]["app"]), (&json!("bob@example.com"), &json!("acme"), &json!(shop)));
    assert_eq!(api.get("/v1/teams/acme/audit-log", &ann).await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.get("/v1/audit-log", &bob).await.0, StatusCode::FORBIDDEN);

    // And it can be narrowed, and read on from an entry
    let (_, log) = api.get("/v1/audit-log?about=teams&by=Admin@example.com", &admin).await;
    assert_eq!((log.as_array().unwrap().len(), &log[0]["action"]), (1, &json!("team.member")));
    let (_, all) = api.get("/v1/audit-log", &admin).await;
    let (_, rest) = api.get(&format!("/v1/audit-log?before={}", all[1]["id"]), &admin).await;
    assert_eq!(rest[0], all[2]);

    // When someone guesses at an account until it's locked, then that's there once
    for _ in 0..12 {
        api.call(Method::POST, "/v1/session", None, Body::from(json!({ "email": "ann@example.com", "password": "guess" }).to_string()), "application/json").await;
    }
    let (_, log) = api.get("/v1/audit-log?about=signins", &admin).await;
    assert_eq!((log.as_array().unwrap().len(), &log[0]["action"], &log[0]["by"]), (1, &json!("signin.locked"), &Value::Null));
    assert!(log[0]["detail"].as_str().unwrap().starts_with("ann@example.com, after 10 failed"));

    // And who did it stays clear when their account or the team is gone
    api.send(Method::DELETE, &format!("/v1/apps/{shop}/live"), &bob, json!({})).await;
    api.send(Method::DELETE, &format!("/v1/apps/{shop}"), &bob, json!({})).await;
    api.send(Method::DELETE, "/v1/teams/acme", &bob, json!({})).await;
    assert_eq!(api.send(Method::DELETE, "/v1/users/bob@example.com", &admin, json!({})).await.0, StatusCode::NO_CONTENT);
    let (_, log) = api.get("/v1/audit-log?about=teams", &admin).await;
    assert_eq!((&log[0]["action"], &log[0]["detail"], &log[0]["by_deleted"]), (&json!("team.delete"), &json!("acme"), &json!(true)));
}

#[tokio::test]
async fn old_versions_and_files_nobody_uses_go() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let mut builds = Vec::new();
    let mut versions = Vec::new();
    for n in 0..4 {
        let (data, sha) = snapshot(&format!("build {n}"));
        api.upload("bob", &bob, &sha, &data).await;
        let (_, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await;
        versions.push(d["version"].as_str().unwrap().to_string());
        // Times are in seconds: make each a day older than the next.
        let key = format!("apps/{}/versions/{}.json", app_id(&d), versions[n]);
        let mut m: Value = serde_json::from_slice(&api.bucket.store.get(&key).unwrap().unwrap()).unwrap();
        m["deployed_at"] = json!(1_000_000 + n * 86_400);
        api.bucket.store.put(&key, m.to_string().as_bytes()).unwrap();
        builds.push((format!("builds/{sha}.aot"), data, sha));
    }
    let has = |n: usize| api.bucket.store.exists(&builds[n].0).unwrap();
    let list = || async { api.get("/v1/apps/shop/versions", &bob).await.1.as_array().unwrap().len() };
    // Given the oldest version is live, when someone deletes versions, then
    // the live one is refused and another one goes
    api.send(Method::POST, "/v1/apps/shop/rollback", &bob, json!({ "version": versions[0] })).await;
    assert_eq!(api.send(Method::DELETE, &format!("/v1/apps/shop/versions/{}", versions[0]), &bob, json!({})).await.0, StatusCode::CONFLICT);
    assert_eq!(api.send(Method::DELETE, &format!("/v1/apps/shop/versions/{}", versions[3]), &bob, json!({})).await.0, StatusCode::NO_CONTENT);
    assert_eq!(api.send(Method::DELETE, "/v1/apps/shop/versions/nope", &bob, json!({})).await.0, StatusCode::NOT_FOUND);
    // When only the newest is to be kept, then the live one stays too, and
    // the files still wait
    let now = chrono::Utc::now();
    let day = |n: i64| now + chrono::Duration::days(n);
    let t = api.apps.tidy(now, Some(1)).await.unwrap();
    assert_eq!((t.versions, t.files), (1, 0));
    assert_eq!(list().await, 2);
    // Given the team is about to deploy one of them again
    assert_eq!(api.get(&format!("/v1/teams/bob/builds/{}", builds[3].2), &bob).await.0, StatusCode::OK);
    // When the time is over, then only the other one goes
    assert_eq!(api.apps.tidy(day(6), None).await.unwrap().files, 0);
    assert_eq!(api.apps.tidy(day(8), None).await.unwrap().files, 1);
    assert_eq!([has(0), has(1), has(2), has(3)], [true, false, true, true]);
    // And it has to be uploaded again before a deploy
    let deploy = json!({ "build": builds[1].2 });
    assert_eq!(api.send(Method::POST, "/v1/apps/shop/deploys", &bob, deploy.clone()).await.0, StatusCode::NOT_FOUND);
    api.upload("bob", &bob, &builds[1].2, &builds[1].1).await;
    assert_eq!(api.send(Method::POST, "/v1/apps/shop/deploys", &bob, deploy).await.0, StatusCode::CREATED);
    // Given a version that can't be read, then no file is deleted
    api.bucket.store.put("apps/other/versions/bad.json", b"{").unwrap();
    assert!(api.apps.tidy(day(30), None).await.is_err());
    assert!(has(3));
}

#[tokio::test]
async fn a_minute_sent_again_counts_once() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (data, sha) = snapshot("minutes");
    api.upload("bob", &bob, &sha, &data).await;
    let (_, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await;
    let shop = app_id(&d);
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "node-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let minute = |id: Option<&str>| {
        let mut m = json!({ "app": shop, "minute": now / 60 * 60, "requests": 10, "s2xx": 10, "s3xx": 0, "s4xx": 0, "s5xx": 0,
                            "cold_starts": 0, "cpu_micros": 0, "cpu_samples": 0, "latency": vec![0; 14] });
        if let Some(id) = id {
            m["id"] = json!(id);
        }
        m
    };
    let report = |minutes: Vec<Value>| json!({ "cores": 1, "idle_timeout_secs": 20, "apps": [], "minutes": minutes });
    // Given a report whose answer got lost, when its minute comes again beside a new one
    for minutes in [vec![minute(Some("m1"))], vec![minute(Some("m1")), minute(Some("m2"))]] {
        assert_eq!(api.send(Method::POST, "/v1/node/report", &node, report(minutes)).await.0, StatusCode::OK);
    }
    // Then each counts once
    let requests = || async { api.get("/v1/apps/shop/stats", &bob).await.1["totals"]["requests"].clone() };
    assert_eq!(requests().await, 20);
    // And older nodes, whose minutes have no id, still count
    for _ in 0..2 {
        api.send(Method::POST, "/v1/node/report", &node, report(vec![minute(None)])).await;
    }
    assert_eq!(requests().await, 40);
}

#[tokio::test]
async fn counts_go_on_after_an_update() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let url = format!("sqlite://{}?mode=rwc", dir.join("api.db").display());
    let start = || async {
        let bucket = Bucket::new(Arc::new(FsStore::open(&dir.join("bucket")).unwrap()));
        AppState::new(api::db::open(&url).await.unwrap(), bucket, api::secrets::crypto::MasterKey::from_hex(&"5e".repeat(32)).unwrap(), dir.join("tmp"), 1 << 20, "http://127.0.0.1:0", None)
    };
    let report = |run: &str, requests: u64, idle: u64, last: bool| {
        serde_json::from_value(json!({
            "cores": 1, "idle_timeout_secs": 20, "run": run, "last": last,
            "apps": [{ "name": "shop", "state": "stopped", "in_flight": 0, "idle_secs": idle, "requests": requests, "starts": 1, "crashes": 0 }]
        }))
        .unwrap()
    };
    // Given an app that had 5 requests, the last one a minute ago
    let s = start().await;
    use api::entity::{app, team};
    use sea_orm::{ActiveModelTrait, Set};
    let now = chrono::Utc::now();
    let db = api::db::open(&url).await.unwrap();
    let team = team::ActiveModel { name: Set("bob".into()), created_at: Set(now), ..Default::default() }.insert(&db).await.unwrap();
    app::ActiveModel { name: Set("shop".into()), label: Set("shop".into()), team_id: Set(team.id), created_at: Set(now), ..Default::default() }
        .insert(&db)
        .await
        .unwrap();
    s.live.ingest("node-1", report("r1", 2, 60, false)).await.unwrap();
    s.live.ingest("node-1", report("r1", 5, 60, true)).await.unwrap();
    // When an update restarts the service and the node
    let s = start().await;
    s.live.ingest("node-1", report("r2", 0, 3, false)).await.unwrap();
    // Then they are still there, and the last request isn't the node's start
    let a = s.live.summary("shop");
    assert_eq!((a.requests, a.starts), (5, 2));
    assert!(a.idle_secs.is_some_and(|s| (60..70).contains(&s)), "{:?}", a.idle_secs);
    // And new ones are added
    s.live.ingest("node-1", report("r2", 3, 0, false)).await.unwrap();
    let a = s.live.summary("shop");
    assert_eq!((a.requests, a.idle_secs), (8, Some(0)));
    // An app that had none doesn't say when
    assert_eq!(s.live.summary("other").idle_secs, None);
}

#[tokio::test]
async fn the_first_counts_come_from_the_stored_minutes() {
    use sea_orm::ConnectionTrait;
    let tmp = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", tmp.path().join("api.db").display());
    // Given a database from before the counts, with minutes of a week
    let db = api::db::open(&url).await.unwrap();
    let old = "DROP TABLE app_counts; DELETE FROM seaql_migrations WHERE version = 'm0029_app_counts';";
    db.execute_unprepared(old).await.unwrap();
    for (minute, requests) in [(60, 4), (120, 6), (180, 0)] {
        let sql = format!(
            "INSERT INTO app_minutes (report_id, app, node, minute, requests, s2xx, s3xx, s4xx, s5xx, cold_starts, cpu_micros, cpu_samples, latency, paths, other_paths) \
             VALUES ('{minute}', 'shop', 'node-1', {minute}, {requests}, 0, 0, 0, 0, 1, 0, 0, '[]', '{{}}', 0)"
        );
        db.execute_unprepared(&sql).await.unwrap();
    }
    drop(db);
    // When it's opened
    let db = api::db::open(&url).await.unwrap();
    // Then their requests are counted
    use sea_orm::EntityTrait;
    let rows = api::entity::app_count::Entity::find().all(&db).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].requests, rows[0].starts, rows[0].last_request_at), (10, 2, Some(120_000)));
}

#[tokio::test]
async fn a_minute_in_two_parts_is_one_minute_of_cpu_and_memory() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (data, sha) = snapshot("parts");
    api.upload("bob", &bob, &sha, &data).await;
    let (_, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await;
    let shop = app_id(&d);
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "node-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    // When a node restarts within a minute, and sends it before and after
    let part = |id: &str, samples: i64, cpu: i64| {
        json!({ "id": id, "app": shop, "minute": now / 60 * 60, "requests": 1, "s2xx": 1, "s3xx": 0, "s4xx": 0, "s5xx": 0,
                "cold_starts": 0, "cpu_micros": 0, "cpu_samples": 0, "latency": vec![0; 14],
                "samples": samples, "cpu_centi_sum": samples * cpu, "cpu_centi_max": cpu, "mem_sum": samples * 1000, "mem_max": 1000 })
    };
    let r = json!({ "cores": 1, "idle_timeout_secs": 20, "apps": [], "minutes": [part("a", 10, 1000), part("b", 30, 2000)] });
    assert_eq!(api.send(Method::POST, "/v1/node/report", &node, r).await.0, StatusCode::OK);
    // Then it isn't two processes at once
    let t = api.get("/v1/apps/shop/stats", &bob).await.1["totals"].clone();
    assert_eq!((&t["requests"], &t["cpu_percent"], &t["cpu_peak_percent"]), (&json!(2), &json!(17.5), &json!(20.0)));
    assert_eq!((&t["mem_bytes"], &t["mem_peak_bytes"]), (&json!(1000), &json!(1000)));
}

#[tokio::test]
async fn every_request_is_logged_and_searchable() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (v1, sha1) = snapshot("logs");
    api.upload("bob", &bob, &sha1, &v1).await;
    let (_, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha1 })).await;
    let shop = app_id(&d);
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "node-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();

    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    let req = |id: &str, method: &str, path: &str, status: u16| json!({
        "id": id, "app": shop, "at": now, "method": method, "path": path, "status": status,
        "micros": 1200, "note": "", "client_ip": "203.0.113.9", "http_version": "HTTP/1.1", "host": "shop.dod.run",
        "user_agent": "curl/8", "referer": null, "country": "BD", "request_bytes": null, "response_bytes": 512,
        "content_type": "application/json"
    });
    let report = json!({ "cores": 8, "idle_timeout_secs": 60, "apps": [], "logs": [
        req("r1", "GET", "/orders?page=2", 200), req("r2", "POST", "/orders", 201),
        req("r3", "GET", "/nope", 404), req("r4", "GET", "/pay", 503)
    ] });
    assert_eq!(api.send(Method::POST, "/v1/node/report", &node, report.clone()).await.0, StatusCode::OK);
    // A node that missed the answer sends them again: nothing is stored twice.
    assert_eq!(api.send(Method::POST, "/v1/node/report", &node, report).await.0, StatusCode::OK);

    let ids = |v: &Value| v["logs"].as_array().unwrap().iter().map(|l| l["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let (s, page) = api.get("/v1/apps/shop/logs", &bob).await;
    assert_eq!(s, StatusCode::OK, "{page}");
    assert_eq!(ids(&page), ["r4", "r3", "r2", "r1"], "newest first");
    let first = &page["logs"][3];
    assert_eq!((first["path"].as_str(), first["country"].as_str(), first["node"].as_str()), (Some("/orders?page=2"), Some("BD"), Some("node-1")));
    assert!(first.get("request_headers").is_none_or(|h| h == &json!([])), "no headers are stored");

    assert_eq!(ids(&api.get("/v1/apps/shop/logs?status=errors", &bob).await.1), ["r4", "r3"]);
    assert_eq!(ids(&api.get("/v1/apps/shop/logs?status=5xx", &bob).await.1), ["r4"]);
    assert_eq!(ids(&api.get("/v1/apps/shop/logs?method=post", &bob).await.1), ["r2"]);
    assert_eq!(ids(&api.get("/v1/apps/shop/logs?search=orders", &bob).await.1), ["r2", "r1"]);
    let (_, p1) = api.get("/v1/apps/shop/logs?limit=3", &bob).await;
    assert_eq!(ids(&p1), ["r4", "r3", "r2"]);
    let next = p1["next"].as_i64().unwrap();
    let (_, p2) = api.get(&format!("/v1/apps/shop/logs?limit=3&before={next}"), &bob).await;
    assert_eq!((ids(&p2), p2["next"].clone()), (vec!["r1".to_string()], Value::Null));
    assert_eq!(api.get("/v1/apps/shop/logs?status=6xx", &bob).await.0, StatusCode::BAD_REQUEST);

    // A time range, both ends included.
    let at = |from: u64, to: u64| format!("/v1/apps/shop/logs?from={from}&to={to}");
    assert_eq!(ids(&api.get(&at(now, now), &bob).await.1).len(), 4);
    assert!(ids(&api.get(&at(now + 1, now + 9), &bob).await.1).is_empty() && ids(&api.get(&at(0, now - 1), &bob).await.1).is_empty());

    let carol = api.user(&admin, "carol@example.com").await;
    assert_eq!(api.get("/v1/apps/shop/logs", &carol).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn kv_stores_usage_and_keys() {
    use store::kv::{cell_prefix, encode_ops, Epoch, LogName, Op, Owner, Segment};
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let carol = api.user(&admin, "carol@example.com").await;
    let (v1, sha1) = snapshot("kv");
    api.upload("bob", &bob, &sha1, &v1).await;
    let settings = "[[kv]]\nbinding = \"CACHE\"\n\n[[kv]]\nbinding = \"NOTES\"\n\n[[durable_objects]]\nbinding = \"COUNTERS\"\n";
    let (s, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha1, "settings": settings })).await;
    assert_eq!(s, StatusCode::CREATED);
    let shop = app_id(&d);

    // CACHE written the way a node writes it; NOTES never written.
    let st = api.bucket.store.clone();
    let prefix = cell_prefix(&shop, "CACHE");
    let owner = Owner { node: "node-1".into(), epoch: 1, history: vec![Epoch { epoch: 1, from: 1 }] };
    st.put(&format!("{prefix}owner.json"), &serde_json::to_vec(&owner).unwrap()).unwrap();
    let (_, o) = api.get("/v1/apps/shop/kv", &bob).await;
    let month = o["month"].as_str().unwrap().to_string();
    let mut ops = Vec::new();
    encode_ops(
        &[
            Op::Put(b"user:1".to_vec(), 0, br#"{"name":"Ada"}"#.to_vec()),
            Op::Put(b"a b/c".to_vec(), 0, b"spaces and slashes".to_vec()),
            Op::Count(month, 7),
        ],
        &mut ops,
    );
    st.put(&LogName { first: 1, last: 1, epoch: 1 }.key(&prefix), &Segment::encode(false, 1, 1, 1, &ops)).unwrap();

    // A durable object's cell: counted as an object, not listed as a store.
    let obj = cell_prefix(&shop, &format!("COUNTERS.{}", "ab".repeat(32)));
    st.put(&format!("{obj}owner.json"), &serde_json::to_vec(&owner).unwrap()).unwrap();
    // Its alarm, waiting (and another app's, not counted).
    st.put(&store::kv::wake_key(&shop, "COUNTERS", &"ab".repeat(32), 1_900_000_000_000), b"").unwrap();
    st.put(&store::kv::wake_key("blog", "COUNTERS", &"cd".repeat(32), 1_800_000_000_000), b"").unwrap();

    let (s, o) = api.get("/v1/apps/shop/kv", &bob).await;
    assert_eq!(s, StatusCode::OK, "{o}");
    assert_eq!(
        o["objects"],
        json!([{ "binding": "COUNTERS", "declared": true, "objects": 1, "websockets": 0, "alarms": 1, "next_alarm": 1_900_000_000_000u64 }])
    );
    assert_eq!(o["live"], json!({ "websockets": 0, "object_websockets": 0, "alarms": 1, "next_alarm": 1_900_000_000_000u64 }));
    assert_eq!(o["stores"].as_array().unwrap().len(), 2);
    assert_eq!((o["writes"].as_u64(), o["write_limit"].as_u64()), (Some(7), Some(30_000)));
    assert_eq!(o["stores"][0], json!({ "binding": "CACHE", "declared": true, "keys": 2, "bytes": 43, "writes": 7, "node": "node-1" }));
    assert_eq!(o["stores"][1], json!({ "binding": "NOTES", "declared": true, "keys": 0, "bytes": 0, "writes": 0, "node": null }));

    let (_, page) = api.get("/v1/apps/shop/kv/CACHE/keys?prefix=user", &bob).await;
    assert_eq!(page, json!({ "keys": [{ "name": "user:1", "size": 14, "expires_at": null }], "cursor": null }));
    let (s, v) = api.get("/v1/apps/shop/kv/CACHE/value?key=a%20b%2Fc", &bob).await;
    assert_eq!((s, v["text"].as_str()), (StatusCode::OK, Some("spaces and slashes")));
    assert_eq!(api.get("/v1/apps/shop/kv/CACHE/value?key=nope", &bob).await.0, StatusCode::NOT_FOUND);
    let (_, page) = api.get("/v1/apps/shop/kv/CACHE/entries?limit=1", &bob).await;
    assert_eq!(page, json!({ "entries": [{ "key": "a b/c", "value": "spaces and slashes" }], "cursor": "a b/c" }));
    let (_, page) = api.get("/v1/apps/shop/kv/CACHE/entries?cursor=a%20b%2Fc", &bob).await;
    assert_eq!((&page["entries"][0]["key"], &page["cursor"]), (&json!("user:1"), &Value::Null));

    // Only the app's team sees it.
    assert_eq!(api.get("/v1/apps/shop/kv", &carol).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.get("/v1/apps/shop/kv/CACHE/value?key=user%3A1", &carol).await.0, StatusCode::NOT_FOUND);

    // The limit is the one nodes report.
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "node-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();
    let report = |limit: Value| json!({ "cores": 1, "idle_timeout_secs": 20, "apps": [], "kv": { "write_limit": limit } });
    api.send(Method::POST, "/v1/node/report", &node, report(json!(100))).await;
    assert_eq!(api.get("/v1/apps/shop/kv", &bob).await.1["write_limit"], 100);

    // Writes nodes counted (objects included) win over the stores' own.
    let app = json!({ "name": shop, "state": "idle", "in_flight": 0, "idle_secs": 1, "requests": 1, "starts": 1, "crashes": 0, "kv_writes": 12,
                      "ws_open": 2, "object_sockets": { "COUNTERS": 40 } });
    let r = json!({ "cores": 1, "idle_timeout_secs": 20, "apps": [app], "kv": { "write_limit": 100 } });
    api.send(Method::POST, "/v1/node/report", &node, r).await;
    let o = api.get("/v1/apps/shop/kv", &bob).await.1;
    assert_eq!(o["writes"], 12);
    assert_eq!((o["live"]["websockets"].as_u64(), o["live"]["object_websockets"].as_u64()), (Some(2), Some(40)));
    assert_eq!(o["objects"][0]["websockets"], 40);
    api.send(Method::POST, "/v1/node/report", &node, report(Value::Null)).await;
    assert_eq!(api.get("/v1/apps/shop/kv", &bob).await.1["write_limit"], Value::Null);
}

#[tokio::test]
async fn kv_is_changed_by_a_node() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let eve = api.user(&admin, "eve@example.com").await;
    let (v1, sha1) = snapshot("kv-write");
    api.upload("bob", &bob, &sha1, &v1).await;
    let settings = "[[kv]]\nbinding = \"CACHE\"\n";
    let (_, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha1, "settings": settings })).await;
    let shop = app_id(&d);
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "node-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();
    let entries = format!("/v1/apps/{shop}/kv/CACHE/entries");
    let set = json!({ "entries": [{ "key": "user:1", "value": "Ada" }, { "key": "raw", "base64": "AP8=", "ttl": 60 }] });

    // No node waits for work: nothing is changed, and it says so.
    let (s, e) = api.send(Method::PUT, &entries, &bob, set.clone()).await;
    assert!(s == StatusCode::SERVICE_UNAVAILABLE && e["error"].as_str().unwrap().contains("no node"), "{e}");
    // Only nodes get work.
    assert_eq!(api.get("/v1/node/work?node=n1&wait=0", &bob).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(api.get("/v1/node/work?node=n1&wait=0", &node).await.0, StatusCode::NO_CONTENT);

    // A node does what it is given and answers.
    let works = |answer: Value| {
        let (api, node) = (&api, &node);
        async move {
            let (s, job) = api.get("/v1/node/work?node=n1&wait=10", node).await;
            assert_eq!(s, StatusCode::OK);
            let done = format!("/v1/node/work/{}", job["id"].as_str().unwrap());
            assert_eq!(api.send(Method::POST, &done, node, answer.clone()).await.0, StatusCode::NO_CONTENT);
            assert_eq!(api.send(Method::POST, &done, node, answer).await.0, StatusCode::NOT_FOUND, "once");
            job
        }
    };
    let ((s, r), job) = tokio::join!(api.send(Method::PUT, &entries, &bob, set.clone()), works(json!({ "status": 200, "body": { "written": 2 } })));
    assert_eq!((s, r), (StatusCode::OK, json!({ "written": 2, "expired": 0 })));
    assert_eq!(job["app"], json!(shop));
    let given = json!([{ "key": "user:1", "value": "QWRh", "ttl": null }, { "key": "raw", "value": "AP8=", "ttl": 60.0 }]);
    assert_eq!(job["task"], json!({ "do": "kv_put", "binding": "CACHE", "entries": given }));

    let value = format!("/v1/apps/{shop}/kv/CACHE/value?key=user%3A1");
    let ((s, _), job) = tokio::join!(api.send(Method::DELETE, &value, &bob, Value::Null), works(json!({ "status": 200, "body": {} })));
    assert_eq!((s, &job["task"]["key"]), (StatusCode::NO_CONTENT, &json!("user:1")));
    // The node's refusal is the answer.
    let refused = json!({ "status": 429, "body": { "error": "writes used up" } });
    let ((s, e), _) = tokio::join!(api.send(Method::DELETE, &value, &bob, Value::Null), works(refused));
    assert_eq!((s, &e["error"]), (StatusCode::TOO_MANY_REQUESTS, &json!("writes used up")));

    // A store the app doesn't have isn't made; another team, or a token that only reads, changes nothing.
    let other = format!("/v1/apps/{shop}/kv/CACHES/entries");
    assert_eq!(api.send(Method::PUT, &other, &bob, set.clone()).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.send(Method::PUT, &format!("/v1/apps/{shop}/kv/queue.x/entries"), &bob, set.clone()).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.send(Method::PUT, &entries, &eve, set.clone()).await.0, StatusCode::NOT_FOUND);
    let (reads, _) = token(&api, &bob, json!({ "name": "reads", "scopes": "apps:read data:read apps:deploy" })).await;
    let (s, e) = api.send(Method::PUT, &entries, &reads, set).await;
    assert!(s == StatusCode::FORBIDDEN && e["error"].as_str().unwrap().contains("data:write"), "{e}");
    assert_eq!(api.send(Method::DELETE, &value, &reads, Value::Null).await.0, StatusCode::FORBIDDEN);

    // Recorded, without the keys.
    let (_, log) = api.get("/v1/audit-log?about=data", &admin).await;
    let log: Vec<_> = log.as_array().unwrap().iter().map(|e| (e["action"].as_str().unwrap(), e["detail"].as_str().unwrap())).collect();
    assert_eq!(log, [("data.kv.delete", "CACHE: failed: writes used up"), ("data.kv.delete", "CACHE: 1 key deleted"), ("data.kv.set", "CACHE: 2 keys set")]);
}

#[tokio::test]
async fn queues_usage_and_messages() {
    use store::kv::{cell_prefix, encode_ops, Epoch, LogName, Op, Owner, Segment};
    use store::queue::{cell_id, key, Msg, Origin, SENT};
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let carol = api.user(&admin, "carol@example.com").await;
    let (v1, sha1) = snapshot("queues");
    api.upload("bob", &bob, &sha1, &v1).await;
    let deploy = |settings: &'static str| json!({ "build": sha1, "settings": settings });
    // `old` was in the first version only.
    let (s, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, deploy("[[queue]]\nname = \"old\"\n")).await;
    assert_eq!(s, StatusCode::CREATED, "{d}");
    let shop = app_id(&d);
    let settings = "[[queue]]\nname = \"emails\"\nmax_retries = 5\ndead_letter = \"failed\"\n\n[[queue]]\nname = \"failed\"\n";
    assert_eq!(api.send(Method::POST, "/v1/apps/shop/deploys", &bob, deploy(settings)).await.0, StatusCode::CREATED);

    // Nothing sent yet.
    let (s, o) = api.get("/v1/apps/shop/queues", &bob).await;
    assert_eq!(s, StatusCode::OK, "{o}");
    assert_eq!((o["sent"].as_u64(), o["limit"].as_u64()), (Some(0), Some(30_000)));
    let failed = json!({ "id": cell_id("failed"), "name": "failed", "declared": true, "paused": false, "due": 0, "later": 0, "retrying": 0, "dead_letters": 0,
                         "due_since": null, "next_due": null, "sent": 0, "dead_letter": null, "max_retries": 3, "node": null });
    assert_eq!(o["queues"][1], failed);
    let messages = |queue: &str, query: &str| format!("/v1/apps/shop/queues/{}/messages{query}", cell_id(queue));
    assert_eq!(api.get(&messages("emails", ""), &bob).await.1, json!({ "messages": [], "cursor": null }));

    // Cells written the way a node writes them.
    let st = api.bucket.store.clone();
    let write = |queue: &str, messages: Vec<(u64, u64, Msg)>, sent: (&str, u64)| {
        let prefix = cell_prefix(&shop, &format!("queue.{}", cell_id(queue)));
        let owner = Owner { node: "node-1".into(), epoch: 1, history: vec![Epoch { epoch: 1, from: 1 }] };
        st.put(&format!("{prefix}owner.json"), &serde_json::to_vec(&owner).unwrap()).unwrap();
        let mut ops: Vec<Op> = messages.iter().map(|(at, until, m)| Op::Put(key(*at, &m.id), *until, serde_json::to_vec(m).unwrap())).collect();
        ops.push(Op::Put(SENT.to_vec(), 0, serde_json::to_vec(&sent).unwrap()));
        let mut enc = Vec::new();
        encode_ops(&ops, &mut enc);
        st.put(&LogName { first: 1, last: 1, epoch: 1 }.key(&prefix), &Segment::encode(false, 1, 1, 1, &enc)).unwrap();
    };
    let msg = |id: &str, tries: u32, body: &str| Msg { id: id.into(), sent: 1_000, tries, body: body.into(), from: None };
    let month = o["month"].as_str().unwrap().to_string();
    let (later, never) = (4_000_000_000_000u64, 5_000_000_000_000u64);
    let long = format!("\"{}\"", "é".repeat(10_000));
    write(
        "emails",
        vec![
            (2_000, never, msg("a", 0, r#"{"to":"ada"}"#)),
            (3_000, never, msg("b", 2, &long)),
            (3_000, 4_000, msg("expired", 0, "1")),
            (later, never, msg("c", 0, "3")),
        ],
        (&month, 7),
    );
    let from = Some(Origin { queue: "emails".into(), id: "z".into(), error: "boom".into() });
    write("failed", vec![(2_000, never, Msg { from, ..msg("d", 0, "4") })], ("2020-01", 9));
    write("old", vec![(2_000, never, msg("e", 0, "5"))], (&month, 1));
    // Another without messages isn't shown, but what it sent counts.
    write("older", vec![], (&month, 2));

    let (_, o) = api.get("/v1/apps/shop/queues", &bob).await;
    assert_eq!(o["sent"], 10);
    assert_eq!(o["queues"].as_array().unwrap().len(), 3, "{o}");
    assert_eq!(
        o["queues"][0],
        json!({ "id": cell_id("emails"), "name": "emails", "declared": true, "paused": false, "due": 2, "later": 1, "retrying": 1, "dead_letters": 0,
                "due_since": 2_000, "next_due": later, "sent": 7, "dead_letter": "failed", "max_retries": 5, "node": "node-1" })
    );
    assert_eq!((o["queues"][1]["dead_letters"].as_u64(), o["queues"][1]["sent"].as_u64()), (Some(1), Some(0)));
    let old = &o["queues"][2];
    assert_eq!((old["name"].as_str(), old["declared"].as_bool(), old["due"].as_u64()), (Some("old"), Some(false), Some(1)));

    // Its messages, a page at a time.
    let (_, p) = api.get(&messages("emails", "?limit=2"), &bob).await;
    assert_eq!(
        p["messages"][0],
        json!({ "id": "a", "sent_at": 1_000, "due_at": 2_000, "expires_at": never, "tries": 0, "body": r#"{"to":"ada"}"#, "size": 12, "truncated": false, "from": null })
    );
    let b = &p["messages"][1];
    assert_eq!((b["tries"].as_u64(), b["size"].as_u64(), b["truncated"].as_bool()), (Some(2), Some(20_002), Some(true)));
    assert_eq!(b["body"].as_str().unwrap().len(), 16_383, "cut between characters");
    let (_, p) = api.get(&messages("emails", &format!("?limit=2&cursor={}", p["cursor"].as_str().unwrap())), &bob).await;
    assert_eq!((p["messages"].as_array().unwrap().len(), p["messages"][0]["id"].as_str(), &p["cursor"]), (1, Some("c"), &Value::Null));
    let (_, p) = api.get(&messages("failed", ""), &bob).await;
    assert_eq!(p["messages"][0]["from"], json!({ "queue": "emails", "id": "z", "error": "boom" }));

    // Only the app's team sees it, and only queues.
    assert_eq!(api.get("/v1/apps/shop/queues", &carol).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.get(&messages("emails", ""), &carol).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.get("/v1/apps/shop/queues/nope/messages", &bob).await.0, StatusCode::NOT_FOUND);

    // The limit is the one nodes report; older nodes say nothing about it.
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "node-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();
    for (queues, limit) in [(json!({ "limit": 100 }), json!(100)), (Value::Null, json!(100)), (json!({ "limit": null }), Value::Null)] {
        let r = json!({ "cores": 1, "idle_timeout_secs": 20, "apps": [], "queues": queues });
        assert_eq!(api.send(Method::POST, "/v1/node/report", &node, r).await.0, StatusCode::OK);
        assert_eq!(api.get("/v1/apps/shop/queues", &bob).await.1["limit"], limit);
    }
}

#[tokio::test]
async fn queues_are_changed_by_a_node() {
    use store::queue::cell_id;
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let eve = api.user(&admin, "eve@example.com").await;
    let (v1, sha1) = snapshot("queue-edit");
    api.upload("bob", &bob, &sha1, &v1).await;
    let (_, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha1, "settings": "[[queue]]\nname = \"emails\"\n" })).await;
    let shop = app_id(&d);
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "node-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();
    let at = |rest: &str| format!("/v1/apps/{shop}/queues/{}{rest}", cell_id("emails"));
    let works = |answers: Vec<Value>| {
        let (api, node) = (&api, &node);
        async move {
            let mut tasks = Vec::new();
            for body in answers {
                let (_, job) = api.get("/v1/node/work?node=n1&wait=10", node).await;
                let done = format!("/v1/node/work/{}", job["id"].as_str().unwrap());
                api.send(Method::POST, &done, node, json!({ "status": 200, "body": body })).await;
                tasks.push(job["task"].clone());
            }
            tasks
        }
    };
    let (one_queue, sends, retry, delete) = (at(""), at("/messages"), at("/retry"), at("/delete"));
    api.get("/v1/node/work?node=n1&wait=0", &node).await;

    // Refused before a node hears of it.
    for (path, body, status) in [
        (at("/messages"), json!({ "body": "hello" }), StatusCode::BAD_REQUEST),
        (at("/retry"), json!({}), StatusCode::BAD_REQUEST),
        (at("/delete"), json!({ "all": true, "ids": ["a"] }), StatusCode::BAD_REQUEST),
        (at("/delete").replace(&cell_id("emails"), &cell_id("nope")), json!({ "all": true }), StatusCode::NOT_FOUND),
    ] {
        assert_eq!(api.send(Method::POST, &path, &bob, body).await.0, status, "{path}");
    }
    assert_eq!(api.send(Method::POST, &at("/delete"), &eve, json!({ "all": true })).await.0, StatusCode::NOT_FOUND);
    let (reads, _) = token(&api, &bob, json!({ "name": "reads", "scopes": "apps:read data:read apps:deploy" })).await;
    assert_eq!(api.send(Method::PATCH, &at(""), &reads, json!({ "paused": true })).await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.send(Method::POST, &at("/messages"), &reads, json!({ "body": "1" })).await.0, StatusCode::FORBIDDEN);

    let ((s, m), t) = tokio::join!(api.send(Method::POST, &sends, &bob, json!({ "body": "{}" })), works(vec![json!({ "ids": ["m1"] })]));
    assert_eq!((s, m), (StatusCode::CREATED, json!({ "id": "m1" })));
    assert_eq!(t[0], json!({ "do": "queue_send", "queue": "emails", "body": "{}", "delay": 0.0 }));

    let ((s, _), t) = tokio::join!(api.send(Method::PATCH, &one_queue, &bob, json!({ "paused": true })), works(vec![json!({ "changed": 1, "more": false })]));
    assert_eq!((s, &t[0]["edit"]), (StatusCode::NO_CONTENT, &json!("pause")));

    // In parts, until there are no more.
    let parts = vec![json!({ "changed": 500, "more": true }), json!({ "changed": 7, "more": false })];
    let ((s, r), t) = tokio::join!(api.send(Method::POST, &delete, &bob, json!({ "all": true })), works(parts));
    assert_eq!((s, r), (StatusCode::OK, json!({ "changed": 507 })));
    assert!(t[0] == t[1] && t[0]["edit"]["delete"]["sent_until"].is_u64(), "{t:?}");

    let one = json!({ "changed": 1, "more": false });
    let ((_, r), t) = tokio::join!(api.send(Method::POST, &retry, &bob, json!({ "ids": ["m1"] })), works(vec![one]));
    assert_eq!((r["changed"].as_u64(), &t[0]["edit"]["retry"]["ids"]), (Some(1), &json!(["m1"])));

    let (_, log) = api.get("/v1/audit-log?about=data", &admin).await;
    let log: Vec<_> = log.as_array().unwrap().iter().map(|e| (e["action"].as_str().unwrap(), e["detail"].as_str().unwrap())).collect();
    assert_eq!(
        log,
        [
            ("data.queue.retry", "emails: 1 message to be tried again"),
            ("data.queue.delete", "emails: 507 messages deleted"),
            ("data.queue.pause", "emails: paused"),
            ("data.queue.send", "emails: 1 message sent"),
        ]
    );
}

#[tokio::test]
async fn cron_jobs_next_and_last_runs() {
    use store::cron::{cell_id, run_key, LastRun, Owed, LAST, OWED, PAUSED};
    use store::kv::{cell_prefix, encode_ops, Epoch, LogName, Op, Owner, Segment};
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let carol = api.user(&admin, "carol@example.com").await;
    let (v1, sha1) = snapshot("cron");
    api.upload("bob", &bob, &sha1, &v1).await;
    let settings = "[[cron]]\nname = \"cleanup\"\nschedule = \"0 3 * * *\"\n\n[[cron]]\nname = \"report\"\nschedule = \"0 0 1 1 *\"\ntimezone = \"Asia/Dhaka\"\npath = \"/report\"\n\n[[queue]]\nname = \"emails\"\n\n[[kv]]\nbinding = \"CACHE\"\n";
    let (s, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha1, "settings": settings })).await;
    assert_eq!(s, StatusCode::CREATED, "{d}");
    let shop = app_id(&d);

    // What the app uses, for lists over all apps.
    let (_, apps) = api.get("/v1/apps", &bob).await;
    let uses = &apps[0]["live"]["settings"];
    assert_eq!((&uses["cron"], &uses["queues"], &uses["kv"], &uses["durable_objects"]), (&json!(["cleanup", "report"]), &json!(["emails"]), &json!(["CACHE"]), &json!([])));

    // `cleanup` failed twice and waits for its next try; `report` isn't armed yet.
    let prefix = cell_prefix(&shop, &format!("cron.{}", cell_id("cleanup")));
    let st = api.bucket.store.clone();
    let owner = Owner { node: "node-1".into(), epoch: 1, history: vec![Epoch { epoch: 1, from: 1 }] };
    st.put(&format!("{prefix}owner.json"), &serde_json::to_vec(&owner).unwrap()).unwrap();
    let last = LastRun { at: 1_000, started: 2_000, took: 30, attempt: 2, error: Some("500 boom".into()), manual: false };
    let write = |txid: u64, alarm: u64| {
        let owed = Owed { at: 1_000, due: 9_000, tried: 2, manual: false };
        let ops = [Op::Alarm(alarm), Op::Put(OWED.to_vec(), 0, serde_json::to_vec(&owed).unwrap()), Op::Put(LAST.to_vec(), 0, serde_json::to_vec(&last).unwrap())];
        let mut enc = Vec::new();
        encode_ops(&ops, &mut enc);
        st.put(&LogName { first: txid, last: txid, epoch: 1 }.key(&prefix), &Segment::encode(false, 1, txid, txid, &enc)).unwrap();
    };
    write(1, 9_000);
    let (s, jobs) = api.get("/v1/apps/shop/cron", &bob).await;
    assert_eq!(s, StatusCode::OK, "{jobs}");
    assert_eq!(
        jobs[0],
        json!({ "name": "cleanup", "schedule": "0 3 * * *", "timezone": null, "path": null, "paused": false, "next_run": 9_000, "retry": { "scheduled_at": 1_000, "tries": 2 },
                "last_run": { "scheduled_at": 1_000, "started_at": 2_000, "took_ms": 30, "attempt": 2, "error": "500 boom", "manual": false } })
    );
    assert_eq!((jobs[1]["path"].as_str(), &jobs[1]["last_run"], &jobs[1]["retry"]), (Some("/report"), &Value::Null, &Value::Null));
    let next = jobs[1]["next_run"].as_u64().unwrap();
    assert!(next > 1_790_000_000_000, "by its schedule");
    assert_eq!((next / 3_600_000 % 24, jobs[1]["timezone"].as_str()), (18, Some("Asia/Dhaka")), "midnight there");
    // Another alarm: the retry it owed is over.
    write(2, 10_000);
    let (_, jobs) = api.get("/v1/apps/shop/cron", &bob).await;
    assert_eq!((jobs[0]["next_run"].as_u64(), &jobs[0]["retry"]), (Some(10_000), &Value::Null));

    // Its runs: only the last from an older node, else those it kept.
    let runs = "/v1/apps/shop/cron/cleanup/runs";
    let (_, r) = api.get(runs, &bob).await;
    assert_eq!((r.as_array().unwrap().len(), r[0]["error"].as_str()), (1, Some("500 boom")));
    let put = |started: u64| {
        let run = LastRun { at: 1_000, started, took: 5, attempt: 1, error: None, manual: true };
        Op::Put(run_key(started).into_bytes(), 0, serde_json::to_vec(&run).unwrap())
    };
    let mut enc = Vec::new();
    encode_ops(&[put(900), put(12_000), Op::Put(PAUSED.to_vec(), 0, b"1".to_vec()), Op::Alarm(0)], &mut enc);
    st.put(&LogName { first: 3, last: 3, epoch: 1 }.key(&prefix), &Segment::encode(false, 1, 3, 3, &enc)).unwrap();
    let (_, r) = api.get(runs, &bob).await;
    let started: Vec<_> = r.as_array().unwrap().iter().map(|r| (r["started_at"].as_u64().unwrap(), r["manual"].as_bool().unwrap())).collect();
    assert_eq!(started, [(12_000, true), (900, true)]);
    let (_, jobs) = api.get("/v1/apps/shop/cron", &bob).await;
    assert_eq!((&jobs[0]["paused"], &jobs[0]["next_run"]), (&json!(true), &Value::Null));
    assert_eq!(api.get("/v1/apps/shop/cron/nope/runs", &bob).await.0, StatusCode::NOT_FOUND);

    // Changes go to a node.
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "node-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();
    let (job, run) = ("/v1/apps/shop/cron/cleanup", "/v1/apps/shop/cron/cleanup/run");
    assert_eq!(api.send(Method::POST, run, &bob, json!({})).await.0, StatusCode::SERVICE_UNAVAILABLE, "no node");
    api.get("/v1/node/work?node=node-1&wait=0", &node).await;
    let answers = |status: u16| {
        let (api, node) = (&api, &node);
        async move {
            let (_, w) = api.get("/v1/node/work?node=node-1&wait=10", node).await;
            let done = format!("/v1/node/work/{}", w["id"].as_str().unwrap());
            api.send(Method::POST, &done, node, json!({ "status": status, "body": { "error": "it is running right now" } })).await;
            w["task"].clone()
        }
    };
    let ((s, _), t) = tokio::join!(api.send(Method::POST, run, &bob, json!({})), answers(200));
    assert_eq!((s, t), (StatusCode::NO_CONTENT, json!({ "do": "cron_edit", "job": "cleanup", "edit": "run" })));
    let ((s, _), _) = tokio::join!(api.send(Method::POST, run, &bob, json!({})), answers(409));
    assert_eq!(s, StatusCode::CONFLICT);
    let ((s, _), t) = tokio::join!(api.send(Method::PATCH, job, &bob, json!({ "paused": false })), answers(200));
    assert_eq!((s, &t["edit"]), (StatusCode::NO_CONTENT, &json!("resume")));
    let (_, log) = api.get("/v1/audit-log?about=data", &admin).await;
    assert_eq!((log[0]["action"].as_str(), log[0]["detail"].as_str(), log[2]["detail"].as_str()), (Some("data.cron.resume"), Some("cleanup: resumed"), Some("cleanup: started by hand")));

    let (reads, _) = token(&api, &bob, json!({ "name": "reads", "scopes": "apps:read data:read" })).await;
    assert_eq!(api.send(Method::POST, run, &reads, json!({})).await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.send(Method::PATCH, "/v1/apps/shop/cron/nope", &bob, json!({ "paused": true })).await.0, StatusCode::NOT_FOUND);
    for path in ["/v1/apps/shop/cron", runs] {
        assert_eq!(api.get(path, &carol).await.0, StatusCode::NOT_FOUND);
    }
    assert_eq!(api.send(Method::POST, run, &carol, json!({})).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn serves_the_console_at_its_own_origin() {
    // Given: the console's build next to the service
    let dir = tempfile::tempdir().unwrap();
    let console = dir.path().join("console");
    std::fs::create_dir_all(console.join("assets")).unwrap();
    std::fs::write(console.join(api::app::SHELL), "<!doctype html>console shell").unwrap();
    std::fs::write(console.join("assets/app.js"), "console.log(1)").unwrap();
    let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.path().join("bucket")).unwrap());
    let db = api::db::open("sqlite::memory:").await.unwrap();
    let master = api::secrets::crypto::MasterKey::from_hex(&"5e".repeat(32)).unwrap();
    let state = AppState::new(db, Bucket::new(store), master, dir.path().to_path_buf(), 1 << 20, "http://deploy.test", None);
    let router = api::app::with_console(state, Some(&console));
    let get = |path: &'static str| {
        let router = router.clone();
        async move {
            let resp = router.oneshot(Request::get(path).body(Body::empty()).unwrap()).await.unwrap();
            let status = resp.status();
            let body = resp.into_body().collect().await.unwrap().to_bytes();
            (status, String::from_utf8_lossy(&body).into_owned())
        }
    };

    // Then: its files, and its page for every route it has
    assert_eq!(get("/assets/app.js").await, (StatusCode::OK, "console.log(1)".into()));
    for path in ["/", "/login", "/setup?code=x", "/console/apps/shop"] {
        assert_eq!(get(path).await, (StatusCode::OK, "<!doctype html>console shell".into()), "{path}");
    }

    // Then: the API keeps its paths, and a wrong API path isn't the console
    assert_eq!(get("/health").await, (StatusCode::OK, "ok".into()));
    assert_eq!(get("/v1/me").await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(get("/v1/nope").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get("/oauth/nope").await.0, StatusCode::NOT_FOUND);
    assert_ne!(get("/oauth/authorize").await.1, "<!doctype html>console shell");
}

/// The API with an admin, emails kept in memory.
async fn setup_mail(notify: Vec<String>) -> (Api, String, Arc<std::sync::Mutex<Vec<api::mail::Email>>>) {
    setup_mail_sites(notify, vec![]).await
}

async fn setup_mail_sites(notify: Vec<String>, sites: Vec<String>) -> (Api, String, Arc<std::sync::Mutex<Vec<api::mail::Email>>>) {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.path().join("bucket")).unwrap());
    let bucket = Bucket::new(store);
    let db = api::db::open("sqlite::memory:").await.unwrap();
    let master = api::secrets::crypto::MasterKey::from_hex(&"5e".repeat(32)).unwrap();
    let (mailer, sent) = api::mail::Mailer::memory(notify);
    let state = AppState::new(db, bucket.clone(), master, dir.path().to_path_buf(), 1 << 20, "http://deploy.test", None).with_mailer(mailer).with_site_origins(sites);
    let admin = first_admin(&state).await;
    sent.lock().unwrap().clear();
    (Api { tokens: state.tokens.clone(), apps: state.apps.clone(), router: api::app::router(state), bucket, _dir: dir }, admin, sent)
}

async fn request_invite(api: &Api, body: Value) -> (StatusCode, Value) {
    api.call(Method::POST, "/v1/invite-requests", None, Body::from(body.to_string()), "application/json").await
}

#[tokio::test]
async fn new_users_and_new_links_are_emailed() {
    // Given a server that sends email
    let (api, admin, sent) = setup_mail(vec![]).await;
    // When an admin adds a user
    let (s, created) = api.send(Method::POST, "/v1/users", &admin, json!({ "email": "Bob@Example.com" })).await;
    // Then bob gets the link to set a password, and the answer says so
    assert_eq!((s, created["emailed"].as_bool()), (StatusCode::CREATED, Some(true)), "{created}");
    let mails = sent.lock().unwrap().clone();
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0].to, "bob@example.com");
    assert!(mails[0].text.contains(created["setup_url"].as_str().unwrap()), "{}", mails[0].text);

    // When an admin makes a new link for bob
    let (s, invite) = api.send(Method::POST, "/v1/users/bob@example.com/invite", &admin, json!({})).await;
    // Then that one is emailed too
    assert_eq!((s, invite["emailed"].as_bool()), (StatusCode::OK, Some(true)));
    let last = sent.lock().unwrap().last().cloned().unwrap();
    assert!(last.text.contains(invite["setup_url"].as_str().unwrap()));
    assert_eq!(last.subject, "Set your Dart on Demand password");
}

/// The next email sent, which may take a moment.
async fn next_mail(sent: &Arc<std::sync::Mutex<Vec<api::mail::Email>>>) -> api::mail::Email {
    for _ in 0..200 {
        if !sent.lock().unwrap().is_empty() {
            return sent.lock().unwrap().remove(0);
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("no email came");
}

/// The code in the link an email has.
fn code_in(mail: &api::mail::Email) -> String {
    mail.text.split("code=").nth(1).unwrap().split_whitespace().next().unwrap().to_string()
}

async fn open(api: &Api, path: &str, body: Value) -> (StatusCode, Value) {
    api.call(Method::POST, path, None, Body::from(body.to_string()), "application/json").await
}

#[tokio::test]
async fn a_forgotten_password_is_reset_by_email() {
    let (api, admin, sent) = setup_mail(vec![]).await;
    let (_, created) = api.send(Method::POST, "/v1/users", &admin, json!({ "email": "bob@example.com" })).await;
    accept(&api, &created, "correct horse battery").await;
    sent.lock().unwrap().clear();
    let ask = |email: &'static str| open(&api, "/v1/password-resets", json!({ "email": email }));

    // The same answer with and without an account; only one gets an email.
    let nobody = ask("nobody@example.com").await;
    assert_eq!((nobody.0, &nobody), (StatusCode::ACCEPTED, &ask("Bob@Example.com").await));
    let mail = next_mail(&sent).await;
    assert_eq!(mail.to, "bob@example.com");
    let new = "another long password";
    let link = json!({ "setup_url": format!("/setup?code={}", code_in(&mail)) });
    assert_eq!(accept(&api, &link, new).await.0, StatusCode::NO_CONTENT);
    assert_eq!(accept(&api, &link, new).await.0, StatusCode::NOT_FOUND, "once");
    assert!(sign_in(&api, "bob@example.com", new, None).await.is_ok());

    // Nobody can flood an inbox, whether it has an account or not.
    for email in ["bob@example.com", "nobody@example.com"] {
        assert_eq!(ask(email).await.0, StatusCode::ACCEPTED);
        assert_eq!(ask(email).await.0, StatusCode::ACCEPTED);
        assert_eq!(ask(email).await.0, StatusCode::TOO_MANY_REQUESTS, "{email}");
    }
    let (api, _) = setup(1 << 20).await;
    let (s, e) = open(&api, "/v1/password-resets", json!({ "email": "bob@example.com" })).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "no email: {e}");
}

#[tokio::test]
async fn you_change_your_email_address() {
    let (api, admin, sent) = setup_mail(vec![]).await;
    let (_, created) = api.send(Method::POST, "/v1/users", &admin, json!({ "email": "bob@example.com" })).await;
    let pw = "correct horse battery";
    let bob = accept(&api, &created, pw).await.1.unwrap();
    let old_link = api.send(Method::POST, "/v1/users/bob@example.com/invite", &admin, json!({})).await.1;
    sent.lock().unwrap().clear();
    let change = |email: &'static str, pw: &'static str| {
        let (api, bob) = (&api, bob.clone());
        async move { console(api, Method::POST, "/v1/me/email", Some(&bob), true, Some(json!({ "email": email, "password": pw }))).await.0 }
    };
    assert_eq!(change("rob@example.com", "wrong").await, StatusCode::BAD_REQUEST);
    assert_eq!(change("admin@example.com", pw).await, StatusCode::CONFLICT);
    assert_eq!(change("typo@example.com", pw).await, StatusCode::ACCEPTED);
    let typo = next_mail(&sent).await;
    assert_eq!(change("rob@example.com", pw).await, StatusCode::ACCEPTED);
    let mail = next_mail(&sent).await;
    assert_eq!(mail.to, "rob@example.com");

    // Nothing changes until the link is opened, and only the last one works.
    assert!(sign_in(&api, "bob@example.com", pw, None).await.is_ok());
    let confirm = |code: String| open(&api, "/v1/email-changes", json!({ "code": code }));
    assert_eq!(confirm(code_in(&typo)).await.0, StatusCode::NOT_FOUND);
    let (s, v) = confirm(code_in(&mail)).await;
    assert_eq!((s, v["email"].as_str()), (StatusCode::OK, Some("rob@example.com")));
    assert_eq!(confirm(code_in(&mail)).await.0, StatusCode::NOT_FOUND);
    let told = next_mail(&sent).await;
    assert!(told.to == "bob@example.com" && told.text.contains("rob@example.com"), "{told:?}");
    assert!(sign_in(&api, "rob@example.com", pw, None).await.is_ok());
    assert_eq!(sign_in(&api, "bob@example.com", pw, None).await.unwrap_err(), "unauthorized");
    assert_eq!(accept(&api, &old_link, "a thief's password").await.0, StatusCode::NOT_FOUND, "links to the old inbox end");

    // An admin changes it without a link; others can't.
    let patch = |token: String, email: &'static str, new: &'static str| {
        let api = &api;
        async move { api.patch(&format!("/v1/users/{email}"), &token, json!({ "email": new })).await }
    };
    let ci = api.tokens.issue(created["user"]["id"].as_i64().unwrap(), "ci").await.unwrap();
    assert_eq!(patch(ci, "rob@example.com", "x@example.com").await.0, StatusCode::FORBIDDEN);
    assert_eq!(patch(admin.clone(), "rob@example.com", "admin@example.com").await.0, StatusCode::CONFLICT);
    let (s, v) = patch(admin.clone(), "rob@example.com", "Robert@Example.com").await;
    assert_eq!((s, v["email"].as_str()), (StatusCode::OK, Some("robert@example.com")), "{v}");
    assert_eq!(next_mail(&sent).await.to, "rob@example.com");
    let (_, t) = api.send(Method::POST, "/v1/tokens", &admin, json!({ "name": "n", "expires_in_days": 5 })).await;
    let narrow = t["token"].as_str().unwrap().to_string();
    assert_eq!(patch(narrow, "admin@example.com", "mine@example.com").await.0, StatusCode::FORBIDDEN, "it could then reset the password");
}

#[tokio::test]
async fn invite_requests_go_to_the_admins() {
    // Given a server that sends email, with no API_NOTIFY_EMAIL
    let (api, _, sent) = setup_mail(vec![]).await;
    // When someone asks for an account
    let (s, _) = request_invite(&api, json!({ "email": "Carol@Example.com", "name": "Carol\r\nBcc: x@evil.test", "note": "side project" })).await;
    // Then every admin gets an email saying who and how to add them
    assert_eq!(s, StatusCode::ACCEPTED);
    let mails = sent.lock().unwrap().clone();
    assert_eq!(mails.len(), 1);
    assert_eq!((mails[0].to.as_str(), mails[0].subject.as_str()), ("admin@example.com", "Invite request from carol@example.com"));
    assert!(mails[0].text.contains("/console/users?invite=carol%40example.com"), "{}", mails[0].text);
    assert!(mails[0].text.contains("side project"));
    assert!(!mails[0].text.contains("\r\nBcc"), "the name is one line: {}", mails[0].text);

    // When it isn't an email address
    let (s, _) = request_invite(&api, json!({ "email": "nope" })).await;
    // Then it's refused, and nothing is sent
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(sent.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn invite_requests_go_to_api_notify_email_when_set() {
    // Given API_NOTIFY_EMAIL
    let (api, _, sent) = setup_mail(vec!["owner@example.com".into()]).await;
    // When someone asks
    let (s, _) = request_invite(&api, json!({ "email": "dave@example.com" })).await;
    // Then only that address hears of it
    assert_eq!(s, StatusCode::ACCEPTED);
    let to: Vec<String> = sent.lock().unwrap().iter().map(|m| m.to.clone()).collect();
    assert_eq!(to, ["owner@example.com"]);
}

#[tokio::test]
async fn invite_requests_are_limited() {
    // Given a server that sends email
    let (api, _, sent) = setup_mail(vec![]).await;
    // When 30 requests arrive within the hour (tests have no client address,
    // so only the limit for everyone applies)
    for i in 0..30 {
        let (s, _) = request_invite(&api, json!({ "email": format!("p{i}@example.com") })).await;
        assert_eq!(s, StatusCode::ACCEPTED);
    }
    // Then the next is refused, without an email
    let (s, v) = request_invite(&api, json!({ "email": "late@example.com" })).await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::TOO_MANY_REQUESTS, Some("too_many")));
    assert_eq!(sent.lock().unwrap().len(), 30);
}

#[tokio::test]
async fn invite_requests_need_email() {
    // Given a server without email
    let (api, admin) = setup(1 << 20).await;
    // When someone asks for an account
    let (s, v) = request_invite(&api, json!({ "email": "erin@example.com" })).await;
    // Then they're told to ask the admin directly
    assert_eq!((s, v["code"].as_str()), (StatusCode::SERVICE_UNAVAILABLE, Some("unavailable")), "{v}");
    // And adding a user still works, with the link in the answer only
    let (s, created) = api.send(Method::POST, "/v1/users", &admin, json!({ "email": "erin@example.com" })).await;
    assert_eq!((s, created["emailed"].as_bool()), (StatusCode::CREATED, Some(false)));
}

/// A browser request from `origin`: (status, allowed origin header).
async fn from_site(api: &Api, method: Method, origin: &str, body: Option<Value>) -> (StatusCode, Option<String>) {
    let req = Request::builder()
        .method(method)
        .uri("/v1/invite-requests")
        .header("origin", origin)
        .header("content-type", "application/json")
        .header("access-control-request-method", "POST");
    let body = body.map_or(Body::empty(), |b| Body::from(b.to_string()));
    let resp = api.router.clone().oneshot(req.body(body).unwrap()).await.unwrap();
    let allowed = resp.headers().get("access-control-allow-origin").map(|v| v.to_str().unwrap().to_string());
    (resp.status(), allowed)
}

#[tokio::test]
async fn the_landing_page_may_send_invite_requests() {
    // Given a landing page on another domain in API_SITE_ORIGINS
    let site = "https://site.example.com";
    let (api, _, sent) = setup_mail_sites(vec![], vec![site.into()]).await;
    // When the browser checks first, then sends the request
    let (s, allowed) = from_site(&api, Method::OPTIONS, site, None).await;
    assert_eq!((s, allowed.as_deref()), (StatusCode::NO_CONTENT, Some(site)));
    let (s, allowed) = from_site(&api, Method::POST, site, Some(json!({ "email": "fay@example.com" }))).await;
    // Then it goes through, and the page may read the answer
    assert_eq!((s, allowed.as_deref()), (StatusCode::ACCEPTED, Some(site)));
    assert_eq!(sent.lock().unwrap().len(), 1);
    // And an error too, so the page can say why
    let (s, allowed) = from_site(&api, Method::POST, site, Some(json!({ "email": "nope" }))).await;
    assert_eq!((s, allowed.as_deref()), (StatusCode::BAD_REQUEST, Some(site)));

    // When another site tries
    let (s, allowed) = from_site(&api, Method::OPTIONS, "https://evil.example.com", None).await;
    // Then the browser gets no permission
    assert_eq!((s, allowed), (StatusCode::NO_CONTENT, None));
}

/// A server with no accounts yet, as after a fresh install.
async fn fresh() -> (Api, AppState) {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.path().join("bucket")).unwrap());
    let bucket = Bucket::new(store);
    let db = api::db::open("sqlite::memory:").await.unwrap();
    let master = api::secrets::crypto::MasterKey::from_hex(&"5e".repeat(32)).unwrap();
    let state = AppState::new(db, bucket.clone(), master, dir.path().to_path_buf(), 1 << 20, "http://deploy.test", None);
    (Api { tokens: state.tokens.clone(), apps: state.apps.clone(), router: api::app::router(state.clone()), bucket, _dir: dir }, state)
}

#[tokio::test]
async fn first_run_creates_the_admin_in_the_browser() {
    let (api, state) = fresh().await;
    let file = api._dir.path().join("setup-code");
    let (s, _, v) = console(&api, Method::GET, "/v1/setup", None, false, None).await;
    assert_eq!((s, v["needed"].as_bool()), (StatusCode::OK, Some(true)));
    let (s, headers, _) = api.web(Method::GET, "/login", None, None).await;
    assert_eq!((s, headers["location"].to_str().unwrap()), (StatusCode::SEE_OTHER, "/welcome"), "no accounts: sign-in goes to setup");

    // The code is saved, and a restart keeps it, so a printed link still works.
    let code = state.setup.prepare(Some(&file)).await.unwrap().expect("a setup code");
    assert_eq!(std::fs::read_to_string(&file).unwrap().trim(), code);
    assert_eq!(state.setup.prepare(Some(&file)).await.unwrap().as_deref(), Some(code.as_str()));

    let pw = "correct horse battery staple";
    let admin = |code: &str, pw: &str| Some(json!({ "code": code, "email": "Ada@Example.com", "password": pw }));
    let (s, _, _) = console(&api, Method::POST, "/v1/setup", None, false, admin("0".repeat(32).as_str(), pw)).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "a wrong code");
    let (s, _, _) = console(&api, Method::POST, "/v1/setup", None, false, admin(&code, "short")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "a weak password");
    assert_eq!(console(&api, Method::GET, "/v1/setup", None, false, None).await.2["needed"], json!(true), "nothing made yet");
    let (s, cookie, _) = console(&api, Method::POST, "/v1/setup", None, false, admin(&code, pw)).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let cookie = cookie.expect("signed in");
    let (_, _, me) = console(&api, Method::GET, "/v1/me", Some(&cookie), false, None).await;
    assert_eq!((me["email"].as_str(), me["admin"].as_bool()), (Some("ada@example.com"), Some(true)));
    assert_eq!(me["teams"][0]["name"], json!("ada"));
    assert!(!file.exists(), "the code is gone once used");
    assert_eq!(console(&api, Method::GET, "/v1/setup", None, false, None).await.2["needed"], json!(false));
    let (s, _, _) = console(&api, Method::POST, "/v1/setup", None, false, admin(&code, pw)).await;
    assert_eq!(s, StatusCode::CONFLICT, "only once");

    // A restart with accounts makes no code.
    assert_eq!(state.setup.prepare(Some(&file)).await.unwrap(), None);

    // Changing the password needs the current one.
    let change = |current: &str, new: &str| Some(json!({ "current": current, "new": new }));
    let (s, _, _) = console(&api, Method::PUT, "/v1/me/password", Some(&cookie), true, change("wrong one!!", "a new long password")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _, _) = console(&api, Method::PUT, "/v1/me/password", Some(&cookie), true, change(pw, "a new long password")).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let again = Some(json!({ "email": "ada@example.com", "password": "a new long password" }));
    assert_eq!(console(&api, Method::POST, "/v1/session", None, false, again).await.0, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn admins_manage_accounts() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let carol = api.user(&admin, "carol@example.com").await;
    let dave = api.user(&admin, "dave@example.com").await;

    let (s, list) = api.get("/v1/users", &admin).await;
    assert_eq!(s, StatusCode::OK);
    let bob_row = list.as_array().unwrap().iter().find(|u| u["email"] == "bob@example.com").unwrap().clone();
    assert_eq!((bob_row["has_password"].clone(), bob_row["teams"].clone()), (json!(false), json!(["bob"])));
    assert_eq!(api.get("/v1/users", &bob).await.0, StatusCode::FORBIDDEN);

    // Admin or not; the last admin stays one.
    let (s, v) = api.patch("/v1/users/bob@example.com", &admin, json!({ "admin": true })).await;
    assert_eq!((s, v["admin"].clone()), (StatusCode::OK, json!(true)));
    let (s, _) = api.patch("/v1/users/bob@example.com", &admin, json!({ "admin": false })).await;
    assert_eq!(s, StatusCode::OK);
    let (s, v) = api.patch("/v1/users/admin@example.com", &admin, json!({ "admin": false })).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(api.patch("/v1/users/carol@example.com", &bob, json!({ "admin": true })).await.0, StatusCode::FORBIDDEN);

    // Removing: not yourself; not the only owner of a team others are in;
    // not the only one in a team with apps.
    assert_eq!(api.send(Method::DELETE, "/v1/users/admin@example.com", &admin, json!({})).await.0, StatusCode::CONFLICT);
    assert_eq!(api.send(Method::POST, "/v1/teams", &carol, json!({ "name": "acme" })).await.0, StatusCode::CREATED);
    let add = json!({ "email": "dave@example.com" });
    assert_eq!(api.send(Method::POST, "/v1/teams/acme/members", &carol, add).await.0, StatusCode::OK);
    assert_eq!(api.send(Method::POST, "/v1/team-invitations/acme", &dave, json!({})).await.0, StatusCode::OK);
    let (s, v) = api.send(Method::DELETE, "/v1/users/carol@example.com", &admin, json!({})).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(v["error"].as_str().unwrap().contains("acme"), "{v}");
    let (data, sha) = snapshot("bobs");
    api.upload("bob", &bob, &sha, &data).await;
    assert_eq!(api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await.0, StatusCode::CREATED);
    let (s, v) = api.send(Method::DELETE, "/v1/users/bob@example.com", &admin, json!({})).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(v["error"].as_str().unwrap().contains("shop"), "{v}");

    // Dave goes: his token stops working, his empty personal team goes, and
    // acme keeps carol.
    assert_eq!(api.send(Method::DELETE, "/v1/users/dave@example.com", &admin, json!({})).await.0, StatusCode::NO_CONTENT);
    assert_eq!(api.get("/v1/me", &dave).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(api.get("/v1/teams/dave/members", &admin).await.0, StatusCode::NOT_FOUND);
    let (_, members) = api.get("/v1/teams/acme/members", &carol).await;
    assert_eq!(members.as_array().unwrap().len(), 1);
    assert_eq!(api.send(Method::DELETE, "/v1/users/dave@example.com", &admin, json!({})).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn admins_pause_and_resume_nodes() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (s, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "eu-1", "allow_http": true })).await;
    assert_eq!(s, StatusCode::CREATED, "{n}");
    let node = n["token"].as_str().unwrap().to_string();
    assert!(n["join_command"].as_str().unwrap().contains(&format!("--join http://deploy.test --token {node}")), "{n}");
    let report = json!({ "cores": 4, "idle_timeout_secs": 20, "target": "linux-x64", "dart": "3.14.1", "version": "v0.5.0",
        "apps": [{ "name": "shop", "state": "idle", "cpu_percent": 2.0, "mem_bytes": 1000, "in_flight": 0, "idle_secs": 1, "requests": 5, "starts": 1, "crashes": 0 },
                 { "name": "blog", "state": "stopped", "in_flight": 0, "idle_secs": 99, "requests": 0, "starts": 0, "crashes": 0 }] });
    let (_, answer) = api.send(Method::POST, "/v1/node/report", &node, report.clone()).await;
    assert_eq!(answer["paused"], json!(false));

    // The fleet: what each node said last.
    let (s, nodes) = api.get("/v1/nodes", &admin).await;
    assert_eq!(s, StatusCode::OK);
    let live = &nodes[0]["live"];
    assert_eq!((live["online"].clone(), live["version"].clone(), live["apps"].clone(), live["apps_running"].clone()), (json!(true), json!("v0.5.0"), json!(2), json!(1)));
    assert_eq!(api.get("/v1/nodes", &bob).await.0, StatusCode::FORBIDDEN);

    // Paused: the node hears it in its next report's answer.
    assert_eq!(api.patch("/v1/nodes/eu-1", &bob, json!({ "paused": true })).await.0, StatusCode::FORBIDDEN);
    let (s, v) = api.patch("/v1/nodes/eu-1", &admin, json!({ "paused": true })).await;
    assert_eq!((s, v["paused"].clone()), (StatusCode::OK, json!(true)));
    assert_eq!(api.send(Method::POST, "/v1/node/report", &node, report.clone()).await.1["paused"], json!(true));
    api.patch("/v1/nodes/eu-1", &admin, json!({ "paused": false })).await;
    assert_eq!(api.send(Method::POST, "/v1/node/report", &node, report).await.1["paused"], json!(false));
    assert_eq!(api.patch("/v1/nodes/nope", &admin, json!({ "paused": true })).await.0, StatusCode::NOT_FOUND);

    // Apps in a folder: no shared storage, so no machine can join yet.
    let (_, storage) = api.get("/v1/storage", &admin).await;
    assert_eq!(storage["shared"], json!(false));
    assert_eq!(api.get("/v1/node/config", &node).await.0, StatusCode::CONFLICT);
    assert_eq!(api.get("/v1/node/config", &admin).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_main_node_is_never_paused_or_removed() {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.path().join("bucket")).unwrap());
    let bucket = Bucket::new(store);
    let db = api::db::open("sqlite::memory:").await.unwrap();
    let master = api::secrets::crypto::MasterKey::from_hex(&"5e".repeat(32)).unwrap();
    let state = AppState::new(db, bucket.clone(), master, dir.path().to_path_buf(), 1 << 20, "http://deploy.test", None);
    let admin = first_admin(&state).await;
    let main = state.nodes.create(None, api::nodes::model::CreateNode { name: "home".into(), allow_http: true }).await.unwrap();
    let api = Api { tokens: state.tokens.clone(), apps: state.apps.clone(), router: api::app::router(state.clone()), bucket, _dir: dir };
    assert_eq!(api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "eu-1", "allow_http": true })).await.0, StatusCode::CREATED);

    // Paused before it was marked: marking it main resumes it.
    api.patch("/v1/nodes/home", &admin, json!({ "paused": true })).await;
    assert_eq!(state.nodes.mark_main(&main.token).await.unwrap(), "home");
    let (_, nodes) = api.get("/v1/nodes", &admin).await;
    let home = nodes.as_array().unwrap().iter().find(|n| n["name"] == "home").unwrap().clone();
    assert_eq!((home["main"].clone(), home["paused"].clone()), (json!(true), json!(false)));

    let (s, v) = api.patch("/v1/nodes/home", &admin, json!({ "paused": true })).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(api.patch("/v1/nodes/home", &admin, json!({ "paused": false })).await.0, StatusCode::OK, "resuming is harmless");
    assert_eq!(api.send(Method::DELETE, "/v1/nodes/home", &admin, json!({})).await.0, StatusCode::CONFLICT);

    // Other nodes still can be.
    assert_eq!(api.patch("/v1/nodes/eu-1", &admin, json!({ "paused": true })).await.0, StatusCode::OK);
    assert_eq!(api.send(Method::DELETE, "/v1/nodes/eu-1", &admin, json!({})).await.0, StatusCode::NO_CONTENT);
    // Only a real node token can be marked.
    assert!(state.nodes.mark_main("dodn_not-a-token").await.is_err());
}

#[tokio::test]
async fn secrets_are_sealed_into_the_bucket() {
    let (api, state) = fresh().await;
    let admin = first_admin(&state).await;
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "eu-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();

    // Only nodes get the env key.
    assert_eq!(api.get("/v1/node/env-key", &admin).await.0, StatusCode::UNAUTHORIZED);
    let (s, k) = api.get("/v1/node/env-key", &node).await;
    assert_eq!(s, StatusCode::OK);
    let key = store::envseal::EnvKey::from_hex(k["key"].as_str().unwrap()).unwrap();
    assert_ne!(k["key"], "5e".repeat(32), "not the master key");

    // Each change seals the values into the bucket, at its revision.
    let (_, e) = api.patch("/v1/apps/shop/env", &admin, json!({ "set": { "DB_PASSWORD": "hunter2" } })).await;
    let shop = app_id(&e);
    let sealed = api.bucket.get_env(&shop, 1).unwrap().expect("sealed at revision 1");
    assert!(!sealed.windows(7).any(|w| w == b"hunter2"));
    assert_eq!(key.open(&shop, 1, &sealed).unwrap()["DB_PASSWORD"], "hunter2");
    api.patch("/v1/apps/shop/env", &admin, json!({ "set": { "DB_PASSWORD": "new" } })).await;
    assert_eq!(key.open(&shop, 2, &api.bucket.get_env(&shop, 2).unwrap().unwrap()).unwrap()["DB_PASSWORD"], "new");
    assert_eq!(api.bucket.get_env(&shop, 1).unwrap(), None, "older revisions go");

    // Missing from the bucket (set before an update, or while it was down):
    // sealed when the service starts.
    api.bucket.store.delete(&format!("apps/{shop}/env/2.sealed")).unwrap();
    assert_eq!(state.secrets.seal_missing().await.unwrap(), 1);
    assert_eq!(key.open(&shop, 2, &api.bucket.get_env(&shop, 2).unwrap().unwrap()).unwrap()["DB_PASSWORD"], "new");
    assert_eq!(state.secrets.seal_missing().await.unwrap(), 0);

    // A removed node keeps the key it had, so the others get a new one and
    // everything is sealed again with it.
    api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "gone", "allow_http": true })).await;
    assert_eq!(api.send(Method::DELETE, "/v1/nodes/gone", &admin, json!({})).await.0, StatusCode::NO_CONTENT);
    let (_, k) = api.get("/v1/node/env-key", &node).await;
    let new = store::envseal::EnvKey::from_hex(k["key"].as_str().unwrap()).unwrap();
    assert_ne!(new.id(), key.id());
    let sealed = || api.bucket.get_env(&shop, 2).unwrap().unwrap();
    for _ in 0..200 {
        if new.open(&shop, 2, &sealed()).is_ok() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(new.open(&shop, 2, &sealed()).unwrap()["DB_PASSWORD"], "new");
    assert!(key.open(&shop, 2, &sealed()).is_err());
    // Nodes hear about it in the answer to their report.
    let report = json!({ "cores": 1, "idle_timeout_secs": 1, "apps": [] });
    let (_, a) = api.send(Method::POST, "/v1/node/report", &node, report).await;
    assert_eq!((&a["env_key"], &a["api_url"]), (&json!(new.id()), &Value::Null));
    // Removing a node that isn't there changes nothing.
    assert_eq!(api.send(Method::DELETE, "/v1/nodes/gone", &admin, json!({})).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.get("/v1/node/env-key", &node).await.1, k);
}

#[tokio::test]
async fn machines_join_over_plain_http_only_when_allowed() {
    let (api, state) = fresh().await;
    let admin = first_admin(&state).await;
    let add = |name: &str, http: bool| {
        let (api, admin, body) = (&api, &admin, json!({ "name": name, "allow_http": http }));
        async move { api.send(Method::POST, "/v1/nodes", admin, body).await }
    };
    let (s, e) = add("eu-1", false).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(e["error"].as_str().unwrap().contains("HTTPS"), "{e}");
    let (_, n) = add("eu-1", true).await;
    assert!(n["join_command"].as_str().unwrap().ends_with(" --allow-http"), "{n}");

    // With a domain: HTTPS, and nodes that joined before hear about it.
    state.site.set_public_url("https://deploy.test");
    let (s, m) = add("eu-2", false).await;
    assert_eq!(s, StatusCode::CREATED);
    assert!(m["join_command"].as_str().unwrap().contains("--join https://deploy.test --token dodn_"));
    assert!(!m["join_command"].as_str().unwrap().contains("--allow-http"));
    let report = json!({ "cores": 1, "idle_timeout_secs": 1, "apps": [], "plain_http": true });
    let (_, a) = api.send(Method::POST, "/v1/node/report", n["token"].as_str().unwrap(), report).await;
    assert_eq!(a["api_url"], "https://deploy.test");
    let (_, nodes) = api.get("/v1/nodes", &admin).await;
    assert_eq!(nodes[0]["live"]["plain_http"], true);
}

#[tokio::test]
async fn pages_are_kept_from_other_sites() {
    let (api, state) = fresh().await;
    first_admin(&state).await;
    for path in ["/", "/login", "/docs", "/health", "/v1/me"] {
        let (_, h, body) = api.web(Method::GET, path, None, None).await;
        assert_eq!((header(&h, "x-frame-options"), header(&h, "x-content-type-options")), ("DENY".into(), "nosniff".into()), "{path}");
        assert!(header(&h, "content-security-policy").contains("frame-ancestors 'none'"), "{path}");
        if path == "/docs" {
            assert!(body.contains("integrity=\"sha384-") && !body.contains("$spec"));
        }
    }

    // A form from another site, even a sibling domain, isn't taken.
    let post = |site: Option<&'static str>| {
        let mut r = Request::post("/login").header("content-type", "application/x-www-form-urlencoded");
        if let Some(s) = site {
            r = r.header("sec-fetch-site", s);
        }
        let req = r.body(Body::from("email=a%40example.com&password=x&next=%2F")).unwrap();
        let router = api.router.clone();
        async move { router.oneshot(req).await.unwrap().status() }
    };
    for site in ["cross-site", "same-site"] {
        assert_eq!(post(Some(site)).await, StatusCode::FORBIDDEN, "{site}");
    }
    assert_eq!(post(Some("same-origin")).await, StatusCode::UNAUTHORIZED);
    assert_eq!(post(None).await, StatusCode::UNAUTHORIZED);

    // Over HTTPS the cookie is one no other host can set.
    state.site.set_public_url("https://deploy.test");
    let me = state.tokens.authenticate(&state.tokens.issue(1, "t").await.unwrap()).await.unwrap();
    let (raw, _) = state.login.new_session(me.id(), &Default::default()).await.unwrap();
    let get = |cookie: String| {
        let api = &api;
        async move { api.web(Method::GET, "/v1/me", Some(&cookie), None).await.0 }
    };
    assert_eq!(get(format!("__Host-dod_session={raw}")).await, StatusCode::OK);
    assert_eq!(get(format!("dod_session={raw}")).await, StatusCode::UNAUTHORIZED);
    let (_, h, _) = api.web(Method::POST, "/logout", None, Some("csrf=x")).await;
    let set = header(&h, "set-cookie");
    assert!(set.starts_with("__Host-dod_session=") && set.ends_with("; Secure") && set.contains("Path=/;") && !set.contains("Domain"));
}

/// A Caddy admin socket that keeps every configuration it's given.
fn fake_caddy(dir: &std::path::Path) -> (std::path::PathBuf, Arc<std::sync::Mutex<Vec<String>>>) {
    let sock = dir.join("caddy.sock");
    let loaded: Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    let keep = loaded.clone();
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 65536];
            // Headers, then Content-Length bytes.
            loop {
                let n = s.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let len: usize = head
                        .lines()
                        .find_map(|l| l.to_lowercase().strip_prefix("content-length: ").map(|v| v.trim().parse().unwrap()))
                        .unwrap_or(0);
                    if body.len() >= len {
                        keep.lock().unwrap().push(body.to_string());
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        }
    });
    (sock, loaded)
}

#[tokio::test]
async fn domains_are_set_by_admins_through_caddy() {
    let (api, state) = fresh().await;
    let admin = first_admin(&state).await;
    let bob = api.user(&admin, "bob@example.com").await;

    // Without Caddy: shown, not changed.
    let (s, d) = api.get("/v1/domains", &admin).await;
    assert_eq!(s, StatusCode::OK, "{d}");
    assert_eq!((d["managed"].as_bool(), d["https"]["state"].as_str()), (Some(false), Some("off")));
    assert_eq!(api.get("/v1/domains", &bob).await.0, StatusCode::FORBIDDEN);
    let (s, _) = api.send(Method::PUT, "/v1/domains", &admin, json!({ "console_domain": "deploy.example.com" })).await;
    assert_eq!(s, StatusCode::CONFLICT);

    // With Caddy: it gets the whole configuration at start.
    let dir = tempfile::tempdir().unwrap();
    let (sock, loaded) = fake_caddy(dir.path());
    let domains = state.domains.clone().with_config(api::domains::DomainConfig {
        caddy_admin: Some(sock),
        public_ip: Some("203.0.113.7".into()),
        api_addr: "127.0.0.1:8100".into(),
        node_addr: "127.0.0.1:8080".into(),
        public_url: "http://203.0.113.7".into(),
        app_url: store::url::AppUrls::parse("http://{app}.203.0.113.7.sslip.io").ok(),
        ..Default::default()
    });
    domains.start().await.unwrap();
    let c = loaded.lock().unwrap().last().cloned().unwrap();
    assert!(c.contains("http://*.203.0.113.7.sslip.io {"), "{c}");
    assert!(c.contains("ask http://127.0.0.1:8100/caddy/ask"));
    assert_eq!(state.site.public_url(), "http://203.0.113.7");

    // Bad names are refused before anything is checked.
    for bad in ["https://deploy.example.com", "203.0.113.7", "localhost"] {
        let (s, _) = api.send(Method::PUT, "/v1/domains", &admin, json!({ "console_domain": bad })).await;
        assert_eq!(s, StatusCode::CONFLICT, "the router's state has no Caddy: {bad}");
    }
    let me = state.tokens.authenticate(&admin).await.unwrap();
    for bad in ["https://deploy.example.com", "203.0.113.7", "localhost"] {
        let r = domains.update(&me, api::domains::model::UpdateDomains { console_domain: Some(bad.into()), apps_domain: None, email: None }).await;
        assert!(matches!(r, Err(api::error::ApiError::BadRequest(_))), "{bad}");
    }
    let same = api::domains::model::UpdateDomains { console_domain: Some("example.com".into()), apps_domain: Some("*.example.com".into()), email: None };
    assert!(domains.update(&me, same).await.unwrap_err().to_string().contains("can't be both"));

    // Caddy's question: no certificates for names that aren't ours.
    let (s, _) = api.call(Method::GET, "/caddy/ask?domain=shop.example.com", None, Body::empty(), "").await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert_eq!(api.call(Method::GET, "/.well-known/dod-check/nope", None, Body::empty(), "").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_admin_can_look_for_a_newer_release() {
    let (_, state) = fresh().await;
    let dir = tempfile::tempdir().unwrap();
    let on = state.clone().with_updates(api::updates::UpdateConfig { repo: Some("me/none".into()), current: "v0.8.0".into() });
    let api = Api { tokens: state.tokens.clone(), apps: state.apps.clone(), router: api::app::router(on.clone()), bucket: Bucket::new(Arc::new(FsStore::open(dir.path()).unwrap())), _dir: dir };
    let admin = first_admin(&state).await;
    let bob = api.user(&admin, "bob@example.com").await;
    // Checked a moment ago: that answer, without asking GitHub again. A patch
    // is an update too.
    on.updates.set_latest("v0.8.1");
    let (s, u) = api.send(Method::POST, "/v1/updates/check", &admin, json!(null)).await;
    assert_eq!((s, u["latest"].as_str(), u["available"].as_bool()), (StatusCode::OK, Some("v0.8.1"), Some(true)));
    assert_eq!(api.send(Method::POST, "/v1/updates/check", &bob, json!(null)).await.0, StatusCode::FORBIDDEN);

    // With checks off, it says so.
    let off = Api { router: api::app::router(state.with_updates(api::updates::UpdateConfig { repo: None, current: "v0.8.0".into() })), ..api };
    let (s, e) = off.send(Method::POST, "/v1/updates/check", &admin, json!(null)).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(e.to_string().contains("API_UPDATE_CHECK"), "{e}");
}

#[tokio::test]
async fn every_machine_updates_with_the_main_one_last() {
    let (_, state) = fresh().await;
    let state = state.with_updates(api::updates::UpdateConfig { repo: None, current: "v0.3.0".into() });
    let dir = tempfile::tempdir().unwrap();
    let api = Api { tokens: state.tokens.clone(), apps: state.apps.clone(), router: api::app::router(state.clone()), bucket: Bucket::new(Arc::new(FsStore::open(dir.path()).unwrap())), _dir: dir };
    let admin = first_admin(&state).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let mut tokens = Vec::new();
    for name in ["main", "eu-1", "eu-2"] {
        let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": name, "allow_http": true })).await;
        tokens.push(n["token"].as_str().unwrap().to_string());
    }
    state.nodes.mark_main(&tokens[0]).await.unwrap();
    let report = |version: &str| json!({ "cores": 2, "idle_timeout_secs": 60, "apps": [], "version": version, "can_update": true });
    let told = |a: &Value| a["update_to"].as_str().map(str::to_string);

    // Nothing newer known: nothing to start.
    let (s, u) = api.get("/v1/updates", &admin).await;
    assert_eq!((s, u["current"].as_str(), u["available"].as_bool()), (StatusCode::OK, Some("v0.3.0"), Some(false)));
    assert_eq!(api.get("/v1/updates", &bob).await.0, StatusCode::FORBIDDEN);
    state.updates.set_latest("v0.4.0");
    assert_eq!(api.get("/v1/updates", &admin).await.1["available"], true);
    assert_eq!(api.send(Method::POST, "/v1/updates", &admin, json!({ "version": "v0.9.0" })).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(api.send(Method::POST, "/v1/updates", &bob, json!({ "version": "v0.4.0" })).await.0, StatusCode::FORBIDDEN);

    // Before an update starts, nobody is told.
    for t in &tokens {
        assert_eq!(told(&api.send(Method::POST, "/v1/node/report", t, report("v0.3.0")).await.1), None);
    }
    let (s, u) = api.send(Method::POST, "/v1/updates", &admin, json!({ "version": "v0.4.0" })).await;
    assert_eq!((s, u["target"].as_str()), (StatusCode::OK, Some("v0.4.0")), "{u}");

    // Joined machines first; the main one waits for them.
    let (_, a) = api.send(Method::POST, "/v1/node/report", &tokens[1], report("v0.3.0")).await;
    assert_eq!(told(&a).as_deref(), Some("v0.4.0"));
    // One at a time, so the others take its requests meanwhile.
    for _ in 0..2 {
        assert_eq!(told(&api.send(Method::POST, "/v1/node/report", &tokens[2], report("v0.3.0")).await.1), None, "eu-1 has its turn");
    }
    assert_eq!(told(&api.send(Method::POST, "/v1/node/report", &tokens[1], report("v0.3.0")).await.1).as_deref(), Some("v0.4.0"), "still");
    let mut broken = report("v0.3.0");
    broken["update_status"] = json!("failed v0.4.0: no space left");
    api.send(Method::POST, "/v1/node/report", &tokens[1], broken).await;
    assert_eq!(told(&api.send(Method::POST, "/v1/node/report", &tokens[2], report("v0.3.0")).await.1).as_deref(), Some("v0.4.0"), "one that failed holds up no other");
    assert!(a["update_id"].as_str().is_some_and(|id| !id.is_empty()));
    assert_eq!(told(&api.send(Method::POST, "/v1/node/report", &tokens[0], report("v0.3.0")).await.1), None, "eu-1 and eu-2 aren't done");
    api.send(Method::POST, "/v1/node/report", &tokens[1], report("v0.4.0")).await;
    assert_eq!(told(&api.send(Method::POST, "/v1/node/report", &tokens[0], report("v0.3.0")).await.1), None, "eu-2 isn't done");
    let (_, a) = api.send(Method::POST, "/v1/node/report", &tokens[2], report("v0.4.0")).await;
    assert_eq!(told(&a), None, "never to the release it runs");
    assert_eq!(told(&api.send(Method::POST, "/v1/node/report", &tokens[0], report("v0.3.0")).await.1).as_deref(), Some("v0.4.0"));
    assert_eq!(told(&api.send(Method::POST, "/v1/node/report", &tokens[1], report("v0.5.0")).await.1), None, "never older");

    // The machines' versions and update states show on the fleet page.
    let (_, nodes) = api.get("/v1/nodes", &admin).await;
    let eu1 = nodes.as_array().unwrap().iter().find(|n| n["name"] == "eu-1").unwrap();
    assert_eq!((eu1["live"]["version"].as_str(), eu1["live"]["can_update"].as_bool()), (Some("v0.5.0"), Some(true)));

    // The update ends by itself once every machine runs it, and not before:
    // the main server's restart makes this service a new one.
    let after = state.clone().with_updates(api::updates::UpdateConfig { repo: None, current: "v0.4.0".into() });
    let new = Api { router: api::app::router(after), tokens: api.tokens.clone(), apps: api.apps.clone(), bucket: api.bucket.clone(), _dir: tempfile::tempdir().unwrap() };
    new.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "never-joined", "allow_http": true })).await;
    let target = || async { new.get("/v1/updates", &admin).await.1["target"].clone() };
    new.send(Method::POST, "/v1/node/report", &tokens[1], report("v0.4.0")).await;
    assert_eq!(target().await, "v0.4.0", "the main server isn't done");
    for _ in 0..2 {
        new.send(Method::POST, "/v1/node/report", &tokens[0], report("v0.4.0")).await;
    }
    assert_eq!(target().await, Value::Null);

    // Stopped: nobody is told any more.
    api.send(Method::POST, "/v1/updates", &admin, json!({ "version": "v0.4.0" })).await;
    api.send(Method::POST, "/v1/node/report", &tokens[0], report("v0.3.0")).await;
    assert_eq!(api.send(Method::DELETE, "/v1/updates", &admin, json!(null)).await.1["target"], Value::Null);
    assert_eq!(told(&api.send(Method::POST, "/v1/node/report", &tokens[0], report("v0.3.0")).await.1), None);
}

/// Bob sets his password from the link the admin made; his session cookie.
async fn accept(api: &Api, link: &Value, pw: &str) -> (StatusCode, Option<String>) {
    let code = link["setup_url"].as_str().unwrap().split("code=").nth(1).unwrap();
    let (s, cookie, _) = console(api, Method::POST, &format!("/v1/invites/{code}"), None, false, Some(json!({ "password": pw }))).await;
    (s, cookie)
}

#[tokio::test]
async fn a_new_password_ends_what_the_old_one_opened() {
    let (api, admin) = setup(1 << 20).await;
    let (_, created) = api.send(Method::POST, "/v1/users", &admin, json!({ "email": "bob@example.com" })).await;
    let (old, new) = ("correct horse battery", "another long password");
    let (_, here) = accept(&api, &created, old).await;
    let here = here.unwrap();
    let sign_in = |pw: &str| Some(json!({ "email": "bob@example.com", "password": pw }));
    let there = console(&api, Method::POST, "/v1/session", None, false, sign_in(old)).await.1.unwrap();
    let id = created["user"]["id"].as_i64().unwrap();
    let ci = api.tokens.issue(id, "ci").await.unwrap();
    let (_, link) = api.send(Method::POST, "/v1/users/bob@example.com/invite", &admin, json!({})).await;

    // Changing it: this session stays, others and unused links end; tokens
    // stay unless asked.
    let me = |cookie: String| {
        let api = &api;
        async move { console(api, Method::GET, "/v1/me", Some(&cookie), false, None).await.0 }
    };
    let change = |a: &str, b: &str, revoke: bool| Some(json!({ "current": a, "new": b, "revoke_tokens": revoke }));
    let (s, _, _) = console(&api, Method::PUT, "/v1/me/password", Some(&here), true, change(old, new, false)).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!((me(here.clone()).await, me(there).await), (StatusCode::OK, StatusCode::UNAUTHORIZED));
    assert_eq!(accept(&api, &link, "a thief's password").await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.get("/v1/me", &ci).await.0, StatusCode::OK);
    let (s, _, _) = console(&api, Method::PUT, "/v1/me/password", Some(&here), true, change(new, old, true)).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(api.get("/v1/me", &ci).await.0, StatusCode::UNAUTHORIZED);

    // From a link: everything ends, tokens too, and the page says so.
    let ci = api.tokens.issue(id, "ci").await.unwrap();
    let (_, link) = api.send(Method::POST, "/v1/users/bob@example.com/invite", &admin, json!({})).await;
    let (_, other) = api.send(Method::POST, "/v1/users/bob@example.com/invite", &admin, json!({})).await;
    let code = link["setup_url"].as_str().unwrap().split("code=").nth(1).unwrap();
    let (_, _, info) = console(&api, Method::GET, &format!("/v1/invites/{code}"), None, false, None).await;
    assert_eq!(info["tokens"], json!(1));
    let (s, fresh) = accept(&api, &link, new).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!((me(here).await, me(fresh.unwrap()).await), (StatusCode::UNAUTHORIZED, StatusCode::OK));
    assert_eq!(api.get("/v1/me", &ci).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(accept(&api, &other, old).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn you_see_your_open_sessions_and_end_them() {
    let (api, admin) = setup(1 << 20).await;
    let (_, created) = api.send(Method::POST, "/v1/users", &admin, json!({ "email": "bob@example.com" })).await;
    let pw = "correct horse battery";
    let here = accept(&api, &created, pw).await.1.unwrap();
    let sign_in = |agent: &'static str| {
        let api = &api;
        async move {
            let req = Request::builder().method(Method::POST).uri("/v1/session").header("content-type", "application/json").header("user-agent", agent);
            let body = json!({ "email": "bob@example.com", "password": pw }).to_string();
            let resp = api.router.clone().oneshot(req.body(Body::from(body)).unwrap()).await.unwrap();
            header(resp.headers(), "set-cookie").split(';').next().unwrap().to_string()
        }
    };
    let phone = sign_in("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) Version/18.0 Safari/604.1").await;
    let laptop = sign_in("Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0").await;
    let list = |cookie: String| {
        let api = &api;
        async move { console(api, Method::GET, "/v1/me/sessions", Some(&cookie), false, None).await }
    };
    let (s, _, v) = list(here.clone()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let seen: Vec<_> = v.as_array().unwrap().iter().map(|s| (s["device"].clone(), s["current"].clone())).collect();
    assert_eq!(seen, [(json!("Firefox on Linux"), json!(false)), (json!("Safari on iPhone"), json!(false)), (Value::Null, json!(true))]);
    assert!(!v.to_string().contains("csrf") && !v.to_string().contains("hash"));

    // One of them; nobody else's.
    let id = |i: usize| v[i]["id"].as_i64().unwrap();
    let end = |path: String, cookie: String| {
        let api = &api;
        async move { console(api, Method::DELETE, &path, Some(&cookie), true, None).await.0 }
    };
    assert_eq!(api.send(Method::DELETE, &format!("/v1/me/sessions/{}", id(1)), &admin, json!({})).await.0, StatusCode::NOT_FOUND);
    assert_eq!(end(format!("/v1/me/sessions/{}", id(1)), here.clone()).await, StatusCode::NO_CONTENT);
    assert_eq!(end(format!("/v1/me/sessions/{}", id(1)), here.clone()).await, StatusCode::NOT_FOUND);
    assert_eq!(list(phone).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(list(laptop.clone()).await.0, StatusCode::OK);

    // All the others; tokens stay, and a narrow one can't do any of this.
    let ci = api.tokens.issue(created["user"]["id"].as_i64().unwrap(), "ci").await.unwrap();
    let (_, narrow) = api.send(Method::POST, "/v1/tokens", &ci, json!({ "name": "n", "scopes": "apps:read" })).await;
    let narrow = narrow["token"].as_str().unwrap();
    assert_eq!(api.get("/v1/me/sessions", narrow).await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.send(Method::DELETE, "/v1/me/sessions", narrow, json!({})).await.0, StatusCode::FORBIDDEN);
    assert_eq!(end("/v1/me/sessions".into(), here.clone()).await, StatusCode::NO_CONTENT);
    assert_eq!(list(laptop).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(list(here).await.2.as_array().unwrap().len(), 1);
    assert_eq!(api.get("/v1/me", &ci).await.0, StatusCode::OK);
    // A token that may do all you can ends every session.
    assert_eq!(api.send(Method::DELETE, "/v1/me/sessions", &ci, json!({})).await.0, StatusCode::NO_CONTENT);
    assert_eq!(api.get("/v1/me/sessions", &ci).await.1, json!([]));
}

/// Signs in to the console: the cookie, or the error's code.
async fn sign_in(api: &Api, email: &str, pw: &str, code: Option<&str>) -> Result<String, String> {
    let body = json!({ "email": email, "password": pw, "code": code });
    let (_, cookie, e) = console(api, Method::POST, "/v1/session", None, false, Some(body)).await;
    cookie.ok_or_else(|| e["code"].as_str().unwrap_or_default().to_string())
}

/// Turns on two-step sign-in: the app's secret, the code used and the
/// recovery codes.
async fn turn_on(api: &Api, cookie: &str, pw: &str) -> (String, String, Vec<String>) {
    let (s, _, v) = console(api, Method::POST, "/v1/me/two-step", Some(cookie), true, Some(json!({ "password": pw }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let secret = v["secret"].as_str().unwrap().to_string();
    let code = api::two_step::totp::shown(&secret, 0);
    let (s, _, v) = console(api, Method::POST, "/v1/me/two-step/confirm", Some(cookie), true, Some(json!({ "code": code }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    (secret, code, v["codes"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect())
}

#[tokio::test]
async fn two_step_sign_in_takes_a_code() {
    use api::two_step::totp::shown;
    let (api, admin) = setup(1 << 20).await;
    let (_, created) = api.send(Method::POST, "/v1/users", &admin, json!({ "email": "bob@example.com" })).await;
    let (bob, pw) = ("bob@example.com", "correct horse battery");
    let here = accept(&api, &created, pw).await.1.unwrap();
    let there = sign_in(&api, bob, pw, None).await.unwrap();
    let post = |path: &'static str, body: Value| {
        let (api, here) = (&api, here.clone());
        async move { console(api, Method::POST, path, Some(&here), true, Some(body)).await }
    };

    // Starting takes the password, and changes nothing until a code is right.
    assert_eq!(post("/v1/me/two-step", json!({ "password": "wrong" })).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(post("/v1/me/two-step/confirm", json!({ "code": "000000" })).await.0, StatusCode::CONFLICT);
    let (_, _, v) = post("/v1/me/two-step", json!({ "password": pw })).await;
    assert!(v["uri"].as_str().unwrap().starts_with("otpauth://totp/") && v["uri"].as_str().unwrap().contains("deploy.test"), "{v}");
    assert_eq!(post("/v1/me/two-step/confirm", json!({ "code": shown(v["secret"].as_str().unwrap(), 20) })).await.0, StatusCode::BAD_REQUEST);
    assert!(sign_in(&api, bob, pw, None).await.is_ok(), "not on yet");

    let (secret, used, recovery) = turn_on(&api, &here, pw).await;
    assert_eq!(recovery.len(), 10);
    let me = |cookie: String| {
        let api = &api;
        async move { console(api, Method::GET, "/v1/me", Some(&cookie), false, None).await.0 }
    };
    assert_eq!((me(here.clone()).await, me(there).await), (StatusCode::OK, StatusCode::UNAUTHORIZED), "others end");
    assert_eq!(post("/v1/me/two-step", json!({ "password": pw })).await.0, StatusCode::CONFLICT);

    // The password alone, a wrong code and a used one don't sign in; a wrong
    // password doesn't say that a code would be needed.
    assert_eq!(sign_in(&api, bob, pw, None).await.unwrap_err(), "two_step");
    assert_eq!(sign_in(&api, bob, "wrong", None).await.unwrap_err(), "unauthorized");
    assert_eq!(sign_in(&api, bob, pw, Some(&used)).await.unwrap_err(), "two_step", "used to turn it on");
    let next = shown(&secret, 1);
    assert!(sign_in(&api, bob, pw, Some(&format!("{} {}", &next[..3], &next[3..]))).await.is_ok());
    assert_eq!(sign_in(&api, bob, pw, Some(&next)).await.unwrap_err(), "two_step");
    // A recovery code works once, however it's typed.
    let typed = recovery[0].to_lowercase().replace('-', " ");
    assert!(sign_in(&api, bob, pw, Some(&typed)).await.is_ok());
    assert_eq!(sign_in(&api, bob, pw, Some(&typed)).await.unwrap_err(), "two_step");
    let (_, _, v) = console(&api, Method::GET, "/v1/me/two-step", Some(&here), false, None).await;
    assert_eq!((v["on"].clone(), v["recovery_codes"].clone(), v["required"].clone()), (json!(true), json!(9), json!(false)));

    // A new password from a link doesn't sign in without a code.
    let (_, link) = api.send(Method::POST, "/v1/users/bob@example.com/invite", &admin, json!({})).await;
    let code = link["setup_url"].as_str().unwrap().split("code=").nth(1).unwrap();
    assert_eq!(console(&api, Method::GET, &format!("/v1/invites/{code}"), None, false, None).await.2["two_step"], json!(true));
    let pw = "another long password";
    assert_eq!(accept(&api, &link, pw).await, (StatusCode::NO_CONTENT, None));
    let here = sign_in(&api, bob, pw, Some(&recovery[1])).await.unwrap();

    // New recovery codes, and turning it off, take both steps.
    let post = |path: &'static str, body: Value| {
        let (api, here) = (&api, here.clone());
        async move { console(api, Method::POST, path, Some(&here), true, Some(body)).await }
    };
    let (s, _, v) = post("/v1/me/two-step/recovery-codes", json!({ "password": pw, "code": recovery[2] })).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let fresh = v["codes"][0].as_str().unwrap();
    assert_eq!(post("/v1/me/two-step/off", json!({ "password": pw, "code": recovery[3] })).await.0, StatusCode::BAD_REQUEST, "replaced");
    assert_eq!(post("/v1/me/two-step/off", json!({ "password": "wrong", "code": fresh })).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(post("/v1/me/two-step/off", json!({ "password": pw, "code": fresh })).await.0, StatusCode::NO_CONTENT);
    assert!(sign_in(&api, bob, pw, None).await.is_ok());
}

#[tokio::test]
async fn the_server_lets_a_locked_out_admin_back_in() {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.path().join("bucket")).unwrap());
    let db = api::db::open("sqlite::memory:").await.unwrap();
    let master = api::secrets::crypto::MasterKey::from_hex(&"5e".repeat(32)).unwrap();
    let bucket = Bucket::new(store);
    let state = AppState::new(db, bucket.clone(), master, dir.path().to_path_buf(), 1 << 20, "http://deploy.test", None);
    let created = state.users.create(None, CreateUser { email: "ada@example.com".into(), admin: true }).await.unwrap();
    let api = Api { tokens: state.tokens.clone(), apps: state.apps.clone(), router: api::app::router(state.clone()), bucket, _dir: dir };
    let pw = "correct horse battery";
    let ada = accept(&api, &json!({ "setup_url": created.setup_url }), pw).await.1.unwrap();
    turn_on(&api, &ada, pw).await;

    let link = state.users.recover("ada@example.com").await.unwrap();
    let (s, back) = accept(&api, &json!({ "setup_url": link }), "another long password").await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(console(&api, Method::GET, "/v1/me", Some(&back.unwrap()), false, None).await.0, StatusCode::OK);
    assert!(sign_in(&api, "ada@example.com", "another long password", None).await.is_ok());
    assert!(state.users.recover("nobody@example.com").await.is_err());
}

#[tokio::test]
async fn guessing_codes_locks_the_account() {
    let (api, admin) = setup(1 << 20).await;
    let (_, created) = api.send(Method::POST, "/v1/users", &admin, json!({ "email": "bob@example.com" })).await;
    let (bob, pw) = ("bob@example.com", "correct horse battery");
    let here = accept(&api, &created, pw).await.1.unwrap();
    let (_, _, recovery) = turn_on(&api, &here, pw).await;
    // The password alone between guesses doesn't start the count again.
    for _ in 0..10 {
        assert_eq!(sign_in(&api, bob, pw, Some("not-a-code")).await.unwrap_err(), "two_step");
        let _ = sign_in(&api, bob, pw, None).await;
    }
    assert_eq!(sign_in(&api, bob, pw, Some(&recovery[0])).await.unwrap_err(), "too_many");
}

#[tokio::test]
async fn an_admin_can_require_two_step_sign_in() {
    let (api, admin) = setup(1 << 20).await;
    let (_, created) = api.send(Method::POST, "/v1/users", &admin, json!({ "email": "bob@example.com" })).await;
    let (_, second) = api.send(Method::POST, "/v1/users", &admin, json!({ "email": "ada@example.com", "admin": true })).await;
    let pw = "correct horse battery";
    let bob = accept(&api, &created, pw).await.1.unwrap();
    let ada = accept(&api, &second, pw).await.1.unwrap();
    let ci = api.tokens.issue(created["user"]["id"].as_i64().unwrap(), "ci").await.unwrap();
    let rule = |cookie: String, r: &'static str| {
        let api = &api;
        async move { console(api, Method::PUT, "/v1/two-step", Some(&cookie), true, Some(json!({ "required": r }))).await.0 }
    };
    let get = |cookie: String, path: &'static str| {
        let api = &api;
        async move { console(api, Method::GET, path, Some(&cookie), false, None).await }
    };
    assert_eq!(rule(bob.clone(), "everyone").await, StatusCode::FORBIDDEN);
    assert_eq!(rule(ada.clone(), "everyone").await, StatusCode::CONFLICT, "they'd lock themselves out");
    turn_on(&api, &ada, pw).await;
    assert_eq!(rule(ada.clone(), "admins").await, StatusCode::OK);
    assert_eq!(get(bob.clone(), "/v1/apps").await.0, StatusCode::OK, "not an admin");
    assert_eq!(rule(ada.clone(), "everyone").await, StatusCode::OK);

    // Until it's set up, only what that takes; tokens keep working.
    let (s, _, e) = get(bob.clone(), "/v1/apps").await;
    assert_eq!((s, e["code"].as_str()), (StatusCode::FORBIDDEN, Some("two_step_setup")));
    let (s, _, me) = get(bob.clone(), "/v1/me").await;
    assert_eq!((s, me["two_step_setup"].clone()), (StatusCode::OK, json!(true)));
    assert_eq!(api.get("/v1/apps", &ci).await.0, StatusCode::OK);
    let ask = "/oauth/authorize?response_type=code&client_id=dod&redirect_uri=http%3A%2F%2F127.0.0.1%3A5%2Fcallback&state=s\
               &code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256";
    let (s, _, page) = api.web(Method::GET, ask, Some(&bob), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{page}");
    assert!(page.contains("two-step"), "{page}");
    let (_, _, recovery) = turn_on(&api, &bob, pw).await;
    assert_eq!(get(bob.clone(), "/v1/apps").await.0, StatusCode::OK);
    assert_eq!(api.web(Method::GET, ask, Some(&bob), None).await.0, StatusCode::OK);
    let off = Some(json!({ "password": pw, "code": recovery[0] }));
    assert_eq!(console(&api, Method::POST, "/v1/me/two-step/off", Some(&bob), true, off).await.0, StatusCode::CONFLICT, "required");

    // Bob lost the phone: an admin turns it off, and Bob sets it up again.
    let list = api.get("/v1/users", &admin).await.1;
    let has = |email: &str| list.as_array().unwrap().iter().find(|u| u["email"] == email).unwrap()["two_step"].clone();
    assert_eq!((has("bob@example.com"), has("admin@example.com")), (json!(true), json!(false)));
    let reset = "/v1/users/bob@example.com/two-step";
    assert_eq!(api.send(Method::DELETE, reset, &ci, json!({})).await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.send(Method::DELETE, reset, &admin, json!({})).await.0, StatusCode::NO_CONTENT);
    assert_eq!(api.send(Method::DELETE, reset, &admin, json!({})).await.0, StatusCode::CONFLICT);
    let again = sign_in(&api, "bob@example.com", pw, None).await.unwrap();
    assert_eq!(get(again, "/v1/apps").await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.send(Method::DELETE, "/v1/users/bob@example.com", &admin, json!({})).await.0, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn an_admins_limited_token_stays_in_their_teams() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (data, sha) = snapshot("bobs");
    api.upload("bob", &bob, &sha, &data).await;
    assert_eq!(api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await.0, StatusCode::CREATED);
    let id = api.get("/v1/apps/shop", &bob).await.1["name"].as_str().unwrap().to_string();

    let (_, t) = api.send(Method::POST, "/v1/tokens", &admin, json!({ "name": "ci", "scopes": "apps:read apps:deploy env:write teams:write" })).await;
    let ci = t["token"].as_str().unwrap();
    let env = json!({ "set": { "A": "b" } });
    assert_eq!(api.upload("bob", ci, &sha, &data).await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.get(&format!("/v1/apps/{id}"), ci).await.0, StatusCode::NOT_FOUND);
    let theirs = json!({ "team": "bob", "set": { "A": "b" } });
    assert_eq!(api.patch("/v1/apps/shop/env", ci, theirs).await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.get("/v1/teams/bob/members", ci).await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.upload("admin", ci, &sha, &data).await.0, StatusCode::OK, "their own team");
    // With the admin scope, every team.
    assert_eq!(api.patch(&format!("/v1/apps/{id}/env"), &admin, env).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_token_cant_outlive_its_maker() {
    let (api, admin) = setup(1 << 20).await;
    let (_, day) = api.send(Method::POST, "/v1/tokens", &admin, json!({ "name": "day", "expires_in_days": 1 })).await;
    let t = day["token"].as_str().unwrap();
    let (s, v) = api.send(Method::POST, "/v1/tokens", t, json!({ "name": "same" })).await;
    assert_eq!((s, &v["expires_at"]), (StatusCode::CREATED, &day["expires_at"]));
    let long = json!({ "name": "long", "expires_in_days": 2 });
    assert_eq!(api.send(Method::POST, "/v1/tokens", t, long.clone()).await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.send(Method::POST, "/v1/tokens", &admin, long).await.0, StatusCode::CREATED);
    let huge = json!({ "name": "huge", "expires_in_days": u32::MAX });
    assert_eq!(api.send(Method::POST, "/v1/tokens", &admin, huge).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn guesses_at_once_are_limited_too() {
    let (api, admin) = setup(1 << 20).await;
    api.user(&admin, "bob@example.com").await;
    let mut all = tokio::task::JoinSet::new();
    for _ in 0..40 {
        let router = api.router.clone();
        let body = json!({ "email": "bob@example.com", "password": "a wrong guess" }).to_string();
        let req = Request::post("/v1/session").header("content-type", "application/json").body(Body::from(body)).unwrap();
        all.spawn(async move { router.oneshot(req).await.unwrap().status() });
    }
    let checked = all.join_all().await.into_iter().filter(|s| *s == StatusCode::UNAUTHORIZED).count();
    assert!(checked <= 10, "{checked} guesses were checked");
}

#[tokio::test]
async fn a_big_report_is_taken() {
    let (api, admin) = setup(1 << 20).await;
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "node-1", "allow_http": true })).await;
    let log = json!({ "id": "1", "app": "x", "at": 1, "method": "GET", "path": format!("/{}", "a".repeat(2000)), "status": 200, "micros": 1, "note": "" });
    let report = json!({ "cores": 8, "idle_timeout_secs": 60, "apps": [], "logs": vec![log; 2000] });
    let (s, v) = api.send(Method::POST, "/v1/node/report", n["token"].as_str().unwrap(), report).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

/// A token made with `by`; the token and its id.
async fn token(api: &Api, by: &str, body: Value) -> (String, i64) {
    let (s, t) = api.send(Method::POST, "/v1/tokens", by, body).await;
    assert_eq!(s, StatusCode::CREATED, "{t}");
    (t["token"].as_str().unwrap().to_string(), t["id"].as_i64().unwrap())
}

#[tokio::test]
async fn a_token_for_one_team_or_app_reaches_nothing_else() {
    // Given an admin in two teams, with an app in each and two in the first
    let (api, me) = setup(1 << 20).await;
    api.send(Method::POST, "/v1/teams", &me, json!({ "name": "acme" })).await;
    let mut ids = Vec::new();
    for (team, app, build) in [("admin", "shop", "1"), ("admin", "blog", "2"), ("acme", "api", "3")] {
        let (data, sha) = snapshot(build);
        assert!(api.upload(team, &me, &sha, &data).await.0.is_success());
        let (s, v) = api.send(Method::POST, &format!("/v1/apps/{app}/deploys"), &me, json!({ "build": sha, "team": team })).await;
        assert!(s.is_success(), "{v}");
        ids.push(v["app"].as_str().unwrap().to_string());
    }
    let names = |v: &Value| v.as_array().unwrap().iter().map(|a| a["label"].as_str().unwrap().to_string()).collect::<Vec<_>>();

    // When a token is made for one team, with the scopes of its maker
    let (t, _) = token(&api, &me, json!({ "name": "ci", "team": "admin" })).await;
    // Then it reaches that team's apps, and can deploy them and new ones
    assert_eq!(names(&api.get("/v1/apps", &t).await.1), ["blog", "shop"]);
    assert_eq!(api.get("/v1/teams", &t).await.1.as_array().unwrap().len(), 1);
    assert_eq!(api.get("/v1/me", &t).await.1["teams"].as_array().unwrap().len(), 1);
    let (_, sha) = snapshot("1");
    assert!(api.send(Method::POST, "/v1/apps/new/deploys", &t, json!({ "build": sha })).await.0.is_success());
    // But not the other team's, nor anything of the account or the server
    assert_eq!(api.get(&format!("/v1/apps/{}", ids[2]), &t).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.send(Method::POST, "/v1/apps/api/deploys", &t, json!({ "build": sha, "team": "acme" })).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.get("/v1/teams/acme/members", &t).await.0, StatusCode::NOT_FOUND);
    for path in ["/v1/users", "/v1/nodes", "/v1/quotas"] {
        assert_eq!(api.get(path, &t).await.0, StatusCode::FORBIDDEN, "{path}");
    }
    assert_eq!(api.send(Method::POST, "/v1/tokens", &t, json!({ "name": "more" })).await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.send(Method::POST, "/v1/teams", &t, json!({ "name": "mine" })).await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.get("/v1/tokens", &t).await.1.as_array().unwrap().len(), 1);

    // When one is made for an app
    let (t, _) = token(&api, &me, json!({ "name": "shop-ci", "app": "shop", "scopes": "apps:read apps:deploy env:write" })).await;
    let mine = api.get("/v1/tokens", &t).await.1;
    assert_eq!((&mine[0]["team"], &mine[0]["app"]), (&json!("admin"), &json!(ids[0])));
    // Then it deploys that one, by its name or id, with or without the team
    for (name, body) in [("shop", json!({ "build": sha })), (ids[0].as_str(), json!({ "build": sha, "team": "admin" }))] {
        assert!(api.send(Method::POST, &format!("/v1/apps/{name}/deploys"), &t, body).await.0.is_success(), "{name}");
    }
    assert_eq!(names(&api.get("/v1/apps", &t).await.1), ["shop"]);
    // And no other app of the team, or a new one
    assert_eq!(api.get(&format!("/v1/apps/{}", ids[1]), &t).await.0, StatusCode::NOT_FOUND);
    for app in ["blog", "other"] {
        for body in [json!({ "build": sha }), json!({ "build": sha, "team": "admin" })] {
            let (s, v) = api.send(Method::POST, &format!("/v1/apps/{app}/deploys"), &t, body).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{app}: {v}");
        }
        let (s, _) = api.patch(&format!("/v1/apps/{app}/env"), &t, json!({ "set": { "A": "1" }, "team": "admin" })).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{app}");
    }

    // A token for a team can't have what reaches past it, and takes a member.
    for scope in ["teams:write", "tokens:write", "admin"] {
        let body = json!({ "name": "x", "team": "admin", "scopes": scope });
        assert_eq!(api.send(Method::POST, "/v1/tokens", &me, body).await.0, StatusCode::BAD_REQUEST, "{scope}");
    }
    assert_eq!(api.send(Method::POST, "/v1/tokens", &me, json!({ "name": "x", "team": "admin", "app": "shop" })).await.0, StatusCode::BAD_REQUEST);
    api.user(&me, "bob@example.com").await;
    assert_eq!(api.send(Method::POST, "/v1/tokens", &me, json!({ "name": "x", "team": "bob" })).await.0, StatusCode::FORBIDDEN);

    // It ends with its app.
    api.send(Method::DELETE, &format!("/v1/apps/{}/live", ids[0]), &me, Value::Null).await;
    let (s, v) = api.send(Method::DELETE, &format!("/v1/apps/{}", ids[0]), &me, Value::Null).await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{v}");
    assert_eq!(api.get("/v1/apps", &t).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn revoking_a_token_revokes_what_it_made() {
    // Given a token that made one, which made another; and one beside them
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (leaked, id) = token(&api, &bob, json!({ "name": "leaked" })).await;
    let (child, child_id) = token(&api, &leaked, json!({ "name": "child" })).await;
    let (grandchild, _) = token(&api, &child, json!({ "name": "grandchild" })).await;
    let (other, _) = token(&api, &bob, json!({ "name": "other" })).await;
    let (_, list) = api.get("/v1/tokens", &bob).await;
    assert!(list.as_array().unwrap().iter().any(|t| t["id"] == json!(child_id) && t["parent_id"] == json!(id)), "{list}");
    // When the first is revoked
    let (s, _) = api.send(Method::DELETE, &format!("/v1/tokens/{id}"), &bob, json!({})).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    // Then so are the ones that came from it, and no others
    for t in [&leaked, &child, &grandchild] {
        assert_eq!(api.get("/v1/me", t).await.0, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(api.get("/v1/me", &other).await.0, StatusCode::OK);
    assert_eq!(api.get("/v1/me", &bob).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_limited_admin_token_cant_become_a_full_session() {
    let (api, admin) = setup(1 << 20).await;
    api.user(&admin, "bob@example.com").await;
    // Given admin tokens with fewer scopes, or an end
    let (narrow, _) = token(&api, &admin, json!({ "name": "narrow", "scopes": "admin" })).await;
    let (short, _) = token(&api, &admin, json!({ "name": "short", "expires_in_days": 1 })).await;
    for t in [&narrow, &short] {
        // When they ask for a way into an admin account, then it's refused
        assert_eq!(api.send(Method::POST, "/v1/users/admin@example.com/invite", t, json!({})).await.0, StatusCode::FORBIDDEN);
        assert_eq!(api.send(Method::POST, "/v1/users", t, json!({ "email": "eve@example.com", "admin": true })).await.0, StatusCode::FORBIDDEN);
        assert_eq!(api.patch("/v1/users/bob@example.com", t, json!({ "admin": true })).await.0, StatusCode::FORBIDDEN);
        // And other accounts are still theirs to manage
        assert_eq!(api.send(Method::POST, "/v1/users/bob@example.com/invite", t, json!({})).await.0, StatusCode::OK);
    }
    let (_, users) = api.get("/v1/users", &admin).await;
    assert!(!users.to_string().contains("eve@"), "{users}");
    // And a token with everything still can
    assert_eq!(api.send(Method::POST, "/v1/users/admin@example.com/invite", &admin, json!({})).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_limited_admin_token_cant_get_a_node_token() {
    let (api, admin) = setup(1 << 20).await;
    let add = |name: &str| json!({ "name": name, "allow_http": true });
    assert_eq!(api.send(Method::POST, "/v1/nodes", &admin, add("eu-1")).await.0, StatusCode::CREATED);
    // Given admin tokens with fewer scopes, or an end
    let login = "apps:read apps:deploy env:write teams:write tokens:write admin";
    for t in [
        json!({ "name": "narrow", "scopes": "admin" }),
        json!({ "name": "no env", "scopes": "apps:read apps:deploy teams:write tokens:write admin" }),
        json!({ "name": "short", "expires_in_days": 1 }),
        json!({ "name": "short login", "scopes": login, "expires_in_days": 1 }),
    ] {
        let (t, _) = token(&api, &admin, t).await;
        // When they ask for a node's token, then it's refused
        for (path, body) in [("/v1/nodes", add("evil")), ("/v1/nodes/eu-1/token", json!({ "allow_http": true }))] {
            let (s, e) = api.send(Method::POST, path, &t, body).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{path}");
            assert!(e["error"].as_str().unwrap().contains("Fleet page"), "{e}");
        }
        // And the rest of the fleet is still theirs to manage
        assert_eq!(api.patch("/v1/nodes/eu-1", &t, json!({ "paused": false })).await.0, StatusCode::OK);
    }
    // And no node was added
    assert_eq!(api.get("/v1/nodes", &admin).await.1.as_array().unwrap().len(), 1);
    // And what `dod login` gives an admin still works
    let (t, _) = token(&api, &admin, json!({ "name": "login", "scopes": login })).await;
    assert_eq!(api.send(Method::POST, "/v1/nodes", &t, add("eu-2")).await.0, StatusCode::CREATED);
    assert_eq!(api.send(Method::POST, "/v1/nodes/eu-1/token", &t, json!({ "allow_http": true })).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_team_is_yours_once_you_accept() {
    // Given an app of eve's, in a team she added bob to
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let eve = api.user(&admin, "eve@example.com").await;
    assert_eq!(api.send(Method::POST, "/v1/teams", &eve, json!({ "name": "trap" })).await.0, StatusCode::CREATED);
    let (data, sha) = snapshot("eves");
    api.upload("trap", &eve, &sha, &data).await;
    let (s, app) = api.send(Method::POST, "/v1/apps/shop/deploys", &eve, json!({ "build": sha, "team": "trap" })).await;
    assert_eq!(s, StatusCode::CREATED, "{app}");
    let add = json!({ "email": "bob@example.com" });
    assert_eq!(api.send(Method::POST, "/v1/teams/trap/members", &eve, add.clone()).await.1["pending"], json!(true));
    // When bob sets a secret for his own, new `shop`
    let secret = json!({ "set": { "STRIPE_KEY": "sk_live" } });
    let (s, v) = api.patch("/v1/apps/shop/env", &bob, secret.clone()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    // Then it's in his team, not hers
    let id = app_id(&app);
    assert_eq!(api.get(&format!("/v1/apps/{id}/env"), &eve).await.1, json!([]));
    assert_eq!(api.get("/v1/apps/shop", &bob).await.1["team"], "bob");
    // And her team isn't his in any other way
    assert_eq!(api.get("/v1/teams/trap/members", &bob).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.get(&format!("/v1/apps/{id}"), &bob).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.get("/v1/me", &bob).await.1["teams"].as_array().unwrap().len(), 1);
    let (_, asked) = api.get("/v1/team-invitations", &bob).await;
    assert_eq!((asked[0]["team"].clone(), asked[0]["owners"].clone()), (json!("trap"), json!(["eve@example.com"])));

    // When he declines, then the team is gone from his list
    assert_eq!(api.send(Method::DELETE, "/v1/team-invitations/trap", &bob, json!({})).await.0, StatusCode::NO_CONTENT);
    assert_eq!(api.get("/v1/team-invitations", &bob).await.1, json!([]));
    assert_eq!(api.send(Method::POST, "/v1/team-invitations/trap", &bob, json!({})).await.0, StatusCode::NOT_FOUND);
    // And a change of role doesn't let someone in who hasn't accepted
    api.send(Method::POST, "/v1/teams/trap/members", &eve, add).await;
    let owner = json!({ "email": "bob@example.com", "role": "owner" });
    assert_eq!(api.send(Method::POST, "/v1/teams/trap/members", &eve, owner).await.1["pending"], json!(true));
    assert_eq!(api.send(Method::DELETE, "/v1/teams/trap/members/eve@example.com", &eve, json!({})).await.0, StatusCode::CONFLICT, "still the only owner");
    // And declining isn't a way out of a team you're in
    assert_eq!(api.send(Method::POST, "/v1/team-invitations/trap", &bob, json!({})).await.1["role"], "owner");
    assert_eq!(api.send(Method::DELETE, "/v1/team-invitations/trap", &bob, json!({})).await.0, StatusCode::NOT_FOUND);
    // And someone an admin adds is in at once
    let (_, m) = api.send(Method::POST, "/v1/teams/trap/members", &admin, json!({ "email": "admin@example.com" })).await;
    assert_eq!(m["pending"], json!(false));
    // Also if the team had asked them already
    api.user(&admin, "carol@example.com").await;
    let carol = json!({ "email": "carol@example.com" });
    for (who, pending) in [(&eve, true), (&admin, false)] {
        assert_eq!(api.send(Method::POST, "/v1/teams/trap/members", who, carol.clone()).await.1["pending"], json!(pending));
    }
}

#[tokio::test]
async fn stored_data_and_logs_need_their_own_scope() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (data, sha) = snapshot("bobs");
    api.upload("bob", &bob, &sha, &data).await;
    api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await;
    // Given a token that may only see apps, and one that may read data too
    let (sees, _) = token(&api, &bob, json!({ "name": "sees", "scopes": "apps:read" })).await;
    let (reads, _) = token(&api, &bob, json!({ "name": "reads", "scopes": "apps:read data:read" })).await;
    // Then only the second reaches what the app stores and its requests
    let data = ["kv/CACHE/keys", "kv/CACHE/value?key=a", "queues/0a/messages", "logs", "logs/live"];
    for path in data {
        let path = format!("/v1/apps/shop/{path}");
        let (s, e) = api.get(&path, &sees).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{path}");
        assert!(e["error"].as_str().unwrap().contains("data:read"), "{e}");
    }
    assert_eq!(api.get("/v1/apps/shop/logs", &reads).await.0, StatusCode::OK);
    assert_ne!(api.get("/v1/apps/shop/kv/CACHE/keys", &reads).await.0, StatusCode::FORBIDDEN);
    // And the overviews stay with apps:read
    for path in ["kv", "queues", "stats"] {
        assert_eq!(api.get(&format!("/v1/apps/shop/{path}"), &sees).await.0, StatusCode::OK, "{path}");
    }
}

#[tokio::test]
async fn what_an_admin_made_ends_with_their_rights() {
    // Given an admin who made a password link for someone, and added a node
    let (api, admin) = setup(1 << 20).await;
    let mallory = api.user(&admin, "mallory@example.com").await;
    assert_eq!(api.patch("/v1/users/mallory@example.com", &admin, json!({ "admin": true })).await.0, StatusCode::OK);
    api.user(&admin, "bob@example.com").await;
    let (_, kept) = api.send(Method::POST, "/v1/users/bob@example.com/invite", &mallory, json!({})).await;
    let (_, ours) = api.send(Method::POST, "/v1/users/bob@example.com/invite", &admin, json!({})).await;
    let (s, n) = api.send(Method::POST, "/v1/nodes", &mallory, json!({ "name": "eu-1", "allow_http": true })).await;
    assert_eq!(s, StatusCode::CREATED, "{n}");
    let old = n["token"].as_str().unwrap().to_string();
    let node = |v: Value| v.as_array().unwrap()[0].clone();
    assert_eq!(node(api.get("/v1/nodes", &admin).await.1)["replace_token"], json!(false));
    let (_, users) = api.get("/v1/users", &admin).await;
    assert!(users.as_array().unwrap().iter().any(|u| u["email"] == "mallory@example.com" && u["nodes"] == json!(["eu-1"])), "{users}");
    // When they stop being an admin
    assert_eq!(api.patch("/v1/users/mallory@example.com", &admin, json!({ "admin": false })).await.0, StatusCode::OK);
    // Then their link is worth nothing, and others' still work
    assert_eq!(accept(&api, &kept, "a kept password link").await.0, StatusCode::NOT_FOUND);
    assert_eq!(accept(&api, &ours, "bob's own password").await.0, StatusCode::NO_CONTENT);
    // And the node says its token should be replaced, also once they are gone
    assert_eq!(node(api.get("/v1/nodes", &admin).await.1)["replace_token"], json!(true));
    assert_eq!(api.send(Method::DELETE, "/v1/users/mallory@example.com", &admin, json!({})).await.0, StatusCode::NO_CONTENT);
    assert_eq!(node(api.get("/v1/nodes", &admin).await.1)["replace_token"], json!(true));
    // And replacing it ends the old one
    let report = || json!({ "cores": 1, "idle_timeout_secs": 20, "apps": [] });
    let path = "/v1/nodes/eu-1/token";
    let bob = api.user(&admin, "carl@example.com").await;
    assert_eq!(api.send(Method::POST, path, &bob, json!({ "allow_http": true })).await.0, StatusCode::FORBIDDEN);
    let (s, n) = api.send(Method::POST, path, &admin, json!({ "allow_http": true })).await;
    assert_eq!(s, StatusCode::OK, "{n}");
    let new = n["token"].as_str().unwrap();
    assert!(n["join_command"].as_str().unwrap().contains(new));
    assert_eq!(api.send(Method::POST, "/v1/node/report", &old, report()).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(api.send(Method::POST, "/v1/node/report", new, report()).await.0, StatusCode::OK);
    assert_eq!(node(api.get("/v1/nodes", &admin).await.1)["replace_token"], json!(false));
}

#[tokio::test]
async fn a_team_keeps_within_its_quotas() {
    let (api, admin) = setup(8 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let quota = |api: &Api, who: &str, path: &str, q: Value| {
        let (router, who, path) = (api.router.clone(), who.to_string(), path.to_string());
        async move {
            let req = Request::builder().method(Method::PUT).uri(path).header("content-type", "application/json");
            let req = req.header("authorization", format!("Bearer {who}")).body(Body::from(q.to_string())).unwrap();
            router.oneshot(req).await.unwrap().status()
        }
    };
    let team = "/v1/teams/bob/quota";
    assert_eq!(quota(&api, &bob, team, json!({ "apps": 100 })).await, StatusCode::FORBIDDEN);
    assert_eq!(api.get("/v1/quotas", &bob).await.0, StatusCode::FORBIDDEN);
    assert_eq!(quota(&api, &admin, team, json!({ "apps": -2 })).await, StatusCode::BAD_REQUEST);
    assert_eq!(quota(&api, &admin, team, json!({ "app": 2 })).await, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(api.get("/v1/teams/admin/quota", &bob).await.0, StatusCode::NOT_FOUND);

    // One app for every team, two for bob's.
    assert_eq!(quota(&api, &admin, "/v1/quotas", json!({ "apps": 1, "memory_mb": 600 })).await, StatusCode::OK);
    assert_eq!(quota(&api, &admin, team, json!({ "apps": 2 })).await, StatusCode::OK);
    let (_, q) = api.get(team, &bob).await;
    assert_eq!((&q["own"]["memory_mb"], &q["limits"]["memory_mb"], &q["limits"]["apps"]), (&Value::Null, &json!(600), &json!(2)));

    let (build, sha) = snapshot("one");
    assert_eq!(api.upload("bob", &bob, &sha, &build).await.0, StatusCode::OK);
    let deploy = |memory: &str| json!({ "build": sha, "settings": format!("memory = \"{memory}\"\n") });
    let post = |name: &str, body: Value| {
        let path = format!("/v1/apps/{name}/deploys");
        let (api, bob) = (&api, &bob);
        async move { api.send(Method::POST, &path, bob, body).await }
    };
    let says = |v: &Value, what: &str| assert!(v["error"].as_str().unwrap_or_default().contains(what), "{v}");
    let (s, v) = post("one", deploy("none")).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    says(&v, "set memory in app.toml");
    let (s, one) = post("one", deploy("400MB")).await;
    assert_eq!(s, StatusCode::CREATED, "{one}");
    let (s, v) = post("two", deploy("201MB")).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    says(&v, "at most 600 MB");
    assert_eq!(api.get("/v1/apps", &bob).await.1.as_array().unwrap().len(), 1, "a refused app isn't made");
    assert_eq!(post("two", deploy("200MB")).await.0, StatusCode::CREATED);
    let (s, v) = post("three", deploy("1MB")).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    says(&v, "bob has 2 apps, and can have 2");

    // Lowered below what it uses: apps still deploy, with no more than now.
    assert_eq!(quota(&api, &admin, team, json!({ "apps": 1, "memory_mb": 100 })).await, StatusCode::OK);
    assert_eq!(post("one", deploy("399MB")).await.0, StatusCode::CREATED);
    assert_eq!(post("one", deploy("401MB")).await.0, StatusCode::FORBIDDEN);

    // Builds.
    assert_eq!(quota(&api, &admin, team, json!({ "apps": -1, "memory_mb": -1, "builds_mb": 1 })).await, StatusCode::OK);
    let (_, q) = api.get(team, &bob).await;
    assert_eq!((&q["limits"]["apps"], &q["used"]["apps"]), (&Value::Null, &json!(2)), "-1 is no limit");
    let (big, big_sha) = snapshot(&"x".repeat(1 << 20));
    let (s, v) = api.upload("bob", &bob, &big_sha, &big).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    says(&v, "delete old versions");
    assert!(!api.bucket.has_build(&big_sha).unwrap());

    // Data and writes: the node says, and hears who must stop.
    let app = app_id(&one);
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "node-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();
    let report = |stored: u64, writes: u64| {
        let apps = json!([{ "name": app, "state": "stopped", "in_flight": 0, "idle_secs": 1, "requests": 0, "starts": 0, "crashes": 0,
            "stored_bytes": stored, "kv_writes": writes }]);
        json!({ "cores": 8, "idle_timeout_secs": 60, "apps": apps })
    };
    let say = |stored: u64, writes: u64| {
        let (api, node, r) = (&api, &node, report(stored, writes));
        async move {
            let (s, v) = api.send(Method::POST, "/v1/node/report", node, r).await;
            assert_eq!(s, StatusCode::OK, "{v}");
            (v["full"].clone(), v["no_writes"].clone())
        }
    };
    assert_eq!(say(5 << 20, 10).await, (json!([]), json!([])), "no quota for these yet");
    assert_eq!(quota(&api, &admin, "/v1/quotas", json!({ "stored_mb": 5, "kv_writes": 11 })).await, StatusCode::OK);
    assert_eq!(say(5 << 20, 10).await, (json!([app]), json!([])));
    assert_eq!(say(1 << 20, 11).await, (json!([]), json!([app])));
    let (_, q) = api.get(team, &bob).await;
    assert_eq!((&q["used"]["stored_bytes"], &q["used"]["kv_writes"]), (&json!(1 << 20), &json!(11)));
    let (_, all) = api.get("/v1/quotas", &admin).await;
    assert_eq!((&all["default"]["kv_writes"], all["teams"].as_array().unwrap().len()), (&json!(11), 2));
}

/// A server that sends email, its state too, to look for problems by hand.
async fn setup_alerts() -> (Api, String, AppState, Arc<std::sync::Mutex<Vec<api::mail::Email>>>, sea_orm::DatabaseConnection) {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.path().join("bucket")).unwrap());
    let bucket = Bucket::new(store);
    let db = api::db::open("sqlite::memory:").await.unwrap();
    let master = api::secrets::crypto::MasterKey::from_hex(&"5e".repeat(32)).unwrap();
    let (mailer, sent) = api::mail::Mailer::memory(vec![]);
    let state = AppState::new(db.clone(), bucket.clone(), master, dir.path().to_path_buf(), 1 << 20, "http://deploy.test", None).with_mailer(mailer);
    let admin = first_admin(&state).await;
    let api = Api { tokens: state.tokens.clone(), apps: state.apps.clone(), router: api::app::router(state.clone()), bucket, _dir: dir };
    (api, admin, state, sent, db)
}

#[tokio::test]
async fn people_are_told_about_problems_once_and_when_they_are_over() {
    use chrono::{Duration, Utc};
    use sea_orm::ConnectionTrait;
    // Given bob's app on a node, and an address that takes the server's alerts
    let (api, admin, state, sent, db) = setup_alerts().await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (build, sha) = snapshot("shop");
    assert_eq!(api.upload("bob", &bob, &sha, &build).await.0, StatusCode::OK);
    let (_, shop) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await;
    let app = app_id(&shop);
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "eu-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();
    let report = |crashing: Value, minutes: Value| {
        let apps = json!([{ "name": app, "state": "stopped", "in_flight": 0, "idle_secs": 1, "requests": 0, "starts": 0, "crashes": 0, "crashing": crashing }]);
        json!({ "cores": 8, "idle_timeout_secs": 60, "apps": apps, "minutes": minutes })
    };
    let hook = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hook/s3cret", hook.local_addr().unwrap());
    let got: Arc<std::sync::Mutex<Vec<Value>>> = Default::default();
    let keep = got.clone();
    let take = axum::routing::post(move |axum::Json(v): axum::Json<Value>| async move { keep.lock().unwrap().push(v) });
    tokio::spawn(async move { axum::serve(hook, axum::Router::new().route("/hook/s3cret", take)).await });
    assert_eq!(api.send(Method::POST, "/v1/alerts/webhooks", &bob, json!({ "url": url })).await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.send(Method::POST, "/v1/alerts/webhooks", &admin, json!({ "url": url })).await.0, StatusCode::CREATED);
    sent.lock().unwrap().clear();
    let look = |at: chrono::DateTime<Utc>| {
        let state = state.clone();
        async move {
            let mut telling = tokio::task::JoinSet::new();
            state.alerts.look(&state, at, &mut telling).await.unwrap();
            telling.join_all().await;
        }
    };
    let mails = || std::mem::take(&mut *sent.lock().unwrap());
    // The service has been up for an hour.
    let later = Utc::now() + Duration::hours(1);

    // When all is well, nobody hears anything
    assert_eq!(api.send(Method::POST, "/v1/node/report", &node, report(Value::Null, json!([]))).await.0, StatusCode::OK);
    look(Utc::now()).await;
    assert!(mails().is_empty());

    // When it keeps crashing
    let crashing = json!({ "in_a_row": 4, "why": "exited with code 7", "wait_secs": 2 });
    assert_eq!(api.send(Method::POST, "/v1/node/report", &node, report(crashing, json!([]))).await.0, StatusCode::OK);
    look(Utc::now()).await;
    look(Utc::now()).await;
    // Then its owner hears it once, and the admin doesn't
    let m = mails();
    assert_eq!(m.iter().map(|m| (m.to.as_str(), m.subject.as_str())).collect::<Vec<_>>(), [("bob@example.com", "shop keeps crashing")]);
    assert!(m[0].text.contains("exited with code 7") && m[0].text.contains("http://deploy.test/console/alerts"), "{}", m[0].text);
    let (_, a) = api.get("/v1/alerts", &bob).await;
    assert_eq!((&a["now"][0]["kind"], &a["now"][0]["app"], &a["now"][0]["team"]), (&json!("crash"), &json!(app), &json!("bob")), "{a}");
    assert_eq!(api.get("/v1/alerts", &admin).await.1["now"], json!([]));

    // When the node goes away too
    look(later).await;
    // Then the admin hears that, by email and webhook, and the crash isn't over: nobody knows
    let m = mails();
    assert_eq!(m.iter().map(|m| (m.to.as_str(), m.subject.as_str())).collect::<Vec<_>>(), [("admin@example.com", "The node eu-1 is offline")]);
    let posted = got.lock().unwrap().clone();
    assert_eq!(posted.len(), 1);
    assert_eq!((&posted[0]["alerts"][0]["event"], &posted[0]["alerts"][0]["kind"]), (&json!("started"), &json!("node")));
    assert_eq!(api.get("/v1/alerts?team=bob", &bob).await.1["now"].as_array().unwrap().len(), 1);

    // When it's back, the app runs, and ten minutes pass
    let minute = Utc::now().timestamp() / 60 * 60 - 60;
    let bad = json!([{ "id": "m1", "app": app, "minute": minute, "requests": 100, "s2xx": 70, "s3xx": 0, "s4xx": 0,
        "s5xx": 30, "cold_starts": 0, "cpu_micros": 0, "cpu_samples": 0, "latency": [], "paths": {}, "other_paths": 0,
        "samples": 0, "cpu_centi_sum": 0, "cpu_centi_max": 0, "mem_sum": 0, "mem_max": 0 }]);
    let (s, v) = api.send(Method::POST, "/v1/node/report", &node, report(Value::Null, bad)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    db.execute_unprepared("UPDATE alerts SET seen_at = '2026-01-01T00:00:00+00:00', started_at = '2025-12-31T22:00:00+00:00'").await.unwrap();
    // The service was just started: nothing is over before everyone reported.
    look(Utc::now()).await;
    let m = mails();
    assert_eq!(m.iter().map(|m| m.subject.as_str()).collect::<Vec<_>>(), ["shop answers many requests with an error"]);
    assert!(m[0].text.contains("30 of 100 requests"), "{}", m[0].text);
}

#[tokio::test]
async fn an_alert_is_over_after_ten_quiet_minutes() {
    use chrono::{Duration, Utc};
    // Given a team that reached its quota
    let (api, admin, state, sent, _db) = setup_alerts().await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (build, sha) = snapshot("shop");
    assert_eq!(api.upload("bob", &bob, &sha, &build).await.0, StatusCode::OK);
    let (_, shop) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await;
    let app = app_id(&shop);
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "eu-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();
    let store = |bytes: u64| {
        let apps = json!([{ "name": app, "state": "stopped", "in_flight": 0, "idle_secs": 1, "requests": 0, "starts": 0, "crashes": 0, "stored_bytes": bytes }]);
        let (api, node) = (&api, &node);
        async move { assert_eq!(api.send(Method::POST, "/v1/node/report", node, json!({ "cores": 8, "idle_timeout_secs": 60, "apps": apps })).await.0, StatusCode::OK) }
    };
    let put = |path: &'static str, v: Value| api.call(Method::PUT, path, Some(&admin), Body::from(v.to_string()), "application/json");
    assert_eq!(put("/v1/quotas", json!({ "stored_mb": 1 })).await.0, StatusCode::OK);
    store(2 << 20).await;
    sent.lock().unwrap().clear();
    let look = |at: chrono::DateTime<Utc>| {
        let state = state.clone();
        async move {
            let mut telling = tokio::task::JoinSet::new();
            state.alerts.look(&state, at, &mut telling).await.unwrap();
            telling.join_all().await;
        }
    };
    let bobs = || -> Vec<String> { sent.lock().unwrap().drain(..).filter(|m| m.to == "bob@example.com").map(|m| m.subject).collect() };
    let hour = Utc::now() + Duration::hours(1);
    look(hour).await;
    assert_eq!(bobs(), ["A team quota is used up"]);
    // When it stores less, it's over ten minutes later, not at once
    store(0).await;
    look(hour + Duration::minutes(5)).await;
    assert!(bobs().is_empty());
    look(hour + Duration::minutes(11)).await;
    assert_eq!(bobs(), ["Solved: A team quota is used up"]);
    let (_, a) = api.get("/v1/alerts?team=bob", &bob).await;
    assert_eq!((a["now"].as_array().unwrap().len(), a["earlier"].as_array().unwrap().len()), (0, 1), "{a}");

    // When emails are off, it's only in the list
    assert_eq!(api.patch("/v1/alerts/settings?team=bob", &bob, json!({ "email": false })).await.0, StatusCode::OK);
    store(2 << 20).await;
    look(hour + Duration::minutes(12)).await;
    assert!(bobs().is_empty());
    assert_eq!(api.get("/v1/alerts", &bob).await.1["now"].as_array().unwrap().len(), 1);
    // And a deleted app's or node's alerts end without a word
    look(hour + Duration::minutes(13)).await;
    assert_eq!(api.get("/v1/alerts", &admin).await.1["now"].as_array().unwrap().len(), 1);
    assert_eq!(api.send(Method::DELETE, "/v1/nodes/eu-1", &admin, json!({})).await.0, StatusCode::NO_CONTENT);
    sent.lock().unwrap().clear();
    look(hour + Duration::minutes(14)).await;
    assert_eq!(api.get("/v1/alerts", &admin).await.1["now"], json!([]));
    assert!(sent.lock().unwrap().is_empty());
}

#[tokio::test]
async fn webhooks_are_for_owners_and_keep_their_address_to_themselves() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let eve = api.user(&admin, "eve@example.com").await;
    let add = |who: &str, url: &str| {
        let (api, who, body) = (&api, who.to_string(), json!({ "url": url }));
        async move { api.send(Method::POST, "/v1/alerts/webhooks?team=bob", &who, body).await }
    };
    // Given a webhook of bob's team, at a public address
    let (s, w) = add(&bob, "https://hooks.slack.com/services/T0/B0/verysecret").await;
    assert_eq!(s, StatusCode::CREATED, "{w}");
    assert_eq!((&w["host"], &w["ending"]), (&json!("hooks.slack.com"), &json!("cret")));
    // Then it's shown without its secret, and only to owners
    let (_, settings) = api.get("/v1/alerts/settings?team=bob", &bob).await;
    assert!(!settings.to_string().contains("verysecret"), "{settings}");
    assert_eq!((&settings["email"], &settings["can_email"], &settings["to"]), (&json!(true), &json!(false), &json!(["bob@example.com"])));
    assert_eq!(api.get("/v1/alerts/settings?team=bob", &eve).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.get("/v1/alerts/settings", &bob).await.0, StatusCode::FORBIDDEN);
    // And nobody else can send to it or remove it
    let path = format!("/v1/alerts/webhooks/{}", w["id"]);
    assert_eq!(api.send(Method::POST, &format!("{path}/test"), &eve, json!({})).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.send(Method::DELETE, &path, &eve, json!({})).await.0, StatusCode::NOT_FOUND);
    // And a team can't make the server talk to its own network
    for url in ["http://example.com/", "https://127.0.0.1/", "https://169.254.169.254/latest/meta-data", "https://localhost/", "nonsense"] {
        assert_eq!(add(&bob, url).await.0, StatusCode::BAD_REQUEST, "{url}");
    }
    // A name can lead there too: that shows when it's used.
    let (_, w) = add(&bob, "https://localhost.:9/").await;
    let (s, t) = api.send(Method::POST, &format!("/v1/alerts/webhooks/{}/test", w["id"]), &bob, json!({})).await;
    assert_eq!((s, &t["last_error"]), (StatusCode::OK, &json!("it leads to a private address")), "{t}");
    for _ in 0..3 {
        assert_eq!(add(&bob, "https://example.com/hook").await.0, StatusCode::CREATED);
    }
    assert_eq!(add(&bob, "https://example.com/hook").await.0, StatusCode::CONFLICT);
    assert_eq!(api.send(Method::DELETE, &path, &bob, json!({})).await.0, StatusCode::NO_CONTENT);
    // And the audit log has it, without the address
    let (_, log) = api.get("/v1/teams/bob/audit-log?about=teams", &bob).await;
    assert!(log.to_string().contains("alerts.webhook.remove") && !log.to_string().contains("verysecret"), "{log}");
}

#[tokio::test]
async fn metrics_need_their_own_token() {
    let (_, admin, state, _, _) = setup_alerts().await;
    let router = |token: Option<&str>| api::app::router(state.clone().with_metrics(token.map(str::to_string)));
    let get = |router: Router, bearer: String| async move {
        let req = Request::builder().uri("/metrics").header("authorization", format!("Bearer {bearer}")).body(Body::empty()).unwrap();
        let r = router.oneshot(req).await.unwrap();
        let status = r.status();
        (status, String::from_utf8(r.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap())
    };
    // Given a server without a token for them, there are none
    assert_eq!(get(router(None), admin.clone()).await.0, StatusCode::NOT_FOUND);
    // With one, nothing else opens them, not even an admin's token
    let on = router(Some("0123456789abcdef"));
    assert_eq!(get(on.clone(), admin).await.0, StatusCode::UNAUTHORIZED);
    let (s, text) = get(on, "0123456789abcdef".into()).await;
    assert_eq!(s, StatusCode::OK);
    for line in ["dod_users 1", "dod_alerts{kind=\"node\"} 0", "dod_api_requests_total{status=\"4xx\"} 2"] {
        assert!(text.lines().any(|l| l == line), "{line} in {text}");
    }
}

#[tokio::test]
async fn logs_go_to_another_service_once_and_in_order() {
    use axum::http::HeaderMap;
    use std::sync::atomic::{AtomicU16, Ordering};
    // Given two teams' apps, and a service that takes logs
    let (api, admin, state, _, db) = setup_alerts().await;
    let bob = api.user(&admin, "bob@example.com").await;
    let mut apps = Vec::new();
    for (who, team) in [(&bob, "bob"), (&admin, "admin")] {
        let (build, sha) = snapshot(team);
        assert_eq!(api.upload(team, who, &sha, &build).await.0, StatusCode::OK);
        apps.push(app_id(&api.send(Method::POST, &format!("/v1/apps/{team}-app/deploys"), who, json!({ "build": sha })).await.1));
    }
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "eu-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();
    let print = |lines: &[(&str, &str, &str)]| {
        let output: Vec<Value> = lines.iter().map(|(id, app, text)| json!({ "id": id, "app": app, "at": chrono::Utc::now().timestamp_millis(), "kind": "out", "text": text })).collect();
        let (api, node) = (&api, &node);
        async move {
            let (s, v) = api.send(Method::POST, "/v1/node/report", node, json!({ "cores": 1, "idle_timeout_secs": 9, "apps": [], "output": output })).await;
            assert_eq!(s, StatusCode::OK, "{v}");
        }
    };
    type Got = Arc<std::sync::Mutex<Vec<(String, Value)>>>;
    let (got, status): (Got, Arc<AtomicU16>) = (Default::default(), Arc::new(AtomicU16::new(200)));
    let listen = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/logs?key=hidden", listen.local_addr().unwrap());
    let (g, st) = (got.clone(), status.clone());
    let take = axum::routing::post(move |h: HeaderMap, axum::Json(v): axum::Json<Value>| async move {
        let code = StatusCode::from_u16(st.load(Ordering::SeqCst)).unwrap();
        // Bigger than this service takes.
        if v.as_array().unwrap().len() > 2 {
            return StatusCode::PAYLOAD_TOO_LARGE;
        }
        if code.is_success() {
            g.lock().unwrap().push((h["x-key"].to_str().unwrap().to_string(), v));
        }
        code
    });
    tokio::spawn(async move { axum::serve(listen, axum::Router::new().route("/logs", take)).await });
    print(&[("a", &apps[0], "before")]).await;

    // When an admin sends every app's logs there
    let new = json!({ "url": url, "format": "json", "headers": { "X-Key": "s3cret" }, "requests": false });
    assert_eq!(api.send(Method::POST, "/v1/log-drains", &bob, new.clone()).await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.send(Method::POST, "/v1/log-drains?team=bob", &bob, new.clone()).await.0, StatusCode::BAD_REQUEST, "a private address");
    let (s, d) = api.send(Method::POST, "/v1/log-drains", &admin, new).await;
    assert_eq!(s, StatusCode::CREATED, "{d}");
    assert!(!d.to_string().contains("s3cret") && !d.to_string().contains("hidden"), "{d}");
    let send = || {
        let (state, db) = (state.clone(), db.clone());
        async move {
            use sea_orm::EntityTrait;
            let d = api::entity::log_drain::Entity::find().one(&db).await.unwrap().unwrap();
            state.drains.send_new(d).await.unwrap()
        }
    };
    let texts = || -> Vec<String> {
        let all = std::mem::take(&mut *got.lock().unwrap());
        all.iter().flat_map(|(k, v)| v.as_array().unwrap().iter().map(move |l| (k, l))).map(|(k, l)| {
            assert_eq!(k, "s3cret");
            format!("{}: {}", l["app"].as_str().unwrap(), l["message"].as_str().unwrap())
        }).collect()
    };
    // Then only what comes from now on arrives, once and in order, in parts it takes
    print(&[("b", &apps[0], "one"), ("c", &apps[1], "two"), ("d", &apps[0], "three"), ("d", &apps[0], "three")]).await;
    assert!(send().await && send().await);
    assert_eq!(texts(), ["bob-app: one", "admin-app: two", "bob-app: three"]);
    // And while it's away, nothing is lost
    status.store(500, Ordering::SeqCst);
    print(&[("e", &apps[0], "four")]).await;
    assert!(!send().await);
    let (_, all) = api.get("/v1/log-drains", &admin).await;
    assert_eq!(all[0]["error"], "it answered 500");
    assert!(all[0]["failing_since"].is_string());
    status.store(204, Ordering::SeqCst);
    assert!(send().await);
    assert_eq!(texts(), ["bob-app: four"]);
    let (_, all) = api.get("/v1/log-drains", &admin).await;
    assert_eq!((&all[0]["error"], &all[0]["failing_since"]), (&Value::Null, &Value::Null));

    // A team's has only its own apps' logs, and only its owners see it
    let of_bob = json!({ "url": "https://example.com/v1/logs", "format": "otlp" });
    let (s, d) = api.send(Method::POST, "/v1/log-drains?team=bob", &bob, of_bob).await;
    assert_eq!(s, StatusCode::CREATED, "{d}");
    let eve = api.user(&admin, "eve@example.com").await;
    let path = format!("/v1/log-drains/{}", d["id"]);
    assert_eq!(api.send(Method::DELETE, &path, &eve, json!({})).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.get("/v1/log-drains?team=bob", &eve).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_preview_has_its_own_address_and_data_and_goes_away() {
    use chrono::{Duration, Utc};
    // Given bob's app with a secret and a KV store
    let (api, admin, state, _, _) = setup_alerts().await;
    let bob = api.user(&admin, "bob@example.com").await;
    let eve = api.user(&admin, "eve@example.com").await;
    let (one, two) = (snapshot("one"), snapshot("two"));
    for (data, sha) in [&one, &two] {
        assert!(api.upload("bob", &bob, sha, data).await.0.is_success());
    }
    let settings = "[[kv]]\nbinding = \"CACHE\"\n[[cron]]\nname = \"tidy\"\nschedule = \"0 3 * * *\"\n";
    let new = json!({ "preview": "pr-1", "build": two.1, "settings": settings });
    let (s, e) = api.send(Method::POST, "/v1/apps/shop/previews", &bob, new.clone()).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{e}");
    let (_, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": one.1, "settings": settings })).await;
    let shop = app_id(&d);
    api.patch("/v1/apps/shop/env", &bob, json!({ "set": { "DB": "real", "KEY": "real" } })).await;
    let (s, e) = api.patch("/v1/apps/shop/preview-env", &bob, json!({ "set": { "DB": "test-db" } })).await;
    assert_eq!(s, StatusCode::OK, "{e}");
    assert!(!e.to_string().contains("test-db"));
    let current = |id: &str| api.bucket.current(id).unwrap();

    // When a new version is deployed as a preview
    let (s, p) = api.send(Method::POST, "/v1/apps/shop/previews", &bob, new.clone()).await;
    assert_eq!(s, StatusCode::CREATED, "{p}");
    let id = app_id(&p);
    // Then it's live on its own, with only what is set for previews
    assert!(id.starts_with("shop-pr-1-"), "{p}");
    assert_eq!((&p["created"], &p["missing_env"]), (&json!(true), &json!(["KEY"])));
    let m = current(&id).unwrap();
    assert!(m.preview && m.kv_of.is_empty() && m.build == two.1);
    let live = current(&shop).unwrap();
    assert!(!live.preview && live.build == one.1);
    assert_eq!(names(&api.get(&format!("/v1/apps/{id}/env"), &bob).await.1), ["DB"]);
    let (_, a) = api.get(&format!("/v1/apps/{id}"), &bob).await;
    assert_eq!((&a["preview"]["app"], &a["preview"]["name"]), (&json!(shop), &json!("pr-1")));

    // And its cron jobs, which don't run, aren't listed
    assert_eq!(api.get("/v1/apps/shop/cron", &bob).await.1.as_array().unwrap().len(), 1);
    assert_eq!(api.get(&format!("/v1/apps/{id}/cron"), &bob).await.1, json!([]));

    // When it's deployed again with the app's data
    let mut shared = new.clone();
    (shared["shared_data"], shared["days"]) = (json!(true), json!(30));
    let (_, p) = api.send(Method::POST, "/v1/apps/shop/previews", &bob, shared).await;
    // Then it's the same preview, on the app's stores and secrets
    assert_eq!((app_id(&p), &p["created"], &p["missing_env"]), (id.clone(), &json!(false), &json!([])));
    assert_eq!(current(&id).unwrap().kv_of, shop);
    assert_eq!(names(&api.get(&format!("/v1/apps/{id}/env"), &bob).await.1), ["DB", "KEY"]);
    let (_, all) = api.get("/v1/apps/shop/previews", &bob).await;
    assert_eq!((all.as_array().unwrap().len(), &all[0]["preview"], &all[0]["shared_data"]), (1, &json!("pr-1"), &json!(true)));

    // What only an app can do, a preview refuses, and nobody else sees it
    assert_eq!(api.patch(&format!("/v1/apps/{id}/env"), &bob, json!({ "set": { "A": "1" } })).await.0, StatusCode::CONFLICT);
    assert_eq!(api.send(Method::POST, &format!("/v1/apps/{id}/previews"), &bob, new.clone()).await.0, StatusCode::CONFLICT);
    assert_eq!(api.get("/v1/apps/shop/previews", &eve).await.0, StatusCode::NOT_FOUND);
    for (k, v) in [("preview", json!("Bad_Name")), ("days", json!(0)), ("days", json!(91)), ("build", json!("0".repeat(64)))] {
        let mut bad = new.clone();
        bad["preview"] = json!("pr-2");
        bad[k] = v;
        assert!(api.send(Method::POST, "/v1/apps/shop/previews", &bob, bad).await.0.is_client_error(), "{k}");
    }
    assert_eq!(api.get("/v1/apps/shop/previews", &bob).await.1.as_array().unwrap().len(), 1, "one that failed isn't kept");

    // A token for the app alone reaches its previews
    let (ci, _) = token(&api, &bob, json!({ "name": "ci", "app": "shop", "scopes": "apps:read apps:deploy" })).await;
    let mut second = new.clone();
    second["preview"] = json!("pr-2");
    let (s, p2) = api.send(Method::POST, "/v1/apps/shop/previews", &ci, second.clone()).await;
    assert_eq!(s, StatusCode::CREATED, "{p2}");
    assert_eq!(api.get(&format!("/v1/apps/{}", app_id(&p2)), &ci).await.0, StatusCode::OK);

    // When the preview is promoted
    let (s, d) = api.send(Method::POST, "/v1/apps/shop/previews/pr-1/promote", &ci, json!({})).await;
    // Then the app runs its build, as itself, and the preview stays
    assert_eq!((s, app_id(&d)), (StatusCode::OK, shop.clone()), "{d}");
    let live = current(&shop).unwrap();
    assert!(live.build == two.1 && !live.preview && live.kv_of.is_empty());
    assert!(current(&id).is_some());

    // When the first one's time is over
    let key = |app: &str| format!("kv/cells/{app}/CACHE/owner.json");
    for app in [&shop, &id] {
        api.bucket.store.put(&key(app), b"{}").unwrap();
    }
    assert_eq!(state.previews.drop_over(Utc::now() + Duration::days(6)).await.unwrap(), 0);
    assert_eq!(state.previews.drop_over(Utc::now() + Duration::days(8)).await.unwrap(), 1, "pr-2, after its 7 days");
    assert_eq!(state.previews.drop_over(Utc::now() + Duration::days(31)).await.unwrap(), 1);
    // Then it's gone with what it stored, and the app's data isn't
    assert_eq!(api.get(&format!("/v1/apps/{id}"), &bob).await.0, StatusCode::NOT_FOUND);
    assert!(current(&id).is_none() && !api.bucket.store.exists(&key(&id)).unwrap());
    assert!(current(&shop).is_some() && api.bucket.store.exists(&key(&shop)).unwrap());

    // One can be deleted by hand, and an app takes its previews with it
    let (_, p) = api.send(Method::POST, "/v1/apps/shop/previews", &bob, second.clone()).await;
    assert_eq!(api.send(Method::DELETE, "/v1/apps/shop/previews/pr-2", &ci, json!({})).await.0, StatusCode::NO_CONTENT);
    assert!(current(&app_id(&p)).is_none());
    let (_, p) = api.send(Method::POST, "/v1/apps/shop/previews", &bob, second).await;
    api.send(Method::DELETE, "/v1/apps/shop/live", &bob, json!({})).await;
    let (s, e) = api.send(Method::DELETE, "/v1/apps/shop", &bob, json!({})).await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{e}");
    assert!(current(&app_id(&p)).is_none());
}

fn names(vars: &Value) -> Vec<&str> {
    vars.as_array().unwrap().iter().map(|v| v["name"].as_str().unwrap()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn changes_at_once_keep_the_latest_secrets() {
    // Given an app with two versions
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (mut shas, mut versions) = (vec![], vec![]);
    for tag in ["one", "two"] {
        let (data, sha) = snapshot(tag);
        api.upload("bob", &bob, &sha, &data).await;
        let (s, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await;
        assert!(s.is_success(), "{d}");
        shas.push(sha);
        versions.push(d["version"].clone());
    }
    let id = api.bucket.apps().unwrap()[0].clone();
    let (by_name, by_id) = ("/v1/apps/shop".to_string(), format!("/v1/apps/{id}"));
    let mut last = 0;
    for i in 0..10 {
        // When its env changes twice, by name and by id, during a rollback and a deploy
        let set = |k: &str| json!({ "set": { k: i.to_string() } });
        let (paths, deploy) = ([format!("{by_name}/env"), format!("{by_id}/env")], json!({ "build": shas[i % 2] }));
        let (a, b, r, d) = tokio::join!(
            api.patch(&paths[0], &bob, set("A")),
            api.patch(&paths[1], &bob, set("B")),
            api.send(Method::POST, "/v1/apps/shop/rollback", &bob, json!({ "version": versions[0] })),
            api.send(Method::POST, "/v1/apps/shop/deploys", &bob, deploy),
        );
        for (s, v) in [&a, &b, &r, &d] {
            assert!(s.is_success(), "{v}");
        }
        // Then each change has a revision of its own, and the last one is live
        let mut revs = [a.1["revision"].as_u64().unwrap(), b.1["revision"].as_u64().unwrap()];
        revs.sort();
        assert_eq!(revs, [last + 1, last + 2]);
        last += 2;
        assert_eq!(api.bucket.current(&id).unwrap().unwrap().secrets, last, "round {i}");
        assert!(api.bucket.get_env(&id, last).unwrap().is_some());
    }
}

#[tokio::test]
async fn live_logs_end_with_the_right_to_see_them() {
    // Given carol, in bob's team, with live logs of its app open twice: once
    // with a token that is then revoked
    let every = std::time::Duration::from_millis(100);
    let (api, admin) = setup_with(8 << 20, |mut s| {
        s.check_streams = every;
        s
    })
    .await;
    let bob = api.user(&admin, "bob@example.com").await;
    let carol = api.user(&admin, "carol@example.com").await;
    api.send(Method::POST, "/v1/teams/bob/members", &bob, json!({ "email": "carol@example.com" })).await;
    api.send(Method::POST, "/v1/team-invitations/bob", &carol, json!({})).await;
    let (build, sha) = snapshot("one");
    api.upload("bob", &bob, &sha, &build).await;
    let (_, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha })).await;
    let shop = app_id(&d);
    let (other, id) = token(&api, &carol, json!({ "name": "other" })).await;
    let open = |t: String| {
        let req = Request::get(format!("/v1/apps/{shop}/logs/live")).header("authorization", format!("Bearer {t}"));
        api.router.clone().oneshot(req.body(Body::empty()).unwrap())
    };
    let mut streams = Vec::new();
    for t in [&bob, &carol, &other] {
        let resp = open(t.clone()).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        streams.push(resp.into_body());
    }
    // Longer than a few checks: still open
    for s in &mut streams {
        assert!(tokio::time::timeout(every * 3, s.frame()).await.is_err());
    }
    let over = std::time::Duration::from_secs(5);
    // When the token is revoked, its stream ends, and carol's other one stays
    let (s, _) = api.send(Method::DELETE, &format!("/v1/tokens/{id}"), &carol, Value::Null).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(tokio::time::timeout(over, streams[2].frame()).await.expect("it ends").is_none());
    assert!(tokio::time::timeout(every * 3, streams[1].frame()).await.is_err());
    // When carol is out of the team, that one ends too, and bob's stays
    let (s, _) = api.call(Method::DELETE, "/v1/teams/bob/members/carol@example.com", Some(&bob), Body::empty(), "").await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(tokio::time::timeout(over, streams[1].frame()).await.expect("it ends").is_none());
    assert!(tokio::time::timeout(every * 3, streams[0].frame()).await.is_err());
}

#[tokio::test]
async fn variables_for_a_new_app_count_against_the_apps_quota() {
    // Given a team that may have one app, and has it
    let (api, admin) = setup(8 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    api.send(Method::PUT, "/v1/teams/bob/quota", &admin, json!({ "apps": 1 })).await;
    let set = json!({ "set": { "A": "b" } });
    assert_eq!(api.patch("/v1/apps/one/env", &bob, set.clone()).await.0, StatusCode::OK);
    // Then variables can't make a second, as a deploy can't
    let (s, e) = api.patch("/v1/apps/two/env", &bob, set.clone()).await;
    assert!(s.is_client_error() && e["error"].as_str().unwrap().contains("can have 1"), "{s} {e}");
    assert_eq!(api.get("/v1/apps/two", &bob).await.0, StatusCode::NOT_FOUND);
    // And the first still takes them
    assert_eq!(api.patch("/v1/apps/one/env", &bob, set).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_version_says_where_it_comes_from_and_who_deployed_it() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (v1, sha1) = snapshot("source");
    api.upload("bob", &bob, &sha1, &v1).await;
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let body = json!({ "build": sha1, "commit": commit, "title": "Fix the cart", "uncommitted": true, "note": "before the sale" });
    let (s, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, body.clone()).await;
    assert_eq!(s, StatusCode::CREATED, "{d}");
    let (_, v) = api.get("/v1/apps/shop/versions", &bob).await;
    let of_bob = json!({ "commit": commit, "title": "Fix the cart", "uncommitted": true, "note": "before the sale", "by": "bob@example.com" });
    assert_eq!(v[0]["source"], of_bob);
    assert_eq!(api.get("/v1/apps/shop", &bob).await.1["live"]["source"], of_bob);
    assert_eq!(api.get("/v1/apps", &bob).await.1[0]["live"]["source"], of_bob);
    let (_, e) = api.get("/v1/apps/shop/events", &bob).await;
    assert_eq!(e[0]["detail"], json!(format!("{}: before the sale", d["version"].as_str().unwrap())));

    // An admin deploys the same again: the version is what it was, its last deploy theirs.
    let (s, again) = api.send(Method::POST, "/v1/apps/shop/deploys", &admin, json!({ "build": sha1, "team": "bob" })).await;
    assert_eq!((s, &again["version"]), (StatusCode::CREATED, &d["version"]), "{again}");
    let (_, v) = api.get("/v1/apps/shop/versions", &bob).await;
    assert_eq!((&v[0]["source"]["commit"], v[0]["source"]["by"].as_str()), (&Value::Null, Some("admin@example.com")));

    // A preview's goes with it when it's promoted.
    let preview = json!({ "preview": "pr-1", "build": sha1, "settings": "memory = \"64MB\"", "commit": commit, "note": "try it" });
    assert_eq!(api.send(Method::POST, "/v1/apps/shop/previews", &bob, preview).await.0, StatusCode::CREATED);
    let (_, p) = api.get("/v1/apps/shop/previews", &bob).await;
    assert_eq!(p[0]["live"]["source"]["by"], json!("bob@example.com"));
    let (s, _) = api.send(Method::POST, &format!("/v1/apps/{}/previews/pr-1/promote", app_id(&d)), &admin, Value::Null).await;
    assert_eq!(s, StatusCode::OK);
    let (_, v) = api.get("/v1/apps/shop", &bob).await;
    let source = &v["live"]["source"];
    assert_eq!((source["commit"].as_str(), source["note"].as_str(), source["by"].as_str()), (Some(commit), Some("try it"), Some("admin@example.com")));

    let bad = json!({ "build": sha1, "commit": "main" });
    assert_eq!(api.send(Method::POST, "/v1/apps/shop/deploys", &bob, bad).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn an_app_is_restarted() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (v1, sha1) = snapshot("restart");
    api.upload("bob", &bob, &sha1, &v1).await;
    let (_, d) = api.send(Method::POST, "/v1/apps/shop/deploys", &bob, json!({ "build": sha1 })).await;
    let shop = app_id(&d);
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "node-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();
    let (_, before) = api.get("/v1/node/changes?wait=0", &node).await;
    let restart = "/v1/apps/shop/restart";

    let (s, r) = api.send(Method::POST, restart, &bob, Value::Null).await;
    assert_eq!((s, r), (StatusCode::OK, json!({ "app": shop, "version": d["version"], "running": false })));
    let live = api.bucket.current(&shop).unwrap().unwrap();
    assert_eq!(live.revision(), format!("{}+r1", d["version"].as_str().unwrap()), "nodes start what has another revision");
    let after = format!("/v1/node/changes?wait=0&epoch={}&after={}", before["epoch"].as_str().unwrap(), before["seq"]);
    assert_eq!(api.get(&after, &node).await.1["apps"], json!([shop]));
    let (_, e) = api.get("/v1/apps/shop/events", &bob).await;
    assert_eq!((e[0]["action"].as_str(), e[0]["by"].as_str()), (Some("restart"), Some("bob@example.com")));

    // Who can't deploy can't restart, and there must be something to start.
    let (reads, _) = token(&api, &bob, json!({ "name": "reads", "scopes": "apps:read" })).await;
    assert_eq!(api.send(Method::POST, restart, &reads, Value::Null).await.0, StatusCode::FORBIDDEN);
    let carol = api.user(&admin, "carol@example.com").await;
    assert_eq!(api.send(Method::POST, restart, &carol, Value::Null).await.0, StatusCode::NOT_FOUND);
    api.send(Method::DELETE, "/v1/apps/shop/live", &bob, Value::Null).await;
    let (s, e) = api.send(Method::POST, restart, &bob, Value::Null).await;
    assert!(s == StatusCode::CONFLICT && e["error"].as_str().unwrap().contains("not live"), "{e}");
}

#[tokio::test]
async fn a_version_that_doesnt_start_isnt_deployed() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let (v1, sha1) = snapshot("check");
    api.upload("bob", &bob, &sha1, &v1).await;
    assert_eq!(api.get("/v1/platform", &bob).await.1["deploy_checks"], json!(true));
    let deploys = "/v1/apps/shop/deploys";
    let checked = json!({ "build": sha1, "settings": "memory = \"64MB\"", "check": true });

    // No node can say: nothing is deployed.
    let (s, e) = api.send(Method::POST, deploys, &bob, checked.clone()).await;
    assert!(s == StatusCode::SERVICE_UNAVAILABLE && e["error"].as_str().unwrap().contains("nothing was deployed"), "{e}");
    let (_, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "node-1", "allow_http": true })).await;
    let node = n["token"].as_str().unwrap().to_string();
    api.get("/v1/node/work?node=n1&wait=0", &node).await;
    let works = |answer: Value| {
        let (api, node) = (&api, &node);
        async move {
            let (_, job) = api.get("/v1/node/work?node=n1&wait=10", node).await;
            let live = api.bucket.current(job["app"].as_str().unwrap()).unwrap();
            api.send(Method::POST, &format!("/v1/node/work/{}", job["id"].as_str().unwrap()), node, answer).await;
            (job["task"].clone(), live)
        }
    };
    let fails = json!({ "status": 409, "body": { "error": "exited during startup: exit status: 1. The last it printed:\nno DATABASE_URL" } });
    let ((s, e), (task, live)) = tokio::join!(api.send(Method::POST, deploys, &bob, checked.clone()), works(fails.clone()));
    let said = e["error"].as_str().unwrap();
    assert!(s == StatusCode::CONFLICT && said.contains("wasn't deployed") && said.ends_with("no DATABASE_URL"), "{e}");
    assert_eq!((task["do"].as_str(), task["manifest"]["build"].as_str()), (Some("check"), Some(sha1.as_str())));
    assert!(live.is_none(), "not live while it's checked");
    assert_eq!(api.get("/v1/apps", &bob).await.1, json!([]), "no app is left of it");

    let ((s, d), _) = tokio::join!(api.send(Method::POST, deploys, &bob, checked.clone()), works(json!({ "status": 200, "body": { "ready_ms": 9 } })));
    assert_eq!(s, StatusCode::CREATED, "{d}");
    // A node from before checks.
    let other = json!({ "build": sha1, "check": true });
    let ((s, e), _) = tokio::join!(api.send(Method::POST, deploys, &bob, other.clone()), works(json!({ "status": 501, "body": { "error": "?" } })));
    assert!(s == StatusCode::SERVICE_UNAVAILABLE && e["error"].as_str().unwrap().contains("older version"), "{e}");
    assert_eq!(api.get("/v1/apps/shop", &bob).await.1["live"]["version"], d["version"]);

    // A preview that fails leaves none behind; a static site has nothing to start.
    let preview = json!({ "preview": "pr-1", "build": sha1, "check": true });
    let ((s, _), _) = tokio::join!(api.send(Method::POST, "/v1/apps/shop/previews", &bob, preview), works(fails));
    assert_eq!((s, api.get("/v1/apps/shop/previews", &bob).await.1), (StatusCode::CONFLICT, json!([])));
}

#[tokio::test]
async fn only_who_is_signed_in_hears_the_version() {
    let (api, admin) = setup(1 << 20).await;
    let ask = |path: &'static str, token: &str| {
        let req = axum::http::Request::builder().uri(path).header("authorization", format!("Bearer {token}")).body(Body::empty()).unwrap();
        api.router.clone().oneshot(req)
    };
    let version = |r: &axum::response::Response| r.headers().get(store::VERSION_HEADER).map(|v| v.to_str().unwrap().to_string());
    assert_eq!(version(&ask("/v1/apps", &admin).await.unwrap()).as_deref(), Some(store::VERSION));
    assert_eq!(version(&ask("/v1/apps/nope", &admin).await.unwrap()).as_deref(), Some(store::VERSION), "with an error too");
    for (path, token) in [("/v1/apps", "dod_wrong"), ("/health", "dod_wrong"), ("/v1/nope", admin.as_str())] {
        assert_eq!(version(&ask(path, token).await.unwrap()), None, "{path}");
    }
}

/// What a node with this key says in its report, from `ip`.
async fn link_report(api: &Api, token: &str, kv: &str, key: Option<&str>, address: Option<&str>, ip: &str) -> StatusCode {
    let body = json!({ "cores": 4, "idle_timeout_secs": 20, "apps": [],
        "link": { "node": kv, "key": key, "port": 8091, "address": address, "peers": [{ "name": "home", "ok": false, "error": "no connection" }] } });
    let req = Request::builder()
        .method(Method::POST)
        .uri("/v1/node/report")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .extension(axum::extract::ConnectInfo::<std::net::SocketAddr>(format!("{ip}:5000").parse().unwrap()));
    api.router.clone().oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap().status()
}

#[tokio::test]
async fn nodes_get_the_list_of_the_others() {
    let (api, state) = fresh().await;
    let admin = first_admin(&state).await;
    let add = |name: &'static str| {
        let (api, admin) = (&api, &admin);
        async move {
            let (s, n) = api.send(Method::POST, "/v1/nodes", admin, json!({ "name": name, "allow_http": true })).await;
            assert_eq!(s, StatusCode::CREATED, "{n}");
            n["token"].as_str().unwrap().to_string()
        }
    };
    let (home, eu, us) = (add("home").await, add("eu-1").await, add("us-1").await);
    state.nodes.mark_main(&home).await.unwrap();

    // Alone at first. This server's public address isn't known here, so the
    // main node says its own.
    assert_eq!(link_report(&api, &home, "nhome", Some("a2V5MQ=="), Some("198.51.100.1"), "127.0.0.1").await, StatusCode::OK);
    let (s, list) = api.get("/v1/node/peers?wait=0", &home).await;
    assert_eq!((s, list["peers"].clone()), (StatusCode::OK, json!([])));

    // A node that reports is on the others' lists at once, at the address it
    // came from, and has them on its own.
    let waiting = {
        let (router, home, version) = (api.router.clone(), home.clone(), list["version"].as_str().unwrap().to_string());
        tokio::spawn(async move {
            let req = Request::builder().uri(format!("/v1/node/peers?wait=20&have={version}")).header("authorization", format!("Bearer {home}"));
            let resp = router.oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
            serde_json::from_slice::<Value>(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap()
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    link_report(&api, &eu, "neu", Some("a2V5Mg=="), None, "203.0.113.7").await;
    let list = tokio::time::timeout(std::time::Duration::from_secs(5), waiting).await.expect("it hears at once").unwrap();
    assert_eq!(list["peers"], json!([{ "name": "eu-1", "node": "neu", "key": "a2V5Mg==", "address": "203.0.113.7:8091" }]));
    let (_, theirs) = api.get("/v1/node/peers?wait=0", &eu).await;
    assert_eq!(theirs["peers"], json!([{ "name": "home", "node": "nhome", "key": "a2V5MQ==", "address": "198.51.100.1:8091" }]));

    // Shared requests: off at first, and only the main node hears of it.
    assert_eq!(list["share"], false);
    assert_eq!(api.get("/v1/fleet", &admin).await.1, json!({ "share_requests": false }));
    let bob = api.user(&admin, "bob@example.com").await;
    assert_eq!(api.send(Method::PUT, "/v1/fleet", &bob, json!({ "share_requests": true })).await.0, StatusCode::FORBIDDEN);
    assert_eq!(api.send(Method::PUT, "/v1/fleet", &admin, json!({ "share_requests": true })).await.1, json!({ "share_requests": true }));
    let (_, now) = api.get(&format!("/v1/node/peers?wait=20&have={}", list["version"].as_str().unwrap()), &home).await;
    assert_eq!(now["share"], true, "at once");
    assert_eq!(api.get("/v1/node/peers?wait=0", &eu).await.1["share"], false);

    // The Fleet page shows who reaches whom.
    let (_, nodes) = api.get("/v1/nodes", &admin).await;
    let of = |nodes: &Value, name: &str| nodes.as_array().unwrap().iter().find(|n| n["name"] == name).unwrap().clone();
    assert_eq!(of(&nodes, "eu-1")["live"]["link"]["peers"][0]["error"], "no connection");
    assert_eq!(of(&nodes, "eu-1")["live"]["link"]["by_hand"], false);

    // A copy of its disk isn't taken for it.
    link_report(&api, &us, "neu", Some("a2V5Mg=="), None, "203.0.113.8").await;
    let (_, list) = api.get("/v1/node/peers?wait=0", &home).await;
    assert_eq!(list["peers"].as_array().unwrap().len(), 1, "{list}");
    let (_, nodes) = api.get("/v1/nodes", &admin).await;
    assert!(of(&nodes, "us-1")["link_problem"].as_str().unwrap().contains("copy of eu-1's"), "{nodes}");

    // Removed: off every list at once, and what it owned is free. It hears
    // that it was removed, not only that its token is unknown.
    assert_eq!(api.send(Method::DELETE, "/v1/nodes/eu-1", &admin, json!({})).await.0, StatusCode::NO_CONTENT);
    let (_, list) = api.get("/v1/node/peers?wait=0", &home).await;
    assert_eq!((list["peers"].clone(), list["removed"].clone()), (json!([]), json!(["neu"])));
    assert_eq!(api.get("/v1/node/peers?wait=0", &eu).await.0, StatusCode::GONE);
    assert_eq!(api.get("/v1/node/peers?wait=0", "dodn_unknown").await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(api.get("/v1/node/peers?wait=0", &admin).await.0, StatusCode::UNAUTHORIZED);

    // It joins again: its data counts as its own again.
    let again = add("eu-2").await;
    link_report(&api, &again, "neu", Some("a2V5Mg=="), None, "203.0.113.7").await;
    let (_, list) = api.get("/v1/node/peers?wait=0", &home).await;
    assert_eq!((list["peers"][0]["name"].clone(), list["removed"].clone()), (json!("eu-2"), json!([])));

    // A new token: the key that came with the old one counts no more.
    assert_eq!(api.send(Method::POST, "/v1/nodes/eu-2/token", &admin, json!({ "allow_http": true })).await.0, StatusCode::OK);
    assert_eq!(api.get("/v1/node/peers?wait=0", &home).await.1["peers"], json!([]));
}
