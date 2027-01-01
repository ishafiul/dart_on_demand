//! `dod logs`: what an app printed, or with `--requests` the requests it
//! answered.

use std::io::Write;
use std::time::Duration;

use crate::browser;
use crate::remote::{Client, LoggedRequest, OutputFilter, OutputLine, Raw, RequestFilter};

/// How many lines to start with.
const LINES: usize = 100;
/// The most lines of output the service gives at once, and of requests.
const OUTPUT_PAGE: usize = 1000;
const REQUEST_PAGE: usize = 200;
/// The most requests one run reads, each page being a query for the service.
const MOST_REQUESTS: usize = 10_000;
/// How often `--follow` looks for new lines.
const EVERY: Duration = Duration::from_secs(1);

#[derive(clap::Args)]
pub struct LogsArgs {
    /// Default: the Dart project in this folder.
    pub app: Option<String>,
    /// The requests it answered, instead of what it printed.
    #[arg(long, short)]
    requests: bool,
    /// Keep printing new lines until Ctrl-C.
    #[arg(long, short)]
    follow: bool,
    /// How many of the newest lines to start with (at most 1000; default 100,
    /// or with --since all of them).
    #[arg(long, short = 'n', value_name = "N")]
    lines: Option<u32>,
    /// Only the last while, like 30m, 2h or 1d12h.
    #[arg(long, value_name = "TIME")]
    since: Option<String>,
    /// Only lines with this text; of requests, those with it in their path.
    #[arg(long, short, value_name = "TEXT")]
    search: Option<String>,
    /// Only what it wrote to stderr, crashes, limits and warnings; of
    /// requests, those answered with 400 or more.
    #[arg(long, short)]
    errors: bool,
    /// Only requests answered with such a status.
    #[arg(long, requires = "requests", conflicts_with = "errors", value_parser = ["2xx", "3xx", "4xx", "5xx", "errors"])]
    status: Option<String>,
    /// Print JSON, one object a line, for scripts.
    #[arg(long)]
    json: bool,
}

pub fn run(c: &Client, app: &str, a: LogsArgs) -> Result<(), String> {
    let now = chrono::Utc::now().timestamp_millis().max(0) as u64;
    let from = a.since.as_deref().map(|s| ago(s).map(|d| now.saturating_sub(d.as_millis() as u64))).transpose()?;
    let lines = a.lines.map(|n| n.clamp(1, 1000) as usize);
    let most = lines.or((from.is_none()).then_some(LINES));
    let like_that = a.search.is_some() || a.errors || a.status.is_some() || from.is_some();
    let what = if a.requests { "answered no requests" } else { "printed nothing" };
    let any = match a.requests {
        true => {
            let q = RequestFilter { search: a.search, status: a.status.or(a.errors.then(|| "errors".into())), from };
            requests(c, app, &q, most, a.follow, a.json)
        }
        false => output(c, app, &OutputFilter { search: a.search, errors: a.errors, from }, most, a.follow, a.json),
    }
    .map_err(|e| match e.contains(browser::DATA_READ) {
        true => format!("this login may not read an app's logs: run `dod login --data` (or use a token with {})", browser::DATA_READ),
        false => e,
    })?;
    if !any {
        eprintln!("{app} {what}{} that {} still kept", if like_that { " like that" } else { "" }, if a.requests { "are" } else { "is" });
    }
    Ok(())
}

/// A line for each of `all`. False once nobody reads them: a closed pipe
/// (`dod logs shop | head`) ends it quietly.
fn print<T>(all: &[Raw<T>], json: bool, line: impl Fn(&T) -> String) -> bool {
    let mut out = std::io::stdout().lock();
    all.iter().try_for_each(|l| if json { writeln!(out, "{}", l.json) } else { writeln!(out, "{}", line(l)) }).and_then(|_| out.flush()).is_ok()
}

/// False if there was nothing to print.
fn output(c: &Client, app: &str, q: &OutputFilter, most: Option<usize>, follow: bool, json: bool) -> Result<bool, String> {
    let print = |lines: &[Raw<OutputLine>]| print(lines, json, output_line);
    let (mut last, mut any) = (0, false);
    // The newest lines, or all of them from the first on.
    if let Some(most) = most {
        let page = c.output(app, q, &format!("limit={most}"))?;
        last = page.lines.last().map_or(0, |l| l.seq);
        any = !page.lines.is_empty();
        if !print(&page.lines) {
            return Ok(true);
        }
    }
    let mut more = most.is_none();
    let mut failing = false;
    loop {
        while more {
            match c.output(app, q, &format!("limit={OUTPUT_PAGE}&after={last}")) {
                Ok(page) => {
                    failing = false;
                    any |= !page.lines.is_empty();
                    last = page.lines.last().map_or(last, |l| l.seq);
                    more = page.more && !page.lines.is_empty();
                    if !print(&page.lines) {
                        return Ok(true);
                    }
                }
                Err(e) if !follow || last == 0 => return Err(e),
                Err(e) => {
                    again(&e, &mut failing);
                    break;
                }
            }
        }
        if !follow {
            return Ok(any);
        }
        std::thread::sleep(EVERY);
        more = true;
    }
}

