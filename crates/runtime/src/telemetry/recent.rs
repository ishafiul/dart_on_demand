//! Live logs: the requests of apps someone is watching in the console, kept
//! until the node's next report sends them (see `node::report`). The deploy
//! service says which apps are watched; for the others nothing is kept, so a
//! request costs nothing here unless someone looks.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use store::settings::LogRules;

/// Kept per app between reports.
const KEEP: usize = 200;
/// Paths longer than this are cut (they can carry anything in a query).
const MAX_PATH: usize = 200;

/// One finished request: the request log's fields (like Cloudflare's
/// default HTTP request fields), plus headers in live logs only.
#[derive(Clone, Serialize)]
pub struct Request {
    /// Unique per request.
    pub id: String,
    pub app: String,
    /// Increases by one per live-log request on this node; the report sends
    /// the ones after the last it sent.
    #[serde(skip)]
    pub seq: u64,
    /// Unix time in milliseconds.
    pub at: u64,
    pub method: String,
    pub path: String,
    pub status: u16,
    /// Wall time, in microseconds.
    pub micros: u64,
    /// CPU time and memory after, when the request ran alone in its process.
    pub cpu_micros: Option<u64>,
    pub mem_bytes: Option<u64>,
    /// `cold start`, `no response within 30s`, ...
    pub note: String,
    /// The client's address (see `proxy::client`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_ip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_version: Option<String>,
    pub host: Option<String>,
    pub user_agent: Option<String>,
    pub referer: Option<String>,
    /// Two letters, from `cf-ipcountry` when Cloudflare is in front.
    pub country: Option<String>,
    pub request_bytes: Option<u64>,
    /// Response body bytes sent.
    pub response_bytes: u64,
    pub content_type: Option<String>,
    /// Headers as sent, secrets masked (see [`headers`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub request_headers: Vec<[String; 2]>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub response_headers: Vec<[String; 2]>,
}

impl Request {
    /// At most how big it is in a report: JSON may escape a character with a
    /// second one. (Other control characters can't be in these.)
    pub fn size(&self) -> usize {
        let texts = [&self.id, &self.app, &self.method, &self.path, &self.note];
        let maybe =
            [&self.client_ip, &self.http_version, &self.host, &self.user_agent, &self.referer, &self.country, &self.content_type];
        let headers = self.request_headers.iter().chain(&self.response_headers).map(|[k, v]| k.len() + v.len() + 8);
        let len = texts.iter().map(|t| t.len()).sum::<usize>() + maybe.iter().filter_map(|t| t.as_ref()).map(|t| t.len()).sum::<usize>();
        512 + 2 * (len + headers.sum::<usize>())
    }
}

/// Cuts `s` to at most `max` bytes, marked with `…`.
pub fn cut(s: &mut String, max: usize) {
    if s.len() > max {
        let mut at = max;
        while !s.is_char_boundary(at) {
            at -= 1;
        }
        s.truncate(at);
        s.push('…');
    }
}

/// Headers kept per request, and the longest value kept.
const MAX_HEADERS: usize = 64;
const MAX_VALUE: usize = 512;
const MAX_NAME: usize = 128;

/// Header names whose values are never sent: credentials and sessions.
fn secret(name: &str) -> bool {
    matches!(name, "authorization" | "proxy-authorization" | "cookie" | "set-cookie")
        || ["token", "secret", "password", "api-key", "apikey", "session", "signature"].iter().any(|w| name.contains(w))
}

/// Query parameters whose values are never logged: whoever reads them could
/// use them (reset links, login codes, signed URLs).
fn secret_param(name: &str, more: &[String]) -> bool {
    let name = percent_encoding::percent_decode_str(name).decode_utf8_lossy().to_ascii_lowercase();
    if more.iter().any(|m| m.eq_ignore_ascii_case(&name)) {
        return true;
    }
    let name = name.split(['[', ']']).rfind(|p| !p.is_empty()).unwrap_or_default().replace(['-', '.'], "_");
    matches!(name.as_str(), "code" | "key" | "sig" | "auth" | "pass" | "pwd" | "otp" | "pin" | "sid" | "jwt" | "ticket" | "nonce" | "state")
        || ["token", "secret", "passw", "api_key", "apikey", "access_key", "session", "signature", "credential", "invite", "authorization"]
            .iter()
            .any(|w| name.contains(w))
}

/// A path or address with the values of secret query parameters hidden.
pub fn mask_query(url: &str) -> std::borrow::Cow<'_, str> {
    mask_params(url, &[])
}

/// A path or address as the app's settings want it logged.
pub fn mask<'a>(url: &'a str, rules: &LogRules) -> std::borrow::Cow<'a, str> {
    match rules.query {
        true => mask_params(url, &rules.hide),
        false => url.split(['?', '#']).next().unwrap_or_default().into(),
    }
}

