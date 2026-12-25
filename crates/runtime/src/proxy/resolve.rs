//! Which app a request is for.

use hyper::Request;

pub use crate::catalog::valid_name;

/// The host a request names, in lower case and without its port.
pub fn host_of<B>(req: &Request<B>) -> Option<String> {
    let host = req.headers().get(hyper::header::HOST)?.to_str().ok()?;
    Some(host.split(':').next()?.trim_end_matches('.').to_ascii_lowercase())
}

/// Which app does this request want?
/// 1. `x-app: <name>` header, where `by_header` says it counts: only on a
///    node for local use ([`crate::node::Node::is_local`]). On a server,
///    anyone could send it to reach one app at another's address, past what
///    a proxy in front allows for that address.
/// 2. the app whose own domain the Host is (`by_domain`): `www.example.com`.
/// 3. first label of Host when it has a subdomain: `hello.localhost:8080` -> `hello`
pub fn app_name<B>(
    req: &Request<B>,
    by_header: impl FnOnce() -> bool,
    by_domain: impl FnOnce(&str) -> Option<String>,
) -> Option<String> {
    if let Some(v) = req.headers().get("x-app").and_then(|v| v.to_str().ok()) {
        if by_header() {
            return Some(v.trim().to_string());
        }
    }
    if let Some(app) = host_of(req).and_then(|h| by_domain(&h)) {
        return Some(app);
    }
    let host = req.headers().get(hyper::header::HOST)?.to_str().ok()?;
    let host = host.split(':').next()?;
    let (first, rest) = host.split_once('.')?;
    if rest.is_empty() || first.parse::<u8>().is_ok() {
        return None; // e.g. 127.0.0.1
    }
    Some(first.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn an_apps_own_domain_comes_first() {
        let own = |h: &str| (h == "www.example.com").then(|| "shop".to_string());
        assert_eq!(app_name(&req(Some("WWW.Example.com.:8080"), None), || false, own).as_deref(), Some("shop"));
        assert_eq!(app_name(&req(Some("hello.example.com"), None), || false, own).as_deref(), Some("hello"));
        assert_eq!(app_name(&req(Some("www.example.com"), Some("busy")), || true, own).as_deref(), Some("busy"));
    }

    fn req(host: Option<&str>, x_app: Option<&str>) -> Request<()> {
        let mut b = Request::builder().uri("/");
        if let Some(h) = host {
            b = b.header("host", h);
        }
        if let Some(a) = x_app {
            b = b.header("x-app", a);
        }
        b.body(()).unwrap()
    }

    #[test]
    fn host_subdomain() {
        assert_eq!(app_name(&req(Some("hello.localhost:8080"), None), || true, none).as_deref(), Some("hello"));
        assert_eq!(app_name(&req(Some("busy.example.com"), None), || true, none).as_deref(), Some("busy"));
    }

    #[test]
    fn header_wins_on_a_local_node() {
        assert_eq!(app_name(&req(Some("hello.localhost"), Some(" busy ")), || true, none).as_deref(), Some("busy"));
        assert_eq!(app_name(&req(Some("hello.example.com"), Some("busy")), || false, none).as_deref(), Some("hello"));
        assert_eq!(app_name(&req(Some("203.0.113.7"), Some("busy")), || false, none), None);
    }

    #[test]
    fn no_app() {
        assert_eq!(app_name(&req(Some("localhost:8080"), None), || true, none), None);
        assert_eq!(app_name(&req(Some("127.0.0.1:8080"), None), || true, none), None);
        assert_eq!(app_name(&req(None, None), || true, none), None);
    }

    #[test]
    fn names() {
        assert!(valid_name("hello-world_2"));
        assert!(!valid_name(""));
        assert!(!valid_name("../etc"));
        assert!(!valid_name(&"a".repeat(65)));
    }
}
