//! Signing in with another service, against a provider made up here.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use api::sso::{Kind, Provider, SsoConfig};
use api::state::AppState;
use api::users::model::CreateUser;
use axum::body::Body;
use axum::extract::{Form, State};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::prelude::{Engine, BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use store::blob::FsStore;
use store::bucket::Bucket;
use tower::ServiceExt;

const PW: &str = "correct horse battery";

/// What the provider knows: a code's challenge and who it's for.
#[derive(Clone, Default)]
struct Fake(Arc<Mutex<HashMap<String, (String, Value)>>>);

impl Fake {
    /// Someone says yes at the provider: the code they come back with.
    fn approve(&self, url: &str, who: Value) -> String {
        let code = format!("code{}", self.0.lock().unwrap().len());
        self.0.lock().unwrap().insert(code.clone(), (query(url, "code_challenge"), who));
        code
    }
}

fn query(url: &str, key: &str) -> String {
    url.split(['?', '&']).find_map(|kv| kv.strip_prefix(&format!("{key}="))).unwrap_or_default().to_string()
}

async fn token(State(f): State<Fake>, headers: HeaderMap, Form(q): Form<HashMap<String, String>>) -> (StatusCode, Json<Value>) {
    let basic = format!("Basic {}", BASE64_STANDARD.encode("me:hush"));
    let in_header = headers.get("authorization").is_some_and(|a| a.to_str().unwrap() == basic);
    let in_form = q.get("client_id").map(String::as_str) == Some("me") && q.get("client_secret").map(String::as_str) == Some("hush");
    let known = f.0.lock().unwrap().get(&q["code"]).cloned();
    let proven = known.is_some_and(|(challenge, _)| challenge == BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(&q["code_verifier"])));
    if !proven || !(in_header || in_form) || !q["redirect_uri"].starts_with("http://deploy.test/oauth/callback/") {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid_grant" })));
    }
    (StatusCode::OK, Json(json!({ "access_token": q["code"], "token_type": "bearer" })))
}

/// The person the token is for; GitHub's addresses are in `emails`.
async fn who(State(f): State<Fake>, headers: HeaderMap) -> Json<Value> {
    let code = headers["authorization"].to_str().unwrap().strip_prefix("Bearer ").unwrap();
    Json(f.0.lock().unwrap()[code].1.clone())
}

async fn emails(s: State<Fake>, headers: HeaderMap) -> Json<Value> {
    Json(who(s, headers).await.0["emails"].clone())
}

struct Site {
    router: Router,
    state: AppState,
    fake: Fake,
    _dir: tempfile::TempDir,
}

async fn site() -> Site {
    let fake = Fake::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", listener.local_addr().unwrap());
    let found = json!({ "issuer": at, "authorization_endpoint": format!("{at}/authorize"), "token_endpoint": format!("{at}/token"), "userinfo_endpoint": format!("{at}/userinfo") });
    let provider = Router::new()
        .route("/.well-known/openid-configuration", get(move || async move { Json(found) }))
        .route("/token", post(token))
        .route("/login/oauth/access_token", post(token))
        .route("/userinfo", get(who))
        .route("/user", get(who))
        .route("/user/emails", get(emails))
        .with_state(fake.clone());
    tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });

    let one = |id: &'static str, name: &str, kind| Provider { id, name: name.into(), client_id: "me".into(), client_secret: "hush".into(), kind };
    let cfg = SsoConfig {
        providers: vec![
            one("github", "GitHub", Kind::GitHub { site: at.clone(), api: at.clone() }),
            one("oidc", "Acme", Kind::Oidc { issuer: at.clone() }),
        ],
    };
    // Two providers at one address would share their identities.
    let mut cfg = cfg;
    cfg.providers[0].kind = Kind::GitHub { site: at.replace("127.0.0.1", "localhost"), api: at };
    let dir = tempfile::tempdir().unwrap();
    let bucket = Bucket::new(Arc::new(FsStore::open(&dir.path().join("bucket")).unwrap()));
    let db = api::db::open("sqlite::memory:").await.unwrap();
    let master = api::secrets::crypto::MasterKey::from_hex(&"5e".repeat(32)).unwrap();
    let state = AppState::new(db, bucket, master, dir.path().to_path_buf(), 1 << 20, "http://deploy.test", None).with_sso(cfg);
    Site { router: api::app::router(state.clone()), state, fake, _dir: dir }
}

struct Reply {
    status: StatusCode,
    location: String,
    cookies: HashMap<String, String>,
    body: Value,
}

impl Site {
    async fn send(&self, method: Method, path: &str, cookies: &HashMap<String, String>, body: Option<Value>) -> Reply {
        let jar = cookies.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ");
        let req = Request::builder().method(method).uri(path).header("cookie", jar).header("x-dod-console", "1").header("content-type", "application/json");
        let r = self.router.clone().oneshot(req.body(body.map_or(Body::empty(), |b| Body::from(b.to_string()))).unwrap()).await.unwrap();
        let set = r.headers().get_all("set-cookie").iter().map(|c| c.to_str().unwrap().split(';').next().unwrap().split_once('=').unwrap());
        let cookies = set.filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let (status, location) = (r.status(), r.headers().get("location").map(|l| l.to_str().unwrap().to_string()).unwrap_or_default());
        let bytes = r.into_body().collect().await.unwrap().to_bytes();
        Reply { status, location, cookies, body: serde_json::from_slice(&bytes).unwrap_or(Value::Null) }
    }

