//! `_headers` and `_redirects`: two files at the top of an app's static
//! files that say which headers its files get and which addresses move. The
//! node applies them without waking the app, and never serves them.
//!
//! The formats are the ones Cloudflare and Netlify read, so a site that has
//! the files keeps its rules. A line this can't follow is a mistake that
//! stops the deploy ([`check`]). A node leaves such a line out instead: a
//! site deployed before that check keeps running.
//!
//! In a pattern, `:name` matches one part of the path (or of the host), and
//! one `*` matches the rest. Both can be used in the header's value or the
//! new address, `*` as `:splat`. Paths match decoded, as files are found, so
//! `/%61dmin` can't get around a rule for `/admin`. What a pattern matched is
//! encoded again before it's used, so a request can't slip a line break or a
//! `?` into an answer.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};

pub const HEADERS: &str = "_headers";
pub const REDIRECTS: &str = "_redirects";

const MAX_HEADER_RULES: usize = 100;
const MAX_HEADER_LINE: usize = 2000;
const MAX_STATIC: usize = 2000;
const MAX_DYNAMIC: usize = 100;
const MAX_REDIRECT_LINE: usize = 1000;
const MAX_FILE: u64 = 1 << 20;

// The node applies rules outside the app's own limits, so what one request
// can cost is bounded here.
const MAX_HEADERS_PER_RULE: usize = 50;
/// `:name`s and `*` in one pattern.
const MAX_NAMES: usize = 10;
/// A path, decoded. No file has a longer one; see [`Rules::too_long`].
const MAX_PATH: usize = 4096;
/// A header's value or a new address, once filled in.
const MAX_FILLED: usize = 16 << 10;
/// Names and values of all the headers for one answer.
const MAX_HEADERS: usize = 32 << 10;

/// Headers the node must set itself for the answer to be read right.
const NOT_OURS: &[&str] = &["connection", "content-length", "keep-alive", "te", "trailer", "transfer-encoding", "upgrade"];

const KEEP: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~').remove(b'/').remove(b'@').remove(b',').remove(b'!');

/// Whether the file at `path` in a bundle holds rules, not something to serve.
pub fn is_rules_file(path: &str) -> bool {
    path.eq_ignore_ascii_case(HEADERS) || path.eq_ignore_ascii_case(REDIRECTS)
}

/// One bundle's rules.
#[derive(Debug, Default)]
pub struct Rules {
    headers: Vec<HeaderRule>,
    redirects: Vec<Redirect>,
    /// Redirects without `:name` or `*`, by path: their place in `redirects`.
    fixed: HashMap<String, usize>,
    /// The others' places, in order.
    dynamic: Vec<usize>,
}

#[derive(Debug)]
struct HeaderRule {
    host: Option<Pattern>,
    path: Pattern,
    remove: Vec<String>,
    set: Vec<(String, String)>,
}

#[derive(Debug)]
struct Redirect {
    from: Pattern,
    to: String,
    status: u16,
}

/// What a header rule does to an answer.
#[derive(Debug, PartialEq, Eq)]
pub enum HeaderOp {
    Remove(String),
    /// Replaces the node's own; joins one an earlier rule set.
    Set(String, String),
}

/// What a redirect rule makes of a request.
#[derive(Debug, PartialEq, Eq)]
pub enum Move {
    To { status: u16, location: String },
    /// Answer with what is at this path; the address stays.
    Show(String),
}

type Captures = HashMap<String, String>;

#[derive(Debug)]
struct Pattern {
    parts: Vec<Part>,
    /// The pattern, decoded, when it has no `:name` or `*`.
    text: Option<String>,
}

