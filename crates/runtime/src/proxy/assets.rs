//! An app's static files (`assets = "public"` in its settings), served by
//! the node without waking the app: a GET or HEAD whose path names one of
//! the files gets it from the local cache. Anything else goes to the app as
//! usual, so the app answers its own routes and the paths no file has.
//!
//! - `/` and `/docs/` serve `index.html` in that folder.
//! - `/docs`, when `docs/` has an `index.html`, redirects to `/docs/`, so
//!   relative links in that page work.
//! - Every response has an `ETag` (the bundle's id): a browser that has the
//!   file gets a quick 304.
//! - A single-page app (`spa = true`) answers a page the browser asks for
//!   (`Accept: text/html`) that no file has with `index.html`, so its own
//!   router shows it. Scripts, images and API calls still go to the app.
//! - A static site (no build) has no app to go to: [`missing`] answers 404,
//!   with its `404.html` if it has one.

use std::path::{Path, PathBuf};

use bytes::Bytes;
use http_body_util::Full;
use hyper::header::{HeaderValue, ACCEPT, ALLOW, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, ETAG, IF_NONE_MATCH, LOCATION};
use hyper::{Method, Request, Response, StatusCode};
use percent_encoding::percent_decode_str;

use super::body::text;
use super::reqlog::ReqLog;
use crate::catalog::Site;
use crate::node::Node;
use crate::telemetry::log::{log, Event};

/// The path of the file a URL path names, inside the folder: `index.html`
/// for a folder. None for a path no file can have.
fn file_for(path: &str) -> Option<String> {
    let decoded = percent_decode_str(path).decode_utf8().ok()?;
    let rel = decoded.trim_start_matches('/');
    let file = if rel.is_empty() || rel.ends_with('/') { format!("{rel}index.html") } else { rel.to_string() };
    store::assets::valid_path(&file).then_some(file)
}

/// Whether a browser asks for a page (`Accept: text/html`), not a script,
/// an image or an API call: what a single-page app answers with its
/// `index.html`.
fn wants_page<B>(req: &Request<B>) -> bool {
    req.headers().get(ACCEPT).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("text/html"))
}

/// The folder of static files `id` on local disk, downloading them first if
/// needed.
async fn folder(node: &Node, app: &str, id: &str) -> Option<PathBuf> {
    let catalog = &node.apps.catalog;
    if let Some(dir) = catalog.assets_ready(id) {
        return Some(dir);
    }
    let (c, i) = (catalog.clone(), id.to_string());
    match tokio::task::spawn_blocking(move || c.fetch_assets(&i)).await {
        Ok(Ok(dir)) => Some(dir),
        Ok(Err(e)) => {
            log(Event::Warn, app, format!("{e}; the app answers instead"));
            None
        }
        Err(_) => None,
    }
}

/// The static file for this request, if the app has one at its path. In a
/// single-page app, a page no file has gets `index.html`.
pub(super) async fn serve<B>(node: &Node, app: &str, site: &Site, req: &Request<B>, rl: &mut ReqLog) -> Option<Response<Full<Bytes>>> {
    let head = req.method() == Method::HEAD;
    if !head && req.method() != Method::GET {
        return None;
    }
    let dir = folder(node, app, &site.assets).await?;
    let found = match file_for(req.uri().path()) {
        Some(file) => match tokio::fs::metadata(dir.join(&file)).await {
            Ok(meta) if meta.is_dir() => {
                // `/docs` with a `docs/index.html`: on to `/docs/`.
                if tokio::fs::metadata(dir.join(&file).join("index.html")).await.is_ok_and(|m| m.is_file()) {
                    let mut to = format!("{}/", req.uri().path());
                    if let Some(q) = req.uri().query() {
                        to = format!("{to}?{q}");
                    }
                    rl.note = "static file: folder".into();
                    return Response::builder()
                        .status(StatusCode::PERMANENT_REDIRECT)
                        .header(LOCATION, to)
                        .body(Full::new(Bytes::new()))
                        .ok();
                }
                None
            }
            Ok(_) => Some(file),
            Err(_) => None,
        },
        None => None,
    };
    let (file, note) = match found {
        Some(file) => (file, "static file"),
        None if site.spa && wants_page(req) => ("index.html".to_string(), "static file: single-page app"),
        None => return None,
    };
    send(app, &site.assets, &dir, &file, StatusCode::OK, req, rl, note).await
}

