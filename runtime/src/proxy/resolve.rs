//! Which app a request is for. A future custom-domain table (deploys with
//! their own hostnames) would be checked here first.

use hyper::Request;

pub fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 64
        && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Which app does this request want?
/// 1. `x-app: <name>` header
/// 2. first label of Host when it has a subdomain: `hello.localhost:8080` -> `hello`
pub fn app_name<B>(req: &Request<B>) -> Option<&str> {
    if let Some(v) = req.headers().get("x-app").and_then(|v| v.to_str().ok()) {
        return Some(v.trim());
    }
    let host = req.headers().get(hyper::header::HOST)?.to_str().ok()?;
    let host = host.split(':').next()?;
    let (first, rest) = host.split_once('.')?;
    if rest.is_empty() || first.parse::<u8>().is_ok() {
        return None; // e.g. 127.0.0.1
    }
    Some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(app_name(&req(Some("hello.localhost:8080"), None)), Some("hello"));
        assert_eq!(app_name(&req(Some("busy.example.com"), None)), Some("busy"));
    }

    #[test]
    fn header_wins() {
        assert_eq!(app_name(&req(Some("hello.localhost"), Some(" busy "))), Some("busy"));
    }

    #[test]
    fn no_app() {
        assert_eq!(app_name(&req(Some("localhost:8080"), None)), None);
        assert_eq!(app_name(&req(Some("127.0.0.1:8080"), None)), None);
        assert_eq!(app_name(&req(None, None)), None);
    }

    #[test]
    fn names() {
        assert!(valid_name("hello-world_2"));
        assert!(!valid_name(""));
        assert!(!valid_name("../etc"));
        assert!(!valid_name(&"a".repeat(65)));
    }
}