#[derive(Debug)]
enum Part {
    Text(String),
    /// One or more bytes, none of them these.
    Name(String, &'static [u8]),
    /// Anything, or nothing: `:splat`.
    Star,
}

/// A piece of a pattern, an address or a header's value.
enum Piece<'a> {
    Text(&'a str),
    Name(&'a str),
    Star,
}

/// Splits `s` at its `:name`s and, in patterns, its `*`s.
fn pieces(s: &str, stars: bool) -> Vec<Piece<'_>> {
    let b = s.as_bytes();
    let (mut out, mut from, mut i) = (Vec::new(), 0, 0);
    while i < b.len() {
        let end = if stars && b[i] == b'*' {
            i + 1
        } else if b[i] == b':' && b.get(i + 1).is_some_and(u8::is_ascii_alphabetic) {
            i + 1 + b[i + 1..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'_').count()
        } else {
            i += 1;
            continue;
        };
        if from < i {
            out.push(Piece::Text(&s[from..i]));
        }
        out.push(if b[i] == b'*' { Piece::Star } else { Piece::Name(&s[i + 1..end]) });
        (from, i) = (end, end);
    }
    if from < s.len() {
        out.push(Piece::Text(&s[from..]));
    }
    out
}

fn decode(s: &str) -> Option<String> {
    percent_decode_str(s).decode_utf8().ok().map(|s| s.into_owned())
}

impl Pattern {
    /// `not`: what a `:name` can't match.
    fn parse(s: &str, not: &'static [u8], names: &mut Vec<String>) -> Result<Pattern, String> {
        let mut parts: Vec<Part> = Vec::new();
        for p in pieces(s, true) {
            let (name, part) = match p {
                Piece::Text(t) => {
                    let t = decode(t).ok_or_else(|| format!("{t:?} isn't valid UTF-8 once decoded"))?;
                    parts.push(Part::Text(t));
                    continue;
                }
                Piece::Star => ("splat", Part::Star),
                Piece::Name(n) => (n, Part::Name(n.to_string(), not)),
            };
            if names.iter().any(|n| n == name) {
                return Err(if name == "splat" { "only one * can be in a pattern".into() } else { format!("two parts are called :{name}") });
            }
            if matches!(parts.last(), Some(Part::Name(..) | Part::Star)) {
                return Err(format!("{s:?}: put something between two :names, or a :name and *"));
            }
            if names.len() == MAX_NAMES {
                return Err(format!("at most {MAX_NAMES} :names in a pattern"));
            }
            names.push(name.to_string());
            parts.push(part);
        }
        let text = match &parts[..] {
            [] => Some(String::new()),
            [Part::Text(t)] => Some(t.clone()),
            _ => None,
        };
        Ok(Pattern { parts, text })
    }

