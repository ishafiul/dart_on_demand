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
//! - A browser that takes gzip gets the copy the node made of the file when it
//!   unpacked the bundle, if there is one. It has an `ETag` of its own.
//! - `Range` asks for a part of a file: video players need it, and downloads
//!   go on where they broke off.
//! - A single-page app (`spa = true`) answers a page the browser asks for
//!   (`Accept: text/html`) that no file has with `index.html`, so its own
//!   router shows it. Scripts, images and API calls still go to the app.
//! - `_redirects` rules come before all of that, for any method and also for
//!   paths of the app; `_headers` rules change the headers of files (and of a
//!   static site's 404), not of redirects or the app's own answers. Neither
//!   file is served. See `store::rules`.
//! - A static site (no build) has no app to go to: [`missing`] answers 404,
//!   with its `404.html` if it has one.

use std::collections::HashSet;

use hyper::header::{
    HeaderName, HeaderValue, ACCEPT, ACCEPT_ENCODING, ACCEPT_RANGES, ALLOW, CACHE_CONTROL, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE,
    CONTENT_TYPE, ETAG, HOST, IF_NONE_MATCH, IF_RANGE, LOCATION, RANGE, VARY,
};
use hyper::{HeaderMap, Method, Request, Response, StatusCode};
use percent_encoding::percent_decode_str;
use tokio::io::AsyncSeekExt;

use super::body::{text, Own};
use super::reqlog::ReqLog;
use crate::catalog::{Files, Site};
use crate::node::Node;
use store::rules::{HeaderOp, Move, Rules};
use crate::telemetry::log::{log, Event};

/// The path of the file a URL path names, inside the folder: `index.html`
/// for a folder. None for a path no file can have.
fn file_for(path: &str) -> Option<String> {
    let decoded = percent_decode_str(path).decode_utf8().ok()?;
    let rel = decoded.trim_start_matches('/');
    let file = if rel.is_empty() || rel.ends_with('/') { format!("{rel}index.html") } else { rel.to_string() };
    (store::assets::valid_path(&file) && !store::rules::is_rules_file(&file)).then_some(file)
}

/// Whether a browser asks for a page (`Accept: text/html`), not a script,
/// an image or an API call: what a single-page app answers with its
/// `index.html`.
fn wants_page<B>(req: &Request<B>) -> bool {
    req.headers().get(ACCEPT).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("text/html"))
}

/// The folder of static files `id` on local disk, downloading them first if
/// needed.
async fn folder(node: &Node, app: &str, id: &str) -> Option<Files> {
    let catalog = &node.apps.catalog;
    if let Some(files) = catalog.assets_ready(id) {
        return Some(files);
    }
    let (c, i) = (catalog.clone(), id.to_string());
    match tokio::task::spawn_blocking(move || c.fetch_assets(&i)).await {
        Ok(Ok(files)) => Some(files),
        Ok(Err(e)) => {
            log(Event::Warn, app, format!("{e}; the app answers instead"));
            None
        }
        Err(_) => None,
    }
}

/// Changes the headers of the answer to `req` as the `_headers` rules say: a
/// rule's header takes the place of the node's own, and joins one that an
/// earlier rule set.
fn apply_headers<B>(rules: &Rules, req: &Request<B>, resp: &mut Response<Own>) {
    let host = req.uri().host().or_else(|| req.headers().get(HOST).and_then(|v| v.to_str().ok())).unwrap_or_default();
    // "Keep this for a year" is about the file, not about its absence.
    let missing = matches!(resp.status(), StatusCode::NOT_FOUND | StatusCode::RANGE_NOT_SATISFIABLE);
    let headers: &mut HeaderMap = resp.headers_mut();
    let mut ours: HashSet<HeaderName> = HashSet::new();
    for op in rules.headers(host, req.uri().path()) {
        match op {
            HeaderOp::Remove(n) => {
                headers.remove(n.as_str());
                ours.retain(|o| o.as_str() != n);
            }
            HeaderOp::Set(n, v) => {
                let (Ok(n), Ok(v)) = (HeaderName::try_from(n), HeaderValue::try_from(v)) else { continue };
                if missing && n == CACHE_CONTROL {
                    continue;
                }
                if ours.insert(n.clone()) {
                    headers.insert(n, v);
                } else if n == hyper::header::SET_COOKIE {
                    headers.append(n, v); // can't be joined
                } else {
                    let all = [headers[&n].as_bytes(), b", ", v.as_bytes()].concat();
                    if let Ok(v) = HeaderValue::from_bytes(&all) {
                        headers.insert(n, v);
                    }
                }
            }
        }
    }
}

