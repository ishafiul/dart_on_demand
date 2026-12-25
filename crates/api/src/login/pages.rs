//! The service's few HTML pages: sign in, set a password, the consent
//! screen. Plain server-rendered forms, no JavaScript.

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

use super::model::Authorize;
use crate::auth::scope::Scopes;

/// Escapes text for HTML.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Percent-encodes a URL query value.
pub fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

const STYLE: &str = r#"
*{box-sizing:border-box}
body{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;
  font:15px/1.5 -apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif;background:#f4f5f7;color:#1d2128}
main{width:100%;max-width:440px;margin:24px;background:#fff;border:1px solid #e2e4e9;border-radius:12px;padding:32px}
h1{font-size:20px;margin:0 0 8px}
p{margin:8px 0}
.muted{color:#69707d;font-size:13px}
label{display:block;font-weight:600;font-size:13px;margin:16px 0 6px}
input[type=email],input[type=password],input[name=code]{width:100%;padding:10px 12px;border:1px solid #cdd1d8;border-radius:8px;font:inherit}
input:focus{outline:2px solid #2f6fed;border-color:#2f6fed}
button{font:inherit;font-weight:600;padding:10px 16px;border-radius:8px;border:1px solid #cdd1d8;background:#fff;cursor:pointer}
button.primary{background:#2f6fed;border-color:#2f6fed;color:#fff}
.row{display:flex;gap:8px;margin-top:24px}
.row button{flex:1}
.error{background:#fdecec;color:#9b1c1c;border-radius:8px;padding:10px 12px;margin:12px 0}
.ok{background:#e8f5ec;color:#1b6b34;border-radius:8px;padding:10px 12px;margin:12px 0}
ul.scopes{list-style:none;padding:0;margin:12px 0;border:1px solid #e2e4e9;border-radius:8px}
ul.scopes li{padding:10px 12px;border-top:1px solid #e2e4e9}
ul.scopes li:first-child{border-top:0}
code{background:#f0f1f4;padding:1px 5px;border-radius:4px;font-size:13px}
.inline{display:inline}
.link{border:0;background:none;padding:0;color:#2f6fed;font-weight:400;cursor:pointer}
"#;

/// A page with headers that keep it out of frames and caches, and stop it
/// from leaking its URL (which holds the login request) to other sites.
pub fn page(status: StatusCode, title: &str, body: &str) -> Response {
    let html = format!(
        "<!doctype html><html lang=en><head><meta charset=utf-8>\
         <meta name=viewport content=\"width=device-width,initial-scale=1\">\
         <title>{}</title><style>{STYLE}</style></head><body><main>{body}</main></body></html>",
        esc(title)
    );
    let mut r = (status, html).into_response();
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    // form-action includes the loopback redirect after "Allow".
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; \
             form-action 'self' http://127.0.0.1:* http://localhost:* http://[::1]:*",
        ),
    );
    r
}

pub fn message(status: StatusCode, title: &str, text: &str) -> Response {
    page(status, title, &format!("<h1>{}</h1><p>{}</p>", esc(title), esc(text)))
}

fn notice(error: Option<&str>) -> String {
    error.map(|e| format!("<div class=error>{}</div>", esc(e))).unwrap_or_default()
}

pub fn login(error: Option<&str>, email: &str, next: &str) -> Response {
    let body = format!(
        "<h1>Sign in</h1><p class=muted>to the deploy service</p>{}\
         <form method=post action=/login>\
         <input type=hidden name=next value=\"{}\">\
         <label for=email>Email</label><input id=email type=email name=email value=\"{}\" required autofocus autocomplete=username>\
         <label for=password>Password</label><input id=password type=password name=password required autocomplete=current-password>\
         <label for=code>Code from your authenticator app</label>\
         <p class=muted>Only with two-step sign-in. A recovery code works too.</p><input id=code name=code autocomplete=one-time-code>\
         <div class=row><button class=primary type=submit>Sign in</button></div></form>\
         <p class=muted>No password yet? Use the link from your admin's invite.</p>",
        notice(error),
        esc(next),
        esc(email)
    );
    let status = if error.is_some() { StatusCode::UNAUTHORIZED } else { StatusCode::OK };
    page(status, "Sign in", &body)
}

pub fn setup(error: Option<&str>, code: &str, email: &str, tokens: u64) -> Response {
    let revoked = match tokens {
        0 => "",
        _ => " This also revokes the account's API tokens.",
    };
    let body = format!(
        "<h1>Set your password</h1><p class=muted>for <b>{}</b></p>{}\
         <form method=post action=/setup><input type=hidden name=code value=\"{}\">\
         <label for=password>Password</label><input id=password type=password name=password required minlength={min} autocomplete=new-password autofocus>\
         <label for=confirm>Again</label><input id=confirm type=password name=confirm required minlength={min} autocomplete=new-password>\
         <div class=row><button class=primary type=submit>Set password</button></div></form>\
         <p class=muted>At least {min} characters.{revoked}</p>",
        esc(email),
        notice(error),
        esc(code),
        min = crate::auth::password::MIN_LEN
    );
    page(if error.is_some() { StatusCode::BAD_REQUEST } else { StatusCode::OK }, "Set your password", &body)
}

pub fn consent(email: &str, r: &Authorize, scopes: &Scopes, csrf: &str) -> Response {
    let device = if r.device.trim().is_empty() { "this computer".to_string() } else { r.device.clone() };
    let items: String = scopes.iter().map(|s| format!("<li>{}</li>", esc(s.describe()))).collect();
    let hidden: String = [
        ("response_type", &r.response_type),
        ("client_id", &r.client_id),
        ("redirect_uri", &r.redirect_uri),
        ("state", &r.state),
        ("code_challenge", &r.code_challenge),
        ("code_challenge_method", &r.code_challenge_method),
        ("scope", &scopes.to_text()),
        ("device", &r.device),
        ("csrf", &csrf.to_string()),
    ]
    .iter()
    .map(|(k, v)| format!("<input type=hidden name={k} value=\"{}\">", esc(v)))
    .collect();
    let body = format!(
        "<h1>Allow dod to use your account?</h1>\
         <p><b>dod</b> on <b>{}</b> wants to sign in as <b>{}</b>. It will be able to:</p>\
         <ul class=scopes>{items}</ul>\
         <form method=post action=/oauth/authorize>{hidden}\
         <div class=row><button type=submit name=decision value=deny>Deny</button>\
         <button class=primary type=submit name=decision value=allow>Allow</button></div></form>\
         <p class=muted>Only allow this if you just ran <code>dod login</code>. \
         Not {}? <form class=inline method=post action=/logout><input type=hidden name=csrf value=\"{}\">\
         <button class=link type=submit>Sign out</button></form></p>",
        esc(&device),
        esc(email),
        esc(email),
        esc(csrf)
    );
    page(StatusCode::OK, "Allow dod?", &body)
}

pub fn home(email: Option<&str>, csrf: &str, ok: Option<&str>) -> Response {
    let body = match email {
        Some(e) => format!(
            "<h1>Signed in</h1>{}<p>as <b>{}</b>.</p>\
             <p>To use the command line, run <code>dod login</code> in a terminal.</p>\
             <form method=post action=/logout><input type=hidden name=csrf value=\"{}\">\
             <div class=row><button type=submit>Sign out</button></div></form>",
            ok.map(|m| format!("<div class=ok>{}</div>", esc(m))).unwrap_or_default(),
            esc(e),
            esc(csrf)
        ),
        None => "<h1>Deploy service</h1><p>Run <code>dod login</code> in a terminal to sign in.</p>\
                 <div class=row><a href=/login><button type=button class=primary>Sign in</button></a></div>"
            .into(),
    };
    page(StatusCode::OK, "Deploy service", &body)
}
