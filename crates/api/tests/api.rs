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

struct Api {
    router: Router,
    bucket: Bucket,
    _dir: tempfile::TempDir,
}

async fn setup(max_build: u64) -> (Api, String) {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.path().join("bucket")).unwrap());
    let bucket = Bucket::new(store);
    let db = api::db::open("sqlite::memory:").await.unwrap();
    let master = api::secrets::crypto::MasterKey::from_hex(&"5e".repeat(32)).unwrap();
    let state = AppState::new(db, bucket.clone(), master, dir.path().to_path_buf(), max_build, "http://deploy.test", store::url::AppUrls::parse("https://{app}.apps.test").ok());
    let admin = state.users.create(None, CreateUser { email: "admin@example.com".into(), admin: true }).await.unwrap();
    (Api { router: api::app::router(state), bucket, _dir: dir }, admin.token)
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
        v["token"].as_str().unwrap().to_string()
    }
}

fn snapshot(tag: &str) -> (Vec<u8>, String) {
    let mut data = vec![0x7f, b'E', b'L', b'F'];
    data.extend_from_slice(tag.as_bytes());
    let sha = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    (data, sha)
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
    assert_eq!(d1["url"].as_str(), Some("https://hello.apps.test"));
    assert_eq!(api.bucket.current("hello").unwrap().unwrap().target, "linux-x64");

    // The name is bob's now.
    api.upload("carol", &carol, &sha2, &v2).await;
    let (s, _) = api.send(Method::POST, "/v1/apps/hello/deploys", &carol, json!({ "build": sha2 })).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(api.get("/v1/apps/hello", &carol).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.get("/v1/apps", &carol).await.1, json!([]));

    std::thread::sleep(std::time::Duration::from_millis(1100)); // versions sort by second
    api.upload("bob", &bob, &sha2, &v2).await;
    let (s, d2) = api.send(Method::POST, "/v1/apps/hello/deploys", &bob, json!({ "build": sha2 })).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(d2["previous"], d1["version"]);

    // Versions show env names, never values.
    let (_, versions) = api.get("/v1/apps/hello/versions", &bob).await;
    assert_eq!(versions.as_array().unwrap().len(), 2);
    assert_eq!(versions[0]["live"], true);
    assert_eq!(versions[1]["settings"], json!({ "limits": ["memory"], "env": ["API_KEY"] }));
    assert!(!versions.to_string().contains("s3cret"));

    let (s, r) = api.send(Method::POST, "/v1/apps/hello/rollback", &bob, json!({})).await;
    assert_eq!((s, &r["version"]), (StatusCode::OK, &d1["version"]));
    let (s, _) = api.call(Method::DELETE, "/v1/apps/hello/live", Some(&bob), Body::empty(), "").await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(api.bucket.current("hello").unwrap().is_none());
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
    let (s, _) = api.send(Method::POST, "/v1/teams/acme/members", &bob, json!({ "email": "carol@example.com" })).await;
    assert_eq!(s, StatusCode::OK);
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
    let (s, _) = api.send(Method::POST, "/v1/apps/web/deploys", &bob, json!({ "build": sha, "team": "acme" })).await;
    assert_eq!(s, StatusCode::CREATED);
    // Carol is in acme too, so she sees it.
    assert_eq!(api.get("/v1/apps", &carol).await.1[0]["name"], "web");

    let (big, sha) = snapshot("this one is over sixteen bytes");
    assert_eq!(api.upload("acme", &bob, &sha, &big).await.0, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn env_is_write_only() {
    let (api, admin) = setup(1 << 20).await;
    let bob = api.user(&admin, "bob@example.com").await;
    let carol = api.user(&admin, "carol@example.com").await;
    let (s, n) = api.send(Method::POST, "/v1/nodes", &admin, json!({ "name": "eu-1" })).await;
    assert_eq!(s, StatusCode::CREATED);
    let node = n["token"].as_str().unwrap().to_string();
    assert!(node.starts_with("dodn_"));
    assert_eq!(api.send(Method::POST, "/v1/nodes", &bob, json!({ "name": "x" })).await.0, StatusCode::FORBIDDEN);

    // Env can be set before the first deploy: that claims the name.
    let (s, e) = api.patch("/v1/apps/hello/env", &bob, json!({ "set": { "DB_PASSWORD": "hunter2", "LOG": "debug" } })).await;
    assert_eq!(s, StatusCode::OK, "{e}");
    assert_eq!((e["revision"].as_i64(), e["restarting"].as_bool()), (Some(1), Some(false)));
    assert!(!e.to_string().contains("hunter2"));
    let (s, list) = api.get("/v1/apps/hello/env", &bob).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list[0]["name"], "DB_PASSWORD");
    assert_eq!(list[0]["updated_by"], "bob@example.com");
    assert!(!list.to_string().contains("hunter2"));

    // Not readable by other teams, by user tokens on the node route, or by
    // node tokens on user routes.
    assert_eq!(api.get("/v1/apps/hello/env", &carol).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api.patch("/v1/apps/hello/env", &carol, json!({ "set": { "X": "y" } })).await.0, StatusCode::CONFLICT);
    assert_eq!(api.get("/v1/node/apps/hello/env", &bob).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(api.get("/v1/node/apps/hello/env", &admin).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(api.get("/v1/apps/hello/env", &node).await.0, StatusCode::UNAUTHORIZED);

    // The node gets the values.
    let (s, v) = api.get("/v1/node/apps/hello/env", &node).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v, json!({ "app": "hello", "revision": 1, "env": { "DB_PASSWORD": "hunter2", "LOG": "debug" } }));

    // Deploying writes the revision to the bucket; a change bumps it there.
    let (data, sha) = snapshot("one");
    api.upload("bob", &bob, &sha, &data).await;
    let (s, _) = api.send(Method::POST, "/v1/apps/hello/deploys", &bob, json!({ "build": sha })).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(api.bucket.current("hello").unwrap().unwrap().secrets, 1);
    let (_, e) = api.patch("/v1/apps/hello/env", &bob, json!({ "set": { "DB_PASSWORD": "new" }, "unset": ["LOG", "NOPE"] })).await;
    assert_eq!((e["revision"].as_i64(), e["restarting"].as_bool()), (Some(2), Some(true)));
    assert_eq!(e["not_set"], json!(["NOPE"]));
    let live = api.bucket.current("hello").unwrap().unwrap();
    assert_eq!(live.secrets, 2);
    assert!(!serde_json::to_string(&live).unwrap().contains("new"), "values never reach the bucket");
    assert_eq!(api.get("/v1/node/apps/hello/env", &node).await.1["env"], json!({ "DB_PASSWORD": "new" }));

    // Unsetting only names that aren't set changes nothing: no restart.
    let (_, e) = api.patch("/v1/apps/hello/env", &bob, json!({ "unset": ["NOPE"] })).await;
    assert_eq!((e["revision"].as_i64(), e["restarting"].as_bool()), (Some(2), Some(false)));

    // Bad names and reserved ones are refused; nothing changes.
    for bad in [json!({ "set": { "PATH": "/x" } }), json!({ "set": { "1X": "y" } }), json!({}), json!({ "set": { "A": "1" }, "unset": ["A"] })] {
        assert_eq!(api.patch("/v1/apps/hello/env", &bob, bad).await.0, StatusCode::BAD_REQUEST);
    }
    assert_eq!(api.bucket.current("hello").unwrap().unwrap().secrets, 2);

    // A removed node can't fetch anymore.
    let (s, _) = api.call(Method::DELETE, "/v1/nodes/eu-1", Some(&admin), Body::empty(), "").await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(api.get("/v1/node/apps/hello/env", &node).await.0, StatusCode::UNAUTHORIZED);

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
