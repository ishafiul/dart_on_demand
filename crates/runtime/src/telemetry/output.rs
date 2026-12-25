//! What each app prints, and what the node says about it (starts, stops,
//! crashes, limits). Kept here until the node's next report sends it to the
//! deploy service, for the console and `dod logs`. An app that prints without
//! end can't fill the node, the report or the database: each has a budget,
//! and what's over it is counted.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use serde::Serialize;

use super::log::Event;
use super::recent::{cut, now_ms};
use crate::proxy::reqlog::unique_id;

/// Longer lines are cut.
const MAX_LINE: usize = 4 << 10;
/// What an app may print at once, and then for each second, in bytes.
const BURST: f64 = (512 << 10) as f64;
const PER_SECOND: f64 = (16 << 10) as f64;
/// What a line costs beyond its text.
const OVERHEAD: usize = 100;
/// Bytes waiting for a report, all apps together: while the deploy service is
/// down, the oldest go.
const MAX_WAITING: usize = 16 << 20;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Line {
    /// The deploy service keeps a line once, however often it's sent.
    pub id: String,
    pub app: String,
    /// Unix time in milliseconds.
    pub at: u64,
    /// `out`, `err`, `start`, `stop`, `crash`, `limit`, `warn`, or `skipped`
    /// (lines left out).
    pub kind: &'static str,
    pub text: String,
}

impl Line {
    fn new(app: &str, kind: &'static str, text: String) -> Line {
        Line { id: unique_id(), app: app.to_string(), at: now_ms(), kind, text }
    }

    /// At most what it takes in a report: escaped, a character may take six
    /// bytes, but control characters are gone.
    fn size(&self) -> usize {
        self.text.len() + self.text.bytes().filter(|b| matches!(b, b'"' | b'\\')).count() + self.app.len() + OVERHEAD
    }
}

/// How much an app may still print.
struct Budget {
    left: f64,
    at: Instant,
    /// Lines left out since the last one kept.
    skipped: u64,
}

#[derive(Default)]
struct Waiting {
    lines: VecDeque<Line>,
    bytes: usize,
    budgets: HashMap<String, Budget>,
}

impl Waiting {
    fn add(&mut self, line: Line) {
        self.bytes += line.size();
        self.lines.push_back(line);
        self.shrink();
    }

    fn shrink(&mut self) {
        while self.bytes > MAX_WAITING {
            let Some(l) = self.lines.pop_front() else { break };
            self.bytes -= l.size();
        }
    }

    fn push(&mut self, app: &str, kind: &'static str, text: String, now: Instant) {
        let line = Line::new(app, kind, text);
        let b = self.budgets.entry(app.to_string()).or_insert(Budget { left: BURST, at: now, skipped: 0 });
        b.left = (b.left + now.duration_since(b.at).as_secs_f64() * PER_SECOND).min(BURST);
        b.at = now;
        let printed = matches!(kind, "out" | "err");
        // The node's own lines always count: they say why an app stopped.
        if printed && b.left < line.size() as f64 {
            b.skipped += 1;
            return;
        }
        b.left -= line.size() as f64;
        let skipped = std::mem::take(&mut b.skipped);
        if skipped > 0 {
            self.add(left_out(app, skipped));
        }
        self.add(line);
    }

    fn take(&mut self, max_bytes: usize, now: Instant) -> Vec<Line> {
        // Said in this report, even if the app prints nothing more.
        let quiet: Vec<(String, u64)> =
            self.budgets.iter_mut().filter(|(_, b)| b.skipped > 0).map(|(a, b)| (a.clone(), std::mem::take(&mut b.skipped))).collect();
        for (app, n) in quiet {
            self.add(left_out(&app, n));
        }
        self.budgets.retain(|_, b| b.left + now.duration_since(b.at).as_secs_f64() * PER_SECOND < BURST);
        let (mut out, mut total) = (Vec::new(), 0);
        while let Some(size) = self.lines.front().map(Line::size).filter(|s| total + s <= max_bytes) {
            total += size;
            out.extend(self.lines.pop_front());
        }
        self.bytes -= total;
        out
    }

    fn put_back(&mut self, old: Vec<Line>) {
        for l in old.into_iter().rev() {
            self.bytes += l.size();
            self.lines.push_front(l);
        }
        self.shrink();
    }
}

fn left_out(app: &str, n: u64) -> Line {
    let s = if n == 1 { "" } else { "s" };
    Line::new(app, "skipped", format!("{n} line{s} left out: more output than {} KB a second is kept", PER_SECOND as u64 >> 10))
}