    /// Whether all of `s` matches; the first names take as much as they can.
    ///
    /// Takes time in proportion to `s` times the parts, whatever they are: a
    /// site's author writes the pattern and any visitor the path.
    fn matches(&self, s: &str, found: &mut Captures) -> bool {
        if let Some(t) = &self.text {
            return t == s;
        }
        let b = s.as_bytes();
        if matches!(self.parts.first(), Some(Part::Text(t)) if !s.starts_with(t.as_str()))
            || matches!(self.parts.last(), Some(Part::Text(t)) if !s.ends_with(t.as_str()))
        {
            return false;
        }
        // fits[i][at]: the parts from `i` on match `s` from `at` on.
        let mut fits = vec![vec![false; b.len() + 1]; self.parts.len() + 1];
        fits[self.parts.len()][b.len()] = true;
        for (i, part) in self.parts.iter().enumerate().rev() {
            let (here, next) = fits.split_at_mut(i + 1);
            let (here, next) = (&mut here[i], &next[0]);
            let mut any = false;
            match part {
                Part::Text(t) => {
                    for at in 0..(b.len() + 1).saturating_sub(t.len()) {
                        here[at] = next[at + t.len()] && b[at..].starts_with(t.as_bytes());
                        any |= here[at];
                    }
                }
                Part::Name(_, not) => {
                    for at in (0..b.len()).rev() {
                        here[at] = !not.contains(&b[at]) && (next[at + 1] || here[at + 1]);
                        any |= here[at];
                    }
                }
                Part::Star => {
                    let mut later = false;
                    for at in (0..=b.len()).rev() {
                        later |= next[at];
                        here[at] = later;
                    }
                    any = later;
                }
            }
            if !any {
                return false;
            }
        }
        if !fits[0][0] {
            return false;
        }
        let mut at = 0;
        for (i, part) in self.parts.iter().enumerate() {
            let (name, end) = match part {
                Part::Text(t) => {
                    at += t.len();
                    continue;
                }
                Part::Name(n, not) => (n.as_str(), at + b[at..].iter().take_while(|c| !not.contains(c)).count()),
                Part::Star => ("splat", b.len()),
            };
            let from = at;
            at = (from..=end).rev().find(|e| fits[i + 1][*e]).expect("the rest fits somewhere");
            // Names end where a text starts or the path does: at a character.
            found.insert(name.to_string(), utf8_percent_encode(&s[from..at], KEEP).to_string());
        }
        true
    }
}

/// `s` with what the pattern matched in place of each `:name`; None if that
/// makes it over [`MAX_FILLED`].
fn fill(s: &str, found: &Captures) -> Option<String> {
    let mut out = String::new();
    for p in pieces(s, false) {
        if out.len() > MAX_FILLED {
            return None;
        }
        match p {
            Piece::Text(t) => out.push_str(t),
            Piece::Name(n) => match found.get(n) {
                Some(v) => out.push_str(v),
                None => {
                    out.push(':');
                    out.push_str(n);
                }
            },
            Piece::Star => {}
        }
    }
    (out.len() <= MAX_FILLED).then_some(out)
}

fn is_header_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

fn header_name(s: &str) -> Result<String, String> {
    let n = s.trim().to_ascii_lowercase();
    if !is_header_name(&n) {
        return Err(format!("{:?} isn't a header's name", s.trim()));
    }
    if NOT_OURS.contains(&n.as_str()) || n.starts_with("x-dod-") {
        return Err(format!("{n} is set by the server and can't be changed"));
    }
    Ok(n)
}

fn header_rule(pattern: &str) -> Result<HeaderRule, String> {
    let mut names = Vec::new();
    let (host, path) = match pattern.strip_prefix("https://") {
        Some(rest) => {
            let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            if host.is_empty() || pieces(host, true).iter().any(|p| matches!(p, Piece::Text(t) if t.contains(':'))) {
                return Err("want https://<host>/<path>, without a port".into());
            }
            // Names keep their case; hosts have none.
            let lower: String = pieces(host, true)
                .into_iter()
                .map(|p| match p {
                    Piece::Text(t) => t.to_ascii_lowercase(),
                    Piece::Name(n) => format!(":{n}"),
                    Piece::Star => "*".into(),
                })
                .collect();
            (Some(Pattern::parse(&lower, b"./", &mut names)?), if path.is_empty() { "/" } else { path })
        }
        None => (None, pattern),
    };
    if !path.starts_with('/') {
        return Err("a rule starts with a path (/static/*) or https://; the headers under it are indented".into());
    }
    let path = Pattern::parse(path, b"/", &mut names)?;
    Ok(HeaderRule { host, path, remove: vec![], set: vec![] })
}

fn parse_headers(text: &str, problems: &mut Vec<String>) -> Vec<HeaderRule> {
    // By pattern, sorted: rules apply in this order, wherever they are in
    // the file, and two blocks for one pattern are one rule.
    let mut rules: BTreeMap<String, HeaderRule> = BTreeMap::new();
    let mut current: Option<String> = None;
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut one = || -> Result<(), String> {
            if raw.chars().count() > MAX_HEADER_LINE {
                return Err(format!("the line is over {MAX_HEADER_LINE} characters"));
            }
            if !raw.starts_with([' ', '\t']) {
                current = None; // a bad pattern: its headers go nowhere
                if !rules.contains_key(line) {
                    let rule = header_rule(line)?;
                    if rules.len() == MAX_HEADER_RULES {
                        return Err(format!("at most {MAX_HEADER_RULES} rules"));
                    }
                    rules.insert(line.to_string(), rule);
                }
                current = Some(line.to_string());
                return Ok(());
            }
            let Some(rule) = current.as_ref().and_then(|c| rules.get_mut(c)) else {
                return Err("a header needs a valid path above it".into());
            };
            if rule.remove.len() + rule.set.len() == MAX_HEADERS_PER_RULE {
                return Err(format!("at most {MAX_HEADERS_PER_RULE} headers for one path"));
            }
            if let Some(name) = line.strip_prefix("! ") {
                rule.remove.push(header_name(name)?);
                return Ok(());
            }
            let (name, value) = line.split_once(':').ok_or("want `Name: value`, or `! Name` to remove a header")?;
            let (name, value) = (header_name(name)?, value.trim());
            if value.is_empty() {
                return Err(format!("{name} has no value (`! {name}` removes it)"));
            }
            if !value.bytes().all(|b| b == b'\t' || (0x20..0x7f).contains(&b)) {
                return Err(format!("{name}'s value can only have plain ASCII characters"));
            }
            rule.set.push((name, value.to_string()));
            Ok(())
        };
        if let Err(e) = one() {
            problems.push(format!("{HEADERS} line {}: {e}", i + 1));
        }
    }
    rules.into_values().collect()
}