/// The static file for this request, if the app has one at its path, or
/// where a redirect rule sends it. In a single-page app, a page no file has
/// gets `index.html`.
pub(super) async fn serve<B>(node: &Node, app: &str, site: &Site, req: &Request<B>, rl: &mut ReqLog) -> Option<Response<Own>> {
    let files = folder(node, app, &site.assets).await?;
    let reads = req.method() == Method::GET || req.method() == Method::HEAD;
    if files.rules.too_long(req.uri().path()) {
        rl.note = "path too long for the header and redirect rules".into();
        return Response::builder().status(StatusCode::URI_TOO_LONG).body(Own::empty()).ok();
    }
    let shown = match files.rules.redirect(req.uri().path(), req.uri().query()) {
        Some(Move::To { status, location }) => {
            rl.note = "static file: redirect rule".into();
            return Response::builder().status(status).header(LOCATION, location).body(Own::empty()).ok();
        }
        Some(Move::Show(path)) if reads => Some(path),
        _ => None,
    };
    if !reads {
        return None;
    }
    let path = shown.as_deref().unwrap_or(req.uri().path());
    let dir = &files.dir;
    let found = match file_for(path) {
        Some(file) => match tokio::fs::metadata(dir.join(&file)).await {
            Ok(meta) if meta.is_dir() => {
                // `/docs` with a `docs/index.html`: on to `/docs/`.
                if tokio::fs::metadata(dir.join(&file).join("index.html")).await.is_ok_and(|m| m.is_file()) {
                    let mut to = format!("{path}/");
                    if let Some(q) = req.uri().query() {
                        to = format!("{to}?{q}");
                    }
                    rl.note = "static file: folder".into();
                    return Response::builder()
                        .status(StatusCode::PERMANENT_REDIRECT)
                        .header(LOCATION, to)
                        .body(Own::empty())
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
    send(app, &site.assets, &files, &file, StatusCode::OK, req, rl, note).await
}

/// A static site's answer to a request no file has: 404, with its
/// `404.html` when it has one, and 405 to a method other than GET and HEAD.
pub(super) async fn missing<B>(node: &Node, app: &str, site: &Site, req: &Request<B>, rl: &mut ReqLog) -> Response<Own> {
    if req.method() != Method::GET && req.method() != Method::HEAD {
        rl.note = "static site: method not allowed".into();
        let mut resp = text(StatusCode::METHOD_NOT_ALLOWED, "a static site answers GET and HEAD only\n");
        resp.headers_mut().insert(ALLOW, HeaderValue::from_static("GET, HEAD"));
        return resp;
    }
    let files = folder(node, app, &site.assets).await;
    if let Some(files) = &files {
        if tokio::fs::metadata(files.dir.join("404.html")).await.is_ok_and(|m| m.is_file()) {
            if let Some(resp) = send(app, &site.assets, files, "404.html", StatusCode::NOT_FOUND, req, rl, "static site: not found").await {
                return resp;
            }
        }
    }
    rl.note = "static site: not found".into();
    let mut resp = text(StatusCode::NOT_FOUND, "not found\n");
    if let Some(files) = &files {
        apply_headers(&files.rules, req, &mut resp);
    }
    resp
}

/// Whether `Accept-Encoding` takes gzip.
fn takes_gzip(h: &HeaderMap) -> bool {
    let mut any = false;
    for item in h.get_all(ACCEPT_ENCODING).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')) {
        let (name, params) = item.split_once(';').unwrap_or((item, ""));
        let (_, q) = params.split_once('=').unwrap_or(("", "1"));
        let wanted = q.trim().parse::<f32>().is_ok_and(|q| q > 0.0);
        match name.trim() {
            n if n.eq_ignore_ascii_case("gzip") => return wanted,
            "*" => any = wanted,
            _ => {}
        }
    }
    any
}

/// The part of a file a request asks for.
#[derive(Debug, PartialEq, Eq)]
enum Part {
    /// All of it: no `Range`, or one we don't follow (several parts, another
    /// unit, nonsense), which a server may answer with the whole file.
    All,
    /// From this byte, this many.
    Some(u64, u64),
    /// Nothing of the file is in it.
    Outside,
}

/// `Range: bytes=0-499`, `bytes=500-` or `bytes=-500`, for a file of `len`
/// bytes.
fn part(range: &str, len: u64) -> Part {
    let number = |s: &str| s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse::<u64>().ok()).flatten();
    let Some((unit, set)) = range.split_once('=') else { return Part::All };
    let Some((from, to)) = set.trim().split_once('-').filter(|_| unit.trim().eq_ignore_ascii_case("bytes")) else { return Part::All };
    let (from, to) = match (number(from), number(to)) {
        // The last so many bytes.
        (None, Some(n)) if from.is_empty() => (len.saturating_sub(n), len),
        (Some(a), None) if to.is_empty() => (a, len),
        (Some(a), Some(b)) if a <= b => (a, b.saturating_add(1).min(len)),
        _ => return Part::All,
    };
    match from < to {
        true => Part::Some(from, to - from),
        false => Part::Outside,
    }
}

/// Opens a file, with its size. None: there is no such file.
async fn open(path: std::path::PathBuf) -> Option<(tokio::fs::File, u64)> {
    let open = move || {
        let f = std::fs::File::open(path).ok()?;
        let m = f.metadata().ok().filter(|m| m.is_file())?;
        Some((f, m.len()))
    };
    let (f, len) = tokio::task::spawn_blocking(open).await.ok()??;
    Some((tokio::fs::File::from_std(f), len))
}

/// Sends `file` from the static files `id`, with `status`.
#[allow(clippy::too_many_arguments)]
async fn send<B>(
    app: &str,
    id: &str,
    files: &Files,
    file: &str,
    status: StatusCode,
    req: &Request<B>,
    rl: &mut ReqLog,
    note: &str,
) -> Option<Response<Own>> {
    let header = |n| req.headers().get(n).and_then(|v| v.to_str().ok());
    // Only a file has parts, not the page that says there is none.
    let range = header(RANGE).filter(|_| status == StatusCode::OK && req.method() == Method::GET);
    let host = req.uri().host().or_else(|| header(HOST)).unwrap_or_default();
    // A rule for the encoding says the file is compressed already, or must
    // stay as it is.
    let as_is = files.rules.headers(host, req.uri().path()).iter().any(|op| match op {
        HeaderOp::Remove(n) | HeaderOp::Set(n, _) => n.eq_ignore_ascii_case("content-encoding"),
    });
    // Parts are of the file itself.
    let content_type = store::assets::content_type(file);
    let varies = !as_is && store::assets::compressible(content_type);
    let gzipped = match varies && range.is_none() && takes_gzip(req.headers()) {
        true => open(files.gzipped().join(file)).await,
        false => None,
    };
    let gzip = gzipped.is_some();
    let (mut body, len) = match gzipped {
        Some(f) => f,
        None => open(files.dir.join(file)).await?,
    };
    let etag = format!("\"{}{}\"", &id[..20], if gzip { "-gz" } else { "" });
    let fresh = status == StatusCode::OK
        && header(IF_NONE_MATCH).is_some_and(|v| v.split(',').any(|t| t.trim().trim_start_matches("W/") == etag || t.trim() == "*"));
    let ruled = |mut resp| {
        apply_headers(&files.rules, req, &mut resp);
        // After the rules: a cache must keep both kinds apart, whatever they set.
        if varies {
            resp.headers_mut().append(VARY, HeaderValue::from_static("accept-encoding"));
        }
        resp
    };
    let builder = Response::builder()
        .header(ETAG, &etag)
        .header(CACHE_CONTROL, "public, max-age=0, must-revalidate")
        .header("x-content-type-options", "nosniff");
    if fresh {
        rl.note = format!("{note}: not modified");
        return builder.status(StatusCode::NOT_MODIFIED).body(Own::empty()).ok().map(ruled);
    }
    // With `If-Range`, a part only of the same version of the file.
    let part = match range.filter(|_| header(IF_RANGE).is_none_or(|v| v.trim() == etag)) {
        Some(r) => part(r, len),
        None => Part::All,
    };
    rl.note = note.into();
    let (builder, from, len) = match part {
        Part::All => (builder.status(status), 0, len),
        Part::Some(from, n) => {
            let builder = builder.status(StatusCode::PARTIAL_CONTENT).header(CONTENT_RANGE, format!("bytes {from}-{}/{len}", from + n - 1));
            (builder, from, n)
        }
        Part::Outside => {
            rl.note = format!("{note}: range outside the file");
            let builder = builder.status(StatusCode::RANGE_NOT_SATISFIABLE).header(CONTENT_RANGE, format!("bytes */{len}"));
            return builder.body(Own::empty()).ok().map(ruled);
        }
    };
    let builder = builder.header(CONTENT_TYPE, HeaderValue::from_static(content_type)).header(CONTENT_LENGTH, len);
    let builder = match gzip {
        true => builder.header(CONTENT_ENCODING, "gzip"),
        false => builder.header(ACCEPT_RANGES, "bytes"),
    };
    if req.method() == Method::HEAD {
        return builder.body(Own::empty()).ok().map(ruled);
    }
    let read = async {
        if from > 0 {
            body.seek(std::io::SeekFrom::Start(from)).await?;
        }
        Own::file(body, len).await
    };
    match read.await {
        Ok(body) => builder.body(body).ok().map(ruled),
        Err(e) => {
            log(Event::Warn, app, format!("static file {file}: {e}"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_map_to_files_in_the_folder() {
        assert_eq!(file_for("/").as_deref(), Some("index.html"));
        assert_eq!(file_for("/docs/").as_deref(), Some("docs/index.html"));
        assert_eq!(file_for("/favicon.ico").as_deref(), Some("favicon.ico"));
        assert_eq!(file_for("/my%20file.txt").as_deref(), Some("my file.txt"));
        assert_eq!(file_for("/docs").as_deref(), Some("docs"));
        assert_eq!((file_for("/_headers"), file_for("/%5fredirects")), (None, None));
        assert_eq!(file_for("/docs/_headers").as_deref(), Some("docs/_headers"));
        // Leading slashes only lead into the folder.
        assert_eq!(file_for("//etc/passwd").as_deref(), Some("etc/passwd"));
        for escape in ["/../etc/passwd", "/a/%2e%2e/b", "/%2e%2e/x", "/a//b", "/a%5cb", "/a%00b", "/%ff"] {
            assert_eq!(file_for(escape), None, "{escape}");
        }
    }

    #[test]
    fn ranges() {
        for (range, want) in [
            ("bytes=0-1", Part::Some(0, 2)),
            ("bytes=90-", Part::Some(90, 10)),
            ("Bytes=90-500", Part::Some(90, 10)),
            ("bytes=-10", Part::Some(90, 10)),
            ("bytes=-500", Part::Some(0, 100)),
            ("bytes=100-", Part::Outside),
            ("bytes=-0", Part::Outside),
            ("bytes=5-4", Part::All),
            ("bytes=0-1,5-6", Part::All),
            ("bytes=-", Part::All),
            ("bytes=+1-2", Part::All),
            ("bytes=a-b", Part::All),
            ("bytes=99999999999999999999-", Part::All),
            ("bytes=0-18446744073709551615", Part::Some(0, 100)),
            ("lines=0-1", Part::All),
            ("bytes", Part::All),
        ] {
            assert_eq!(part(range, 100), want, "{range}");
        }
        assert_eq!((part("bytes=0-", 0), part("bytes=-5", 0)), (Part::Outside, Part::Outside));
    }

    #[test]
    fn accepted_encodings() {
        let takes = |v: &str| takes_gzip(&HeaderMap::from_iter([(ACCEPT_ENCODING, HeaderValue::from_str(v).unwrap())]));
        for yes in ["gzip", "br, GZIP;q=0.5", "gzip, deflate, br, zstd", "*", "br, *;q=0.1"] {
            assert!(takes(yes), "{yes}");
        }
        for no in ["", "br", "identity", "gzip;q=0", "gzip; q=0.0, *", "*;q=0", "gzip;q=x"] {
            assert!(!takes(no), "{no}");
        }
        assert!(!takes_gzip(&HeaderMap::new()));
    }
}