fn waiting() -> &'static Mutex<Waiting> {
    static W: OnceLock<Mutex<Waiting>> = OnceLock::new();
    W.get_or_init(Default::default)
}

/// From now on, keeps what the log says about apps: this node has a deploy
/// service to send it to.
pub fn keep() {
    nodelog::log::set_tap(|event, app, msg| {
        let kind = match event {
            Event::Out => "out",
            Event::Err => "err",
            Event::Start => "start",
            Event::Stop => "stop",
            Event::Crash => "crash",
            Event::Limit => "limit",
            Event::Warn => "warn",
            Event::Info | Event::Req | Event::Stats => return,
        };
        // `-`: about the node.
        if app != "-" {
            waiting().lock().unwrap().push(app, kind, plain(msg), Instant::now());
        }
    });
}

/// `s` without terminal codes (colors) and other control characters, cut to
/// [`MAX_LINE`]: it's shown in browsers and terminals.
fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(MAX_LINE + 4));
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.next_if_eq(&'[').is_some() {
                // Up to the letter that ends it.
                while chars.next_if(|c| !('@'..='~').contains(c)).is_some() {}
                chars.next();
            }
            continue;
        }
        if c == '\t' || !c.is_control() {
            out.push(c);
        }
        if out.len() > MAX_LINE {
            break;
        }
    }
    cut(&mut out, MAX_LINE);
    out
}

/// The oldest waiting lines, about `max_bytes` of JSON. The rest wait for the
/// next report.
pub fn take(max_bytes: usize) -> Vec<Line> {
    waiting().lock().unwrap().take(max_bytes, Instant::now())
}

/// Puts back what a failed report didn't send, in front of newer ones.
pub fn put_back(old: Vec<Line>) {
    waiting().lock().unwrap().put_back(old)
}

/// Are lines waiting?
pub fn any() -> bool {
    !waiting().lock().unwrap().lines.is_empty()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn texts(lines: &[Line]) -> Vec<&str> {
        lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn a_chatty_app_is_cut_off_and_others_are_not() {
        let (mut w, t) = (Waiting::default(), Instant::now());
        for _ in 0..10_000 {
            w.push("loud", "out", "x".repeat(900), t);
        }
        w.push("quiet", "err", "hello".into(), t);
        w.push("loud", "crash", "pid 1 exited".into(), t);
        let lines = w.take(usize::MAX, t);
        let kept = lines.iter().filter(|l| l.app == "loud" && l.kind == "out").count();
        assert!((400..600).contains(&kept), "{kept}");
        assert!(lines.iter().any(|l| l.app == "quiet"));
        let last: Vec<&Line> = lines.iter().filter(|l| l.app == "loud").rev().take(2).collect();
        assert_eq!((last[0].kind, last[1].kind), ("crash", "skipped"));
        assert!(last[1].text.starts_with(&format!("{} lines left out", 10_000 - kept)), "{}", last[1].text);

        // It may go on at the slower pace.
        w.push("loud", "out", "again".into(), t + Duration::from_secs(1));
        assert_eq!(texts(&w.take(usize::MAX, t)), ["again"]);
        // Left out and then silent: said anyway.
        w.push("loud", "out", "y".repeat(4000), t + Duration::from_secs(1));
        for _ in 0..10 {
            w.push("loud", "out", "y".repeat(4000), t + Duration::from_secs(1));
        }
        assert_eq!(w.take(usize::MAX, t).last().unwrap().kind, "skipped");
        assert_eq!(w.bytes, 0);
        // An app that's quiet for long isn't remembered.
        w.take(usize::MAX, t + Duration::from_secs(100));
        assert!(w.budgets.is_empty());
    }

    #[test]
    fn waits_for_the_next_report() {
        let (mut w, t) = (Waiting::default(), Instant::now());
        for i in 0..100 {
            w.push("a", "out", format!("{i} {}", "\"".repeat(1000)), t);
        }
        let first = w.take(50_000, t);
        assert!(!first.is_empty() && first.len() < 100);
        assert!(serde_json::to_vec(&first).unwrap().len() <= 50_000 + first.len() * 30);
        w.put_back(first); // the report failed
        let all = w.take(usize::MAX, t);
        assert_eq!(all.len(), 100);
        assert!(all[0].text.starts_with("0 ") && all[99].text.starts_with("99 "), "in order");
    }

    #[test]
    fn plain_text_only() {
        assert_eq!(plain("\x1b[31mred\x1b[0m\ttab\x07 \x1b[2J\r"), "red\ttab ");
        assert_eq!(plain("a\x1b"), "a");
        let long = plain(&"é".repeat(5000));
        assert!(long.len() <= MAX_LINE + 3 && long.ends_with('…'));
    }
}