/// A static site's answer to a request no file has: 404, with its
/// `404.html` when it has one, and 405 to a method other than GET and HEAD.
pub(super) async fn missing<B>(node: &Node, app: &str, site: &Site, req: &Request<B>, rl: &mut ReqLog) -> Response<Full<Bytes>> {
    if req.method() != Method::GET && req.method() != Method::HEAD {
        rl.note = "static site: method not allowed".into();
        let mut resp = text(StatusCode::METHOD_NOT_ALLOWED, "a static site answers GET and HEAD only\n");
        resp.headers_mut().insert(ALLOW, HeaderValue::from_static("GET, HEAD"));
        return resp;
    }
    if let Some(dir) = folder(node, app, &site.assets).await {
        if tokio::fs::metadata(dir.join("404.html")).await.is_ok_and(|m| m.is_file()) {
            if let Some(resp) = send(app, &site.assets, &dir, "404.html", StatusCode::NOT_FOUND, req, rl, "static site: not found").await {
                return resp;
            }
        }
    }
    rl.note = "static site: not found".into();
    text(StatusCode::NOT_FOUND, "not found\n")
}

/// Sends `file` from the folder of static files `id`, with `status`.
#[allow(clippy::too_many_arguments)]
async fn send<B>(
    app: &str,
    id: &str,
    dir: &Path,
    file: &str,
    status: StatusCode,
    req: &Request<B>,
    rl: &mut ReqLog,
    note: &str,
) -> Option<Response<Full<Bytes>>> {
    let path = dir.join(file);
    let meta = tokio::fs::metadata(&path).await.ok().filter(|m| m.is_file())?;
    let etag = format!("\"{}\"", &id[..20]);
    let fresh = status == StatusCode::OK
        && req
            .headers()
            .get(IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.split(',').any(|t| t.trim().trim_start_matches("W/") == etag || t.trim() == "*"));
    let builder = Response::builder()
        .header(ETAG, &etag)
        .header(CACHE_CONTROL, "public, max-age=0, must-revalidate")
        .header("x-content-type-options", "nosniff");
    if fresh {
        rl.note = format!("{note}: not modified");
        return builder.status(StatusCode::NOT_MODIFIED).body(Full::new(Bytes::new())).ok();
    }
    let builder = builder
        .status(status)
        .header(CONTENT_TYPE, HeaderValue::from_static(store::assets::content_type(file)))
        .header(CONTENT_LENGTH, meta.len());
    rl.note = note.into();
    if req.method() == Method::HEAD {
        return builder.body(Full::new(Bytes::new())).ok();
    }
    match tokio::fs::read(&path).await {
        Ok(bytes) => builder.body(Full::new(Bytes::from(bytes))).ok(),
        Err(e) => {
            log(Event::Warn, app, format!("static file {file}: {e}"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::file_for;

    #[test]
    fn paths_map_to_files_in_the_folder() {
        assert_eq!(file_for("/").as_deref(), Some("index.html"));
        assert_eq!(file_for("/docs/").as_deref(), Some("docs/index.html"));
        assert_eq!(file_for("/favicon.ico").as_deref(), Some("favicon.ico"));
        assert_eq!(file_for("/my%20file.txt").as_deref(), Some("my file.txt"));
        assert_eq!(file_for("/docs").as_deref(), Some("docs"));
        // Leading slashes only lead into the folder.
        assert_eq!(file_for("//etc/passwd").as_deref(), Some("etc/passwd"));
        for escape in ["/../etc/passwd", "/a/%2e%2e/b", "/%2e%2e/x", "/a//b", "/a%5cb", "/a%00b", "/%ff"] {
            assert_eq!(file_for(escape), None, "{escape}");
        }
    }
}