    async fn invite(&self, email: &str) -> String {
        let made = self.state.users.create(None, CreateUser { email: email.into(), admin: false }).await.unwrap();
        made.setup_url.split("code=").nth(1).unwrap().to_string()
    }

    /// An account with a password, signed in.
    async fn account(&self, email: &str) -> HashMap<String, String> {
        let code = self.invite(email).await;
        self.send(Method::POST, &format!("/v1/invites/{code}"), &HashMap::new(), Some(json!({ "password": PW }))).await.cookies
    }

    /// Signs in as `who` at the provider.
    async fn sign_in(&self, provider: &str, who: Value) -> Reply {
        let away = self.send(Method::GET, &format!("/oauth/start/{provider}?next=/console/kv"), &HashMap::new(), None).await;
        let code = self.fake.approve(&away.location, who);
        self.come_back(provider, &away, &code, &away.cookies).await
    }

    async fn come_back(&self, provider: &str, away: &Reply, code: &str, cookies: &HashMap<String, String>) -> Reply {
        let path = format!("/oauth/callback/{provider}?code={code}&state={}", query(&away.location, "state"));
        self.send(Method::GET, &path, cookies, None).await
    }

    async fn me(&self, cookies: &HashMap<String, String>) -> Value {
        self.send(Method::GET, "/v1/me", cookies, None).await.body["email"].clone()
    }
}

fn ada(sub: &str, email: &str) -> Value {
    json!({ "sub": sub, "email": email, "email_verified": true })
}

#[tokio::test]
async fn an_invited_account_signs_in_with_its_verified_address() {
    let s = site().await;
    s.invite("ada@example.com").await;
    let v = s.send(Method::GET, "/v1/sign-in-options", &HashMap::new(), None).await.body;
    assert_eq!(v, json!([{ "id": "github", "name": "GitHub" }, { "id": "oidc", "name": "Acme" }]));

    // Nobody without an account, or with an address nobody checked.
    assert_eq!(s.sign_in("oidc", ada("9", "eve@example.com")).await.location, "/login?sso=no-account");
    let unchecked = json!({ "sub": "8", "email": "ada@example.com", "email_verified": false });
    let r = s.sign_in("oidc", unchecked).await;
    assert!(r.location == "/login?sso=no-account" && !r.cookies.contains_key("dod_session"));

    let r = s.sign_in("oidc", ada("1", "Ada@Example.com")).await;
    assert_eq!((r.status, r.location.as_str()), (StatusCode::SEE_OTHER, "/console/kv"));
    assert_eq!(s.me(&r.cookies).await, "ada@example.com");
    // From then on it's the id that counts, not the address.
    assert_eq!(s.me(&s.sign_in("oidc", ada("1", "ada@new.example.com")).await.cookies).await, "ada@example.com");
    assert_eq!(s.sign_in("oidc", ada("2", "ada@example.com")).await.location, "/login?sso=no-account", "someone else has the address now");

    // GitHub: any verified address.
    let mail = |e: &str, primary: bool, verified: bool| json!({ "email": e, "primary": primary, "verified": verified });
    let unverified = json!({ "id": 6, "login": "eve", "emails": [mail("ada@example.com", true, false)] });
    assert_eq!(s.sign_in("github", unverified).await.location, "/login?sso=no-account");
    let hub = json!({ "id": 7, "login": "ada", "emails": [mail("ada@example.com", false, true), mail("ada@home.example.com", true, true)] });
    assert_eq!(s.me(&s.sign_in("github", hub).await.cookies).await, "ada@example.com");
}

#[tokio::test]
async fn a_sign_in_started_elsewhere_is_refused() {
    let s = site().await;
    s.invite("ada@example.com").await;
    let away = s.send(Method::GET, "/oauth/start/oidc?next=//evil.example.com", &HashMap::new(), None).await;
    assert_eq!(query(&away.location, "code_challenge_method"), "S256");
    let code = s.fake.approve(&away.location, ada("1", "ada@example.com"));
    // Another browser (no cookie, or its own), another provider, a made-up code.
    assert_eq!(s.come_back("oidc", &away, &code, &HashMap::new()).await.location, "/login?sso=cancelled");
    let other = s.send(Method::GET, "/oauth/start/oidc", &HashMap::new(), None).await;
    assert_eq!(s.come_back("oidc", &away, &code, &other.cookies).await.location, "/login?sso=cancelled");
    assert_eq!(s.come_back("oidc", &other, &code, &other.cookies).await.location, "/login?sso=failed", "PKCE");
    // The right one: only once, and not on to another site.
    assert_eq!(s.come_back("oidc", &away, &code, &away.cookies).await.location, "/");
    assert_eq!(s.come_back("oidc", &away, &code, &away.cookies).await.location, "/login?sso=cancelled");
    let away = s.send(Method::GET, "/oauth/start/oidc?next=/%09/evil.example.com", &HashMap::new(), None).await;
    let code = s.fake.approve(&away.location, ada("1", "ada@example.com"));
    assert_eq!(s.come_back("oidc", &away, &code, &away.cookies).await.location, "/");
    let away = s.send(Method::GET, "/oauth/start/oidc", &HashMap::new(), None).await;
    let code = s.fake.approve(&away.location, ada("1", "ada@example.com"));
    assert_eq!(s.come_back("github", &away, &code, &away.cookies).await.location, "/login?sso=cancelled");
    assert_eq!(s.send(Method::GET, "/oauth/start/google", &HashMap::new(), None).await.location, "/login?sso=failed", "not set up");
}