fn redirect(line: &str) -> Result<Redirect, String> {
    if line.chars().count() > MAX_REDIRECT_LINE {
        return Err(format!("the line is over {MAX_REDIRECT_LINE} characters"));
    }
    let mut words: Vec<&str> = line.split_whitespace().collect();
    if let Some(comment) = words.iter().skip(2).position(|w| w.starts_with('#')) {
        words.truncate(comment + 2);
    }
    let (from, to, code) = match words[..] {
        [from, to] => (from, to, "302"),
        [from, to, code] => (from, to, code),
        [_] => return Err("want `/from /to`, and a status if it isn't 302".into()),
        _ => return Err("want `/from /to 301`: conditions, such as a country or a query, aren't supported".into()),
    };
    if !from.starts_with('/') {
        return Err(format!("{from:?} must be a path on this site, starting with /"));
    }
    if from.contains(['?', '#']) {
        return Err(format!("{from:?}: only the path is matched, without ? or #"));
    }
    let status = match code {
        "200" | "301" | "302" | "303" | "307" | "308" => code.parse().unwrap(),
        _ => return Err(format!("status {code:?}: want 301, 302, 303, 307 or 308, or 200 to show another page at this address")),
    };
    let mut names = Vec::new();
    let pattern = Pattern::parse(from, b"/", &mut names)?;
    if !to.is_ascii() {
        return Err(format!("{to:?}: percent-encode what isn't plain ASCII"));
    }
    let external = to.strip_prefix("https://").or_else(|| to.strip_prefix("http://"));
    match external {
        Some(_) if status == 200 => return Err("200 only works for a path on this site".into()),
        Some(rest) => {
            // The request never picks the site it's sent to.
            let host = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
            if host.is_empty() || pieces(host, false).iter().any(|p| matches!(p, Piece::Name(_))) {
                return Err(format!("{to:?}: the host must be written out, followed by /"));
            }
        }
        None if !to.starts_with('/') || to.starts_with("//") => {
            return Err(format!("{to:?} must be a path, starting with one /, or an address starting with https://"))
        }
        None => {}
    }
    for p in pieces(to, false) {
        if let Piece::Name(n) = p {
            if !names.iter().any(|m| m == n) {
                return Err(format!(":{n} isn't in {from:?} (write %3A for a plain colon)"));
            }
        }
    }
    if status == 200 {
        if to.contains(['?', '#']) {
            return Err(format!("{to:?}: with 200, only a path"));
        }
        if from == "/*" && matches!(to, "/" | "/index.html") {
            return Err("this would answer scripts and images with the page too: set `spa = true` in app.toml instead".into());
        }
    }
    Ok(Redirect { from: pattern, to: to.to_string(), status })
}

