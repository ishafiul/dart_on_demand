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

use bytes::Bytes;
use http_body_util::Full;
use hyper::header::{HeaderValue, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, ETAG, IF_NONE_MATCH, LOCATION};
use hyper::{Method, Request, Response, StatusCode};
use percent_encoding::percent_decode_str;

use super::reqlog::ReqLog;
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

/// The static file for this request, if the app has one at its path.
pub(super) async fn serve<B>(node: &Node, app: &str, req: &Request<B>, rl: &mut ReqLog) -> Option<Response<Full<Bytes>>> {
    let head = req.method() == Method::HEAD;
    if !head && req.method() != Method::GET {
        return None;
    }
    let catalog = &node.apps.catalog;
    let id = catalog.assets(app)?;
    let file = file_for(req.uri().path())?;
    let dir = match catalog.assets_ready(&id) {
        Some(dir) => dir,
        None => {
            let (c, i) = (catalog.clone(), id.clone());
            match tokio::task::spawn_blocking(move || c.fetch_assets(&i)).await {
                Ok(Ok(dir)) => dir,
                Ok(Err(e)) => {
                    log(Event::Warn, app, format!("{e}; the app answers instead"));
                    return None;
                }
                Err(_) => return None,
            }
        }
    };

    let path = dir.join(&file);
    let meta = tokio::fs::metadata(&path).await.ok()?;
    if meta.is_dir() {
        // `/docs` with a `docs/index.html`: on to `/docs/`.
        if !tokio::fs::metadata(path.join("index.html")).await.is_ok_and(|m| m.is_file()) {
            return None;
        }
        let mut to = format!("{}/", req.uri().path());
        if let Some(q) = req.uri().query() {
            to = format!("{to}?{q}");
        }
        rl.note = "static file: folder".into();
        let resp = Response::builder()
            .status(StatusCode::PERMANENT_REDIRECT)
            .header(LOCATION, to)
            .body(Full::new(Bytes::new()))
            .ok()?;
        return Some(resp);
    }

    let etag = format!("\"{}\"", &id[..20]);
    let fresh = req
        .headers()
        .get(IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|t| t.trim().trim_start_matches("W/") == etag || t.trim() == "*"));
    let builder = Response::builder()
        .header(ETAG, &etag)
        .header(CACHE_CONTROL, "public, max-age=0, must-revalidate")
        .header("x-content-type-options", "nosniff");
    if fresh {
        rl.note = "static file: not modified".into();
        return builder.status(StatusCode::NOT_MODIFIED).body(Full::new(Bytes::new())).ok();
    }
    let builder = builder
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, HeaderValue::from_static(store::assets::content_type(&file)))
        .header(CONTENT_LENGTH, meta.len());
    rl.note = "static file".into();
    if head {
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
