//! First run: until the first account exists, the server makes a one-time
//! setup code, prints a link with it, and saves it in `setup-code` beside the
//! secrets key, where the installer reads it. Whoever opens the link creates
//! the first admin in the browser, with their own password, and is signed
//! in. The code keeps strangers who find the server first from taking it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Form, Json, Router};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::entity::user;
use crate::error::{ApiError, ApiResult, ErrorBody};
use crate::login::pages::{esc, page};
use crate::login::session::{self, Browser};
use crate::state::AppState;
use crate::users::UserService;

/// The file the code is kept in, in the same directory as the secrets key.
pub const CODE_FILE: &str = "setup-code";

/// The setup code, and the file it's saved in.
type Code = Option<(String, Option<PathBuf>)>;

#[derive(Clone)]
pub struct SetupService {
    users: UserService,
    /// The code and the file it's saved in, while there are no accounts.
    code: Arc<Mutex<Code>>,
    /// One setup at a time, so two people can't both become the first admin.
    gate: Arc<tokio::sync::Mutex<()>>,
    /// Why no admin may be made here.
    refused: Arc<Mutex<Option<String>>>,
}

fn random_code() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("the OS random number generator failed");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Compares in the same time wherever they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl SetupService {
    pub fn new(users: UserService) -> SetupService {
        SetupService { users, code: Default::default(), gate: Default::default(), refused: Default::default() }
    }

    /// No first admin from now on: `why` is the answer.
    pub fn refuse(&self, why: &str) {
        *self.refused.lock().unwrap() = Some(why.to_string());
    }

    /// At start. With no accounts yet: the setup code, the one an earlier
    /// start saved in `file` (so a link already printed keeps working) or a
    /// new one, saved there. With accounts: None, and a leftover file goes.
    pub async fn prepare(&self, file: Option<&Path>) -> ApiResult<Option<String>> {
        if self.users.count().await? > 0 {
            if let Some(f) = file {
                let _ = std::fs::remove_file(f);
            }
            *self.code.lock().unwrap() = None;
            return Ok(None);
        }
        let saved = file
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| s.len() >= 32 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        let code = match saved {
            Some(c) => c,
            None => {
                let c = random_code();
                if let Some(f) = file {
                    write_private(f, &c).map_err(|e| ApiError::Internal(format!("{}: {e}", f.display())))?;
                }
                c
            }
        };
        *self.code.lock().unwrap() = Some((code.clone(), file.map(Path::to_path_buf)));
        Ok(Some(code))
    }

    /// Whether the server still needs its first admin.
    pub async fn needed(&self) -> ApiResult<bool> {
        Ok(self.users.count().await? == 0)
    }

    /// Creates the first admin, if `code` is the setup code.
    pub async fn complete(&self, code: &str, email: &str, password: &str) -> ApiResult<user::Model> {
        let _one = self.gate.lock().await;
        let wanted = self.code.lock().unwrap().clone();
        let Some((wanted, file)) = wanted else {
            return Err(match self.needed().await? {
                false => ApiError::Conflict("this server is already set up: sign in instead".into()),
                true => ApiError::Unavailable("setup isn't ready: restart the deploy service, then use the link it prints".into()),
            });
        };
        if !same(code.trim(), &wanted) {
            return Err(ApiError::Forbidden(
                "that setup code isn't right: use the link the server printed (or the code in its setup-code file)".into(),
            ));
        }
        if let Some(why) = self.refused.lock().unwrap().clone() {
            return Err(ApiError::Conflict(why));
        }
        let u = self.users.first_admin(email, password).await?;
        *self.code.lock().unwrap() = None;
        if let Some(f) = file {
            let _ = std::fs::remove_file(f);
        }
        Ok(u)
    }
}

/// Writes `text` readable by this user only.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    std::io::Write::write_all(&mut o.open(path)?, format!("{text}\n").as_bytes())
}

/// `GET /v1/setup`.
#[derive(Serialize, ToSchema)]
pub struct SetupStatus {
    /// True until the first admin exists.
    pub needed: bool,
}

/// `POST /v1/setup`: the first admin.
#[derive(Deserialize, ToSchema)]
pub struct FirstAdmin {
    /// The setup code from the link the server printed.
    pub code: String,
    pub email: String,
    /// At least 10 characters.
    pub password: String,
}

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(setup_status, create_admin))
}