#[tokio::test]
async fn two_step_sign_in_still_takes_a_code() {
    let s = site().await;
    let here = s.account("ada@example.com").await;
    let v = s.send(Method::POST, "/v1/me/two-step", &here, Some(json!({ "password": PW }))).await.body;
    let secret = v["secret"].as_str().unwrap().to_string();
    let code = json!({ "code": api::two_step::totp::shown(&secret, 0) });
    let recovery = s.send(Method::POST, "/v1/me/two-step/confirm", &here, Some(code)).await.body["codes"].clone();

    let r = s.sign_in("oidc", ada("1", "ada@example.com")).await;
    assert_eq!(r.location, "/login?sso=code&next=%2Fconsole%2Fkv");
    assert!(!r.cookies.contains_key("dod_session"));
    let step = |code: Value, cookies: HashMap<String, String>| {
        let s = &s;
        async move { s.send(Method::POST, "/v1/session/code", &cookies, Some(json!({ "code": code }))).await }
    };
    assert_eq!(step(recovery[0].clone(), HashMap::new()).await.status, StatusCode::UNAUTHORIZED);
    let wrong = step(json!("000000x"), r.cookies.clone()).await;
    assert_eq!((wrong.status, wrong.body["code"].as_str()), (StatusCode::UNAUTHORIZED, Some("two_step")));
    let right = step(recovery[0].clone(), r.cookies.clone()).await;
    assert_eq!(right.status, StatusCode::NO_CONTENT);
    assert_eq!(s.me(&right.cookies).await, "ada@example.com");
    assert_eq!(step(recovery[1].clone(), r.cookies).await.status, StatusCode::UNAUTHORIZED, "once");
}

#[tokio::test]
async fn you_connect_and_disconnect_a_service() {
    let s = site().await;
    let ada_here = s.account("ada@example.com").await;
    let bob_here = s.account("bob@example.com").await;
    let connect = |me: HashMap<String, String>, who: Value, back: HashMap<String, String>| {
        let s = &s;
        async move {
            let mut away = s.send(Method::POST, "/v1/me/connections/oidc", &me, None).await;
            away.location = away.body["url"].as_str().unwrap().to_string();
            let code = s.fake.approve(&away.location, who);
            let mut cookies = back;
            cookies.extend(away.cookies.clone());
            s.come_back("oidc", &away, &code, &cookies).await.location
        }
    };
    let other = json!({ "sub": "5", "email": "ada@work.example.com" });
    // Not by whoever is signed in when the browser comes back.
    assert_eq!(connect(ada_here.clone(), other.clone(), bob_here.clone()).await, "/console/account?sso=cancelled");
    assert_eq!(connect(ada_here.clone(), other.clone(), ada_here.clone()).await, "/console/account");
    assert_eq!(connect(bob_here.clone(), other.clone(), bob_here.clone()).await, "/console/account?sso=taken");
    assert_eq!(s.me(&s.sign_in("oidc", other.clone()).await.cookies).await, "ada@example.com");
    let v = s.send(Method::GET, "/v1/me/connections", &ada_here, None).await.body;
    assert_eq!((v[1]["connected"]["label"].as_str(), &v[0]["connected"]), (Some("ada@work.example.com"), &Value::Null));

    assert_eq!(s.send(Method::DELETE, "/v1/me/connections/oidc", &ada_here, None).await.status, StatusCode::NO_CONTENT);
    assert_eq!(s.sign_in("oidc", other.clone()).await.location, "/login?sso=no-account");

    // The only way in stays; a password link ends the others.
    let link = s.invite("cleo@example.com").await;
    let cleo = s.sign_in("oidc", ada("3", "cleo@example.com")).await.cookies;
    assert_eq!(s.send(Method::DELETE, "/v1/me/connections/oidc", &cleo, None).await.status, StatusCode::CONFLICT);
    assert_eq!(s.send(Method::POST, "/v1/me/two-step", &cleo, Some(json!({}))).await.status, StatusCode::OK, "without a password");
    s.send(Method::POST, &format!("/v1/invites/{link}"), &HashMap::new(), Some(json!({ "password": PW }))).await;
    assert_eq!(s.me(&cleo).await, Value::Null);
    let elsewhere = json!({ "sub": "3", "email": "thief@example.com", "email_verified": true });
    assert_eq!(s.sign_in("oidc", elsewhere).await.location, "/login?sso=no-account");
}
