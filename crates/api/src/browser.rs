//! What browsers are told about the service's pages: headers that keep them
//! out of other sites' frames and say which scripts may run, and a check
//! that a plain form was sent from the service's own page.

use std::path::Path;
use std::sync::Arc;

use axum::extract::Request;
use axum::http::{header, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::prelude::{Engine, BASE64_STANDARD};
use sha2::{Digest, Sha256};

use crate::login::pages;

/// The API docs' script: one exact version, which the browser checks
/// against its hash. The page is on the console's origin, so whatever runs
/// there could act as whoever is signed in. To update it: the new version's
/// `dist/browser/standalone.js`, and `openssl dgst -sha384 -binary | base64`.
const DOCS_SCRIPT: &str = "https://cdn.jsdelivr.net/npm/@scalar/api-reference@1.89.0/dist/browser/standalone.js";
const DOCS_SCRIPT_HASH: &str = "sha384-xe2T/vWpnA8/GyHv6E94/qAF/Ajwj9UzVI2Q5fRon0voFzu5RRIIc+3+XDsFp5zB";

/// `/docs`: `$title` and `$spec` are filled in by utoipa-scalar.
pub fn docs_html() -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<title>$title</title>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
</head>
<body>
<script id="api-reference" type="application/json" data-configuration='{{"withDefaultFonts":false,"telemetry":false,"showDeveloperTools":"never","agent":{{"disabled":true}},"mcp":{{"disabled":true}}}}'>$spec</script>
<script src="{DOCS_SCRIPT}" integrity="{DOCS_SCRIPT_HASH}" crossorigin="anonymous"></script>
</body>
</html>
"#
    )
}

/// The headers for every page and answer that doesn't set its own.
#[derive(Clone)]
pub struct Headers {
    console: HeaderValue,
    docs: HeaderValue,
}

/// Where the console's forms go: GitHub takes what this server's App is to be
/// like only as one.
const FORMS: &str = "'self' https://github.com";

fn policy(scripts: &str, forms: &str) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "default-src 'none'; script-src {scripts}; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
         font-src 'self' data:; connect-src 'self'; manifest-src 'self'; form-action {forms}; base-uri 'none'; \
         frame-ancestors 'none'"
    ))
    .expect("a policy is plain ASCII")
}

/// `'sha256-...'` for each script written into `html` itself: the only
/// inline scripts that may run.
fn inline_scripts(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find("<script") {
        rest = &rest[at..];
        let Some(open) = rest.find('>') else { break };
        let Some(close) = rest.find("</script>") else { break };
        if close > open + 1 {
            out.push(format!("'sha256-{}'", BASE64_STANDARD.encode(Sha256::digest(&rest.as_bytes()[open + 1..close]))));
        }
        rest = &rest[close + "</script>".len()..];
    }
    out
}

impl Headers {
    /// `shell`: the console's page, if it's served.
    pub fn new(shell: Option<&Path>) -> Arc<Headers> {
        let html = shell.and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let mut scripts = vec!["'self'".to_string()];
        scripts.extend(inline_scripts(&html));
        Arc::new(Headers { console: policy(&scripts.join(" "), FORMS), docs: policy(DOCS_SCRIPT, "'self'") })
    }

    pub async fn add(self: Arc<Headers>, req: Request, next: Next) -> Response {
        let docs = req.uri().path() == "/docs";
        let mut r = next.run(req).await;
        let h = r.headers_mut();
        let mut or_insert = |name: HeaderName, v: HeaderValue| {
            h.entry(name).or_insert(v);
        };
        or_insert(header::CONTENT_SECURITY_POLICY, if docs { self.docs.clone() } else { self.console.clone() });
        or_insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
        or_insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
        // Some addresses hold a one-time code (/setup?code=...).
        or_insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
        r
    }
}

/// For the plain form pages: refuses a form another site sent, such as an
/// app on a sibling domain signing the visitor in to an account of its own.
/// Every current browser says where a request comes from; other clients
/// don't, and have no visitor to trick.
pub async fn own_forms(req: Request, next: Next) -> Response {
    let from = req.headers().get("sec-fetch-site").and_then(|v| v.to_str().ok());
    if req.method() == Method::POST && from.is_some_and(|s| s != "same-origin" && s != "none") {
        return pages::message(StatusCode::FORBIDDEN, "Not allowed", "That form came from another site.").into_response();
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_only_the_pages_own_inline_scripts() {
        let html = r#"<script src="/a.js"></script><script>1</script><p>x</p><script async data-x="">let a = "<b>"</script>"#;
        let want = |s: &str| format!("'sha256-{}'", BASE64_STANDARD.encode(Sha256::digest(s)));
        assert_eq!(inline_scripts(html), [want("1"), want(r#"let a = "<b>""#)]);
        assert!(inline_scripts("<script>never closed").is_empty());
    }
}