impl Rules {
    /// Reads both files' text. What it can't follow is left out, and said in
    /// the second value.
    pub fn parse(headers: &str, redirects: &str) -> (Rules, Vec<String>) {
        let mut problems = Vec::new();
        let bom = |s: &str| s.strip_prefix('\u{feff}').unwrap_or(s).to_string();
        let mut rules = Rules { headers: parse_headers(&bom(headers), &mut problems), ..Rules::default() };
        for (i, line) in bom(redirects).lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let added = redirect(line).and_then(|r| {
                let at = rules.redirects.len();
                if r.from.text.is_none() {
                    if rules.dynamic.len() == MAX_DYNAMIC {
                        return Err(format!("at most {MAX_DYNAMIC} redirects can have a * or :name"));
                    }
                    rules.dynamic.push(at);
                } else {
                    if at - rules.dynamic.len() == MAX_STATIC {
                        return Err(format!("at most {MAX_STATIC} redirects, besides those with a * or :name"));
                    }
                    rules.fixed.entry(r.from.text.clone().unwrap_or_default()).or_insert(at); // the first one counts
                }
                rules.redirects.push(r);
                Ok(())
            });
            if let Err(e) = added {
                problems.push(format!("{REDIRECTS} line {}: {e}", i + 1));
            }
        }
        (rules, problems)
    }

    /// The rules in the folder of static files `dir`, like [`Rules::parse`].
    pub fn read(dir: &Path) -> (Rules, Vec<String>) {
        let mut problems = Vec::new();
        let mut text = |name: &str| {
            let p = dir.join(name);
            let Ok(meta) = std::fs::metadata(&p) else { return String::new() };
            if !meta.is_file() {
                return String::new();
            }
            if meta.len() > MAX_FILE {
                problems.push(format!("{name}: over {} MB", MAX_FILE >> 20));
                return String::new();
            }
            std::fs::read_to_string(&p).unwrap_or_else(|e| {
                problems.push(format!("{name}: {e}"));
                String::new()
            })
        };
        let (headers, redirects) = (text(HEADERS), text(REDIRECTS));
        let (rules, more) = Rules::parse(&headers, &redirects);
        problems.extend(more);
        (rules, problems)
    }

    /// Whether `path` (as in the URL) is too long to look up in the rules.
    /// Such a request must be refused, not answered without them: the page
    /// it shows may count on its headers.
    pub fn too_long(&self, path: &str) -> bool {
        let any = !(self.headers.is_empty() && self.redirects.is_empty());
        any && path.len() > MAX_PATH && percent_decode_str(path).count() > MAX_PATH
    }

    /// Where a request for `path` (as in the URL) goes: the first redirect
    /// that matches. One that leads to `path` itself is passed over, so
    /// `/* /closed.html` still shows `/closed.html`.
    pub fn redirect(&self, path: &str, query: Option<&str>) -> Option<Move> {
        if self.redirects.is_empty() || self.too_long(path) {
            return None;
        }
        let path = decode(path)?;
        let fixed = self.fixed.get(&path).copied();
        let mut order: Vec<usize> = self.dynamic.iter().copied().chain(fixed).collect();
        order.sort_unstable();
        order.into_iter().find_map(|i| self.redirects[i].apply(&path, query))
    }

    /// What the rules do to the answer for `path` (as in the URL) on `host`,
    /// in order.
    pub fn headers(&self, host: &str, path: &str) -> Vec<HeaderOp> {
        let mut out = Vec::new();
        if self.headers.is_empty() || self.too_long(path) {
            return out;
        }
        let mut size = 0;
        let Some(path) = decode(path) else { return out };
        let host = host.rsplit_once(':').filter(|(_, port)| port.bytes().all(|b| b.is_ascii_digit())).map_or(host, |(h, _)| h).to_ascii_lowercase();
        for r in &self.headers {
            let mut found = Captures::new();
            if r.host.as_ref().is_some_and(|h| !h.matches(&host, &mut found)) || !r.path.matches(&path, &mut found) {
                continue;
            }
            out.extend(r.remove.iter().cloned().map(HeaderOp::Remove));
            for (n, v) in &r.set {
                let Some(v) = fill(v, &found) else { continue };
                if size + n.len() + v.len() > MAX_HEADERS {
                    continue;
                }
                size += n.len() + v.len();
                out.push(HeaderOp::Set(n.clone(), v));
            }
        }
        out
    }
}

impl Redirect {
    fn apply(&self, path: &str, query: Option<&str>) -> Option<Move> {
        let mut found = Captures::new();
        if !self.from.matches(path, &mut found) {
            return None;
        }
        let mut to = fill(&self.to, &found)?;
        if self.to.starts_with('/') {
            // `/old/* /:splat` asked for `/old//evil.com`: `//evil.com` would
            // be another site.
            to = format!("/{}", to.trim_start_matches('/'));
            let end = to.find(['?', '#']).unwrap_or(to.len());
            if decode(&to[..end]).as_deref() == Some(path) {
                return None;
            }
        }
        if self.status == 200 {
            return Some(Move::Show(to));
        }
        // The request's query goes along, unless the rule has its own.
        if let Some(q) = query.filter(|q| !q.is_empty()) {
            let at = to.find('#').unwrap_or(to.len());
            if !to[..at].contains('?') {
                to.insert_str(at, &format!("?{q}"));
            }
        }
        Some(Move::To { status: self.status, location: to })
    }
}