/// Applies the app's rules to headers from [`headers`].
pub fn mask_headers(headers: &mut [[String; 2]], rules: &LogRules) {
    for [name, value] in headers.iter_mut().filter(|[n, _]| holds_address(n)) {
        // `link` and `refresh` hold more than an address: without queries,
        // they're left out whole.
        let whole = !rules.query && matches!(name.as_str(), "link" | "refresh") && value.contains('?');
        *value = if whole { "[hidden]".into() } else { mask(value, rules).into_owned() };
    }
}

fn holds_address(name: &str) -> bool {
    matches!(name, "referer" | "location" | "content-location" | "refresh" | "link") || name.ends_with("-url") || name.ends_with("-uri")
}

/// Hides the values of common secret parameters, and of `more`.
fn mask_params<'a>(url: &'a str, more: &[String]) -> std::borrow::Cow<'a, str> {
    let Some((path, query)) = url.split_once('?') else { return url.into() };
    let hide = |pair: &str| pair.split_once('=').is_some_and(|(k, v)| !v.is_empty() && secret_param(k, more));
    if !query.split(['&', ';', '#', '?']).any(hide) {
        return url.into();
    }
    let mut out = format!("{path}?");
    for pair in query.split_inclusive(['&', ';', '#', '?']) {
        let (body, end) = match pair.strip_suffix(['&', ';', '#', '?']) {
            Some(b) => (b, &pair[b.len()..]),
            None => (pair, ""),
        };
        match body.split_once('=') {
            Some((k, _)) if hide(body) => out.push_str(&format!("{k}=[hidden]")),
            _ => out.push_str(body),
        }
        out.push_str(end);
    }
    out.into()
}

/// Headers for the console: names lowercased, secret values masked (only
/// their length shows), long values cut.
pub fn headers(map: &hyper::HeaderMap) -> Vec<[String; 2]> {
    map.iter()
        .take(MAX_HEADERS)
        .map(|(k, v)| {
            let mut name = k.as_str().to_string();
            let value = if secret(&name) {
                format!("[hidden, {} characters]", v.len())
            } else {
                let mut s = String::from_utf8_lossy(v.as_bytes()).into_owned();
                if holds_address(&name) {
                    s = mask_query(&s).into_owned();
                }
                cut(&mut s, MAX_VALUE);
                s
            };
            cut(&mut name, MAX_NAME);
            [name, value]
        })
        .collect()
}

static SEQ: AtomicU64 = AtomicU64::new(0);

fn watching() -> &'static RwLock<HashSet<String>> {
    static W: OnceLock<RwLock<HashSet<String>>> = OnceLock::new();
    W.get_or_init(Default::default)
}

fn store() -> &'static Mutex<HashMap<String, VecDeque<Request>>> {
    static S: OnceLock<Mutex<HashMap<String, VecDeque<Request>>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// The apps someone watches now (from the deploy service). Others' kept
/// requests are dropped.
pub fn set_watched(apps: Vec<String>) {
    let apps: HashSet<String> = apps.into_iter().collect();
    store().lock().unwrap().retain(|a, _| apps.contains(a));
    *watching().write().unwrap() = apps;
}

/// Is someone watching `app`'s live logs?
pub fn watched(app: &str) -> bool {
    let w = watching().read().unwrap();
    !w.is_empty() && w.contains(app)
}

/// Is anyone watching any app?
pub fn any_watched() -> bool {
    !watching().read().unwrap().is_empty()
}

/// Unix time in milliseconds.
pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Keeps one request of `app` for live logs (`seq` is filled here).
pub fn record(app: &str, mut r: Request) {
    if !watched(app) {
        return;
    }
    r.seq = SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    cut(&mut r.path, MAX_PATH);
    let mut s = store().lock().unwrap();
    let q = s.entry(app.to_string()).or_default();
    if q.len() == KEEP {
        q.pop_front();
    }
    q.push_back(r);
}