/// The service restarts for an update, or the network is away.
fn again(e: &str, failing: &mut bool) {
    if !std::mem::replace(failing, true) {
        eprintln!("{e}; trying again");
    }
}

/// False if there was nothing to print.
fn requests(c: &Client, app: &str, q: &RequestFilter, most: Option<usize>, follow: bool, json: bool) -> Result<bool, String> {
    let print = |all: &[Raw<LoggedRequest>]| print(all, json, request_line);
    let most = most.unwrap_or(MOST_REQUESTS);
    let all = newer(c, app, q, 0, most)?;
    if all.len() == MOST_REQUESTS {
        eprintln!("only the newest {MOST_REQUESTS} requests: ask for less with --since, --search or --status");
    }
    let mut last = all.last().map_or(0, |r| r.log_id);
    if !print(&all) || !follow {
        return Ok(!all.is_empty());
    }
    let mut failing = false;
    loop {
        std::thread::sleep(EVERY);
        match newer(c, app, q, last, MOST_REQUESTS) {
            Ok(all) => {
                failing = false;
                last = all.last().map_or(last, |r| r.log_id);
                if !print(&all) {
                    return Ok(true);
                }
            }
            Err(e) => again(&e, &mut failing),
        }
    }
}

/// The newest requests after `last`, at most `most`, oldest first. The
/// service gives them newest first.
fn newer(c: &Client, app: &str, q: &RequestFilter, last: i64, most: usize) -> Result<Vec<Raw<LoggedRequest>>, String> {
    let (mut all, mut before): (Vec<Raw<LoggedRequest>>, _) = (Vec::new(), None);
    while all.len() < most {
        let page = c.requests(app, q, before, (most - all.len()).min(REQUEST_PAGE))?;
        before = page.next;
        let seen = page.logs.last().is_none_or(|r| r.log_id <= last);
        let got = all.len();
        // An older service doesn't know `from`, and gives older ones too.
        all.extend(page.logs.into_iter().filter(|r| r.log_id > last && q.from.is_none_or(|from| r.at >= from)));
        if seen || before.is_none() || all.len() == got {
            break;
        }
    }
    all.reverse();
    Ok(all)
}

/// `2026-12-25 14:03:11.042`, in local time.
fn time(ms: u64) -> String {
    let at = chrono::DateTime::from_timestamp_millis(ms as i64).unwrap_or_default();
    at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S%.3f").to_string()
}

/// Without control characters: they could change the terminal.
fn clean(s: &str) -> String {
    s.chars().filter(|c| *c == '\t' || !c.is_control()).collect()
}

/// `2026-12-25 14:03:11.042  err      text`
fn output_line(l: &OutputLine) -> String {
    format!("{}  {:<7}  {}", time(l.at), l.kind, clean(&l.text))
}

/// `2026-12-25 14:03:11.042  GET     200      12ms  /cart?id=3  (cold start)`
fn request_line(r: &LoggedRequest) -> String {
    let took = match r.micros {
        0..=9_949 => format!("{:.1}ms", r.micros as f64 / 1000.0),
        _ => format!("{:.0}ms", r.micros as f64 / 1000.0),
    };
    let note = if r.note.is_empty() { String::new() } else { format!("  ({})", clean(&r.note)) };
    format!("{}  {:<7} {}  {took:>8}  {}{note}", time(r.at), clean(&r.method), r.status, clean(&r.path))
}

/// How long ago: `45s`, `30m`, `2h`, `7d` or several of them, like `1h30m`.
fn ago(s: &str) -> Result<Duration, String> {
    let bad = || format!("--since {s:?}: use a time like 30m, 2h or 1d12h");
    let (mut secs, mut n) = (0u64, String::new());
    for c in s.chars() {
        let unit = match c {
            '0'..='9' => {
                n.push(c);
                continue;
            }
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86400,
            _ => return Err(bad()),
        };
        let part = std::mem::take(&mut n).parse::<u64>().ok().and_then(|n| n.checked_mul(unit)).ok_or_else(bad)?;
        secs = secs.checked_add(part).ok_or_else(bad)?;
    }
    // Over a century is a mistake, and too much for milliseconds further on.
    match n.is_empty() && (1..=100 * 366 * 86400).contains(&secs) {
        true => Ok(Duration::from_secs(secs)),
        false => Err(bad()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn since_takes_times() {
        for (s, secs) in [("45s", 45), ("30m", 1800), ("2h", 7200), ("7d", 604800), ("1h30m", 5400), ("1d12h", 129600)] {
            assert_eq!(ago(s).unwrap().as_secs(), secs, "{s}");
        }
        for bad in ["", "2", "h", "2h3", "0s", "-1h", "2 h", "2w", "99999999999999999999d", "9999999999999999d", "é"] {
            assert!(ago(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_request_is_one_line() {
        let r = LoggedRequest {
            log_id: 1,
            at: 0,
            method: "GET".into(),
            path: "/a\u{1b}[31m?x=1".into(),
            status: 503,
            micros: 1234,
            note: "cold start".into(),
        };
        assert!(request_line(&r).ends_with("  GET     503     1.2ms  /a[31m?x=1  (cold start)"), "{}", request_line(&r));
        assert!(request_line(&LoggedRequest { micros: 1_204_000, note: String::new(), ..r }).ends_with("  1204ms  /a[31m?x=1"));
    }
}