/// Fails on the first mistakes in `dir`'s rules: run before a deploy.
pub fn check(dir: &Path) -> Result<(), String> {
    let (_, problems) = Rules::read(dir);
    if problems.is_empty() {
        return Ok(());
    }
    let more = problems.len().saturating_sub(5);
    let mut text = problems[..problems.len() - more].join("\n");
    if more > 0 {
        text.push_str(&format!("\nand {more} more"));
    }
    Err(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moves(text: &str) -> Rules {
        let (r, p) = Rules::parse("", text);
        assert_eq!(p, Vec::<String>::new());
        r
    }

    fn to(r: &Rules, path: &str) -> Option<String> {
        let (path, q) = path.split_once('?').map_or((path, None), |(p, q)| (p, Some(q)));
        r.redirect(path, q).map(|m| match m {
            Move::To { status, location } => format!("{status} {location}"),
            Move::Show(p) => format!("show {p}"),
        })
    }

    #[test]
    fn redirects() {
        let r = moves(
            "# moved\n/home / 301\r\n/old /new\n/old /never\n/q /?query=string 301\n/twitch https://twitch.tv\n/page/ /page2/#part 308\n\
             /blog/keep /kept 301 # a comment\n/blog/* https://blog.my.domain/:splat\n/blog/late /never\n\
             /products/:code/:name /products?code=:code&name=:name\n/caf%C3%A9 /coffee\n/news/* /archive/:splat 200\n/up/* /:splat 301\n",
        );
        for (path, want) in [
            ("/home", "301 /"),
            ("/old?a=1", "302 /new?a=1"),
            ("/q?a=1", "301 /?query=string"),
            ("/twitch", "302 https://twitch.tv"),
            ("/page/?a=1", "308 /page2/?a=1#part"),
            ("/blog/keep", "301 /kept"),
            ("/blog/a/b", "302 https://blog.my.domain/a/b"),
            ("/blog/", "302 https://blog.my.domain/"),
            ("/blog/late", "302 https://blog.my.domain/late"),
            ("/products/7/red%26big", "302 /products?code=7&name=red%26big"),
            ("/caf%c3%a9", "302 /coffee"),
            ("/%68ome", "301 /"),
            ("/news/x%20y", "show /archive/x%20y"),
            // Never to another site, and no line break gets out.
            ("/up//evil.com", "301 /evil.com"),
            ("/up/%2Fevil.com", "301 /evil.com"),
            ("/up/%5Cevil.com", "301 /%5Cevil.com"),
            ("/up/a%0d%0ab%3f", "301 /a%0D%0Ab%3F"),
        ] {
            assert_eq!(to(&r, path).as_deref(), Some(want), "{path}");
        }
        for path in ["/", "/home/", "/blog", "/products/7", "/products/7/a/b", "/up/up/%ff"] {
            assert_eq!(to(&r, path), None, "{path}");
        }
        // One that leads to itself is passed over.
        let r = moves("/* /closed.html 302\n");
        assert_eq!((to(&r, "/a").as_deref(), to(&r, "/closed.html")), (Some("302 /closed.html"), None));
    }

    fn set(n: &str, v: &str) -> HeaderOp {
        HeaderOp::Set(n.into(), v.into())
    }

    #[test]
    fn headers() {
        let (r, p) = Rules::parse(
            "/static/*\n\tX-Robots-Tag: nosnippet\n  ! ETag\n/movies/:title\n  x-name: You watch \":title\" on data:x\n# all, though it's last\n/*\n  X-Frame-Options: DENY\n\
             /static/*\n  Access-Control-Allow-Origin: *\nhttps://:app.Example.com/*\n  X-App: :app\n",
            "",
        );
        assert_eq!(p, Vec::<String>::new());
        let all = || set("x-frame-options", "DENY");
        assert_eq!(r.headers("a.dev", "/x"), [all()]);
        assert_eq!(
            r.headers("a.dev", "/%73tatic/a.js"),
            [all(), HeaderOp::Remove("etag".into()), set("x-robots-tag", "nosnippet"), set("access-control-allow-origin", "*")]
        );
        assert_eq!(r.headers("a.dev", "/movies/a%0ab"), [all(), set("x-name", "You watch \"a%0Ab\" on data:x")]);
        assert_eq!(r.headers("Shop.example.com:8080", "/"), [all(), set("x-app", "shop")]);
        assert_eq!(r.headers("a.shop.example.com", "/"), [all()]);
    }

    #[test]
    fn says_what_is_wrong_and_keeps_the_rest() {
        let bad_headers = [
            ("X-A: b\n", "line 1: a rule starts with a path"),
            ("/a\n  X-A\n", "line 2: want `Name: value`"),
            ("/a\n  X-A:\n", "no value"),
            ("/a\n  !X-A\n", "want `Name: value`"),
            ("/a\n  Content-Length: 3\n", "set by the server"),
            ("/a\n  x-dod-cron: 3\n", "set by the server"),
            ("/a\n  X A: 3\n", "isn't a header's name"),
            ("  X-A: 3\n", "needs a valid path"),
            ("/*/*\n  X-A: 3\n", "only one *"),
            ("https://a.dev:80/*\n", "without a port"),
            ("/:a:b\n  X-A: 3\n", "something between"),
            ("/:a*\n  X-A: 3\n", "something between"),
        ];
        for (text, want) in bad_headers {
            let (_, p) = Rules::parse(text, "");
            assert!(p.first().is_some_and(|p| p.contains(want)), "{text:?}: {p:?}");
        }
        let bad_redirects = [
            ("/a", "want `/from /to`"),
            ("/a /b 404", "status \"404\""),
            ("/ /us 302 Country=us", "conditions"),
            ("a.com/* /b", "must be a path on this site"),
            ("/a?b=1 /b", "only the path"),
            ("/a //evil.com", "one /"),
            ("/a b", "must be a path"),
            ("/a https://b.com 200", "a path on this site"),
            ("/* https://:splat", "host must be written out"),
            ("/* https://b.com:splat", "host must be written out"),
            ("/a/:id /b/:di", ":di isn't in"),
            ("/a/:id/:id /b", "two parts"),
            ("/* /index.html 200", "spa = true"),
        ];
        for (text, want) in bad_redirects {
            let (r, p) = Rules::parse("", &format!("{text}\n/ok /fine\n"));
            assert!(p.len() == 1 && p[0].contains(want), "{text:?}: {p:?}");
            assert_eq!(to(&r, "/ok").as_deref(), Some("302 /fine"));
        }
        let names = |n: usize| (0..n).map(|i| format!("/:n{i}")).collect::<String>();
        assert_eq!(Rules::parse(&names(10), "").1, Vec::<String>::new());
        assert!(Rules::parse(&names(11), "").1[0].contains("at most 10 :names"));
        let many = format!("/a\n{}", "  X-A: b\n".repeat(51));
        assert!(Rules::parse(&many, "").1[0].contains("line 52: at most 50 headers"));
        let many: String = (0..101).map(|i| format!("/{i}/* /x\n")).collect();
        assert_eq!(Rules::parse("", &many).1.len(), 1);
    }

    #[test]
    fn one_request_has_a_bounded_cost() {
        let size = |ops: &[HeaderOp]| -> usize {
            ops.iter()
                .map(|o| match o {
                    HeaderOp::Set(n, v) => n.len() + v.len(),
                    HeaderOp::Remove(_) => 0,
                })
                .sum()
        };
        // Given headers and an address that repeat what a long path matched
        let again = ":a".repeat(400);
        let (r, p) = Rules::parse(&format!("/:a\n{}  x-last: ok\n", format!("  x-b: {again}\n").repeat(40)), &format!("/r/:a /{again}\n"));
        assert_eq!(p, Vec::<String>::new());
        // When the path is long, then what would be too big is left out
        let long = "x".repeat(4000);
        assert_eq!(r.headers("a.dev", &format!("/{long}")), [set("x-last", "ok")]);
        assert_eq!(to(&r, &format!("/r/{long}")), None);
        // And many that each fit are bounded together
        let ops = r.headers("a.dev", &format!("/{}", "x".repeat(30)));
        assert!(ops.len() < 5 && size(&ops) <= MAX_HEADERS, "{}", size(&ops));
        // And a path no file can have isn't looked up at all
        assert!(r.too_long(&format!("/{}", "x".repeat(4096))) && !r.too_long(&format!("/{}", "%61".repeat(4095))));
        assert!(!Rules::default().too_long(&"x".repeat(9000)));
    }
}