/// Each app's requests after `seq` (oldest first, at most `KEEP` each). Over
/// `max_bytes` in all, only each app's newest that fit in its share.
pub fn since(seq: u64, max_bytes: usize) -> HashMap<String, Vec<Request>> {
    let s = store().lock().unwrap();
    let share = max_bytes / s.len().max(1);
    s.iter()
        .map(|(app, q)| {
            let mut left = share;
            let mut v: Vec<Request> = q
                .iter()
                .rev()
                .take_while(|r| r.seq > seq)
                .map_while(|r| {
                    left = left.checked_sub(r.size())?;
                    Some(r.clone())
                })
                .collect();
            v.reverse();
            (app.clone(), v)
        })
        .filter(|(_, v)| !v.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_apps_rules() {
        let mut rules = LogRules { hide: vec!["Email".into(), "user[phone]".into()], ..Default::default() };
        assert_eq!(mask("/a?email=x&q=1&user%5Bphone%5D=5&code=2", &rules), "/a?email=[hidden]&q=1&user%5Bphone%5D=[hidden]&code=[hidden]");
        let headers = || vec![["referer".to_string(), "https://x.com/a?email=x&q=1#b".to_string()], ["link".into(), "</a?q=1>; rel=next".into()], ["accept".into(), "a?b".into()]];
        let mut h = headers();
        mask_headers(&mut h, &rules);
        assert_eq!((h[0][1].as_str(), h[1][1].as_str()), ("https://x.com/a?email=[hidden]&q=1#b", "</a?q=1>; rel=next"));
        rules.query = false;
        assert_eq!(mask("/a?email=x&q=1", &rules), "/a");
        assert_eq!(mask("/a", &rules), "/a");
        let mut h = headers();
        mask_headers(&mut h, &rules);
        assert_eq!((h[0][1].as_str(), h[1][1].as_str(), h[2][1].as_str()), ("https://x.com/a", "[hidden]", "a?b"));
    }

    #[test]
    fn hides_secret_query_values() {
        for (url, want) in [
            ("/", "/"),
            ("/reset?token=abc&page=2", "/reset?token=[hidden]&page=2"),
            ("/cb?code=1&state=2", "/cb?code=[hidden]&state=[hidden]"),
            ("/a?X-Amz-Signature=ff&x=1", "/a?X-Amz-Signature=[hidden]&x=1"),
            ("/a?user%5Bpassw%6Frd%5D=x", "/a?user%5Bpassw%6Frd%5D=[hidden]"),
            ("/a?reset_token=a=b;c=d", "/a?reset_token=[hidden];c=d"),
            ("https://a.dev/x?q=1&api-key=k#access_token=z", "https://a.dev/x?q=1&api-key=[hidden]#access_token=[hidden]"),
            ("/a?u=/b?token=x", "/a?u=/b?token=[hidden]"),
            ("/search?q=token&country=no&token=", "/search?q=token&country=no&token="),
        ] {
            assert_eq!(mask_query(url), want);
        }
    }

    fn req(path: &str) -> Request {
        Request {
            id: String::new(),
            app: String::new(),
            seq: 0,
            at: 0,
            method: "GET".into(),
            path: path.into(),
            status: 200,
            micros: 1,
            cpu_micros: None,
            mem_bytes: None,
            note: String::new(),
            client_ip: None,
            http_version: None,
            host: None,
            user_agent: None,
            referer: None,
            country: None,
            request_bytes: None,
            response_bytes: 0,
            content_type: None,
            request_headers: Vec::new(),
            response_headers: Vec::new(),
        }
    }

    #[test]
    fn keeps_the_newest_and_sends_each_once() {
        record("off", req("/")); // nobody watches it: dropped
        set_watched(vec!["a".into(), "b".into()]);
        for i in 0..(KEEP + 5) {
            record("a", req(&format!("/{i}")));
        }
        record("b", req(&"x".repeat(300)));
        let all = since(0, usize::MAX);
        assert!(!all.contains_key("off"));
        let a = &all["a"];
        assert_eq!((a.len(), a[0].path.as_str()), (KEEP, "/5"), "the oldest fell off");
        assert!(all["b"][0].path.ends_with('…') && all["b"][0].path.len() < 210);
        let last = all.values().flatten().map(|r| r.seq).max().unwrap();
        assert!(since(last, usize::MAX).is_empty(), "nothing new after the last sent");
        set_watched(vec!["b".into()]);
        assert!(!since(0, usize::MAX).contains_key("a"), "a closed its page: its lines are dropped");
    }

    #[test]
    fn secrets_in_headers_are_masked() {
        let mut h = hyper::HeaderMap::new();
        h.insert("authorization", "Bearer dod_abc".parse().unwrap());
        h.insert("cookie", "dod_session=xyz".parse().unwrap());
        h.insert("x-api-key", "k".parse().unwrap());
        h.insert("x-csrf-token", "t".parse().unwrap());
        h.insert("user-agent", "curl/8".parse().unwrap());
        h.insert("x-long", "a".repeat(600).parse().unwrap());
        let got: HashMap<String, String> = headers(&h).into_iter().map(|[k, v]| (k, v)).collect();
        assert_eq!(got["authorization"], "[hidden, 14 characters]");
        assert!(got["cookie"].starts_with("[hidden") && got["x-api-key"].starts_with("[hidden") && got["x-csrf-token"].starts_with("[hidden"));
        assert_eq!(got["user-agent"], "curl/8");
        assert!(got["x-long"].ends_with('…') && got["x-long"].len() < 520);
    }
}