/// Whether the server still needs its first admin (no sign-in needed).
#[utoipa::path(get, path = "/setup", tag = "setup", responses((status = 200, description = "OK", body = SetupStatus)))]
async fn setup_status(State(s): State<AppState>) -> ApiResult<Json<SetupStatus>> {
    Ok(Json(SetupStatus { needed: s.setup.needed().await? }))
}

/// Create the first admin with the setup code, and sign in to the console.
/// Works once, while there are no accounts.
#[utoipa::path(post, path = "/setup", tag = "setup", request_body = FirstAdmin,
    responses((status = 204, description = "Created and signed in"), (status = 400, description = "Not an email address, or the password is too weak", body = ErrorBody),
        (status = 403, description = "Wrong setup code", body = ErrorBody), (status = 409, description = "Already set up", body = ErrorBody)))]
async fn create_admin(State(s): State<AppState>, b: Browser, Json(req): Json<FirstAdmin>) -> ApiResult<Response> {
    let u = s.setup.complete(&req.code, &req.email, &req.password).await?;
    signed_in(&s, u.id, &b, StatusCode::NO_CONTENT.into_response()).await
}

async fn signed_in(s: &AppState, user_id: i64, b: &Browser, mut r: Response) -> ApiResult<Response> {
    let (raw, _) = s.login.new_session(user_id, b).await?;
    r.headers_mut().append(header::SET_COOKIE, session::set(&raw, s.login.secure_cookies()));
    Ok(r)
}

/// The plain first-run page, for when the console isn't served.
pub fn web_router() -> Router<AppState> {
    Router::new().route("/welcome", get(welcome_page).post(welcome))
}

#[derive(Deserialize)]
struct CodeQuery {
    #[serde(default)]
    code: String,
}

#[derive(Deserialize)]
struct WelcomeForm {
    code: String,
    email: String,
    password: String,
    confirm: String,
}

fn welcome_form(error: Option<&str>, code: &str, email: &str) -> Response {
    let notice = error.map(|e| format!("<div class=error>{}</div>", esc(e))).unwrap_or_default();
    let code_field = if code.is_empty() {
        "<label for=code>Setup code</label><input id=code name=code required autocomplete=off>\
         <p class=muted>The server printed a link with it when it started.</p>"
            .to_string()
    } else {
        format!("<input type=hidden name=code value=\"{}\">", esc(code))
    };
    let body = format!(
        "<h1>Welcome</h1><p class=muted>Create the first admin account for this server.</p>{notice}\
         <form method=post action=/welcome>{code_field}\
         <label for=email>Email</label><input id=email type=email name=email value=\"{}\" required autofocus autocomplete=username>\
         <label for=password>Password</label><input id=password type=password name=password required minlength={min} autocomplete=new-password>\
         <label for=confirm>Again</label><input id=confirm type=password name=confirm required minlength={min} autocomplete=new-password>\
         <div class=row><button class=primary type=submit>Create admin and sign in</button></div></form>\
         <p class=muted>At least {min} characters.</p>",
        esc(email),
        min = crate::auth::password::MIN_LEN
    );
    page(if error.is_some() { StatusCode::BAD_REQUEST } else { StatusCode::OK }, "Welcome", &body)
}

async fn welcome_page(State(s): State<AppState>, Query(q): Query<CodeQuery>) -> Response {
    match s.setup.needed().await {
        Ok(true) => welcome_form(None, &q.code, ""),
        Ok(false) => Redirect::to("/login").into_response(),
        Err(e) => e.into_response(),
    }
}

async fn welcome(State(s): State<AppState>, b: Browser, Form(f): Form<WelcomeForm>) -> Response {
    if f.password != f.confirm {
        return welcome_form(Some("The two passwords differ."), &f.code, &f.email);
    }
    match s.setup.complete(&f.code, &f.email, &f.password).await {
        Ok(u) => match signed_in(&s, u.id, &b, Redirect::to("/").into_response()).await {
            Ok(r) => r,
            Err(e) => e.into_response(),
        },
        Err(ApiError::Conflict(_)) => Redirect::to("/login").into_response(),
        Err(ApiError::Forbidden(m)) => welcome_form(Some(&m), "", &f.email),
        Err(ApiError::BadRequest(m)) => welcome_form(Some(&m), &f.code, &f.email),
        Err(e) => e.into_response(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn compares_codes() {
        assert!(super::same("abc", "abc"));
        assert!(!super::same("abc", "abd") && !super::same("abc", "ab"));
    }
}
