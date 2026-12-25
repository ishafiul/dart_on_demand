//! Numbers as Prometheus reads them, for the node and the deploy service.

use std::fmt::{Display, Write};

/// What a scrape's answer must say it is.
pub const CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";

/// The shortest token that isn't easily guessed.
pub const MIN_TOKEN: usize = 16;

/// The answer to a scrape. Each metric's samples follow its [`Page::metric`].
#[derive(Default)]
pub struct Page {
    text: String,
    name: &'static str,
}

impl Page {
    /// Starts a metric: `counter`, `gauge` or `histogram`, and what it is.
    pub fn metric(&mut self, name: &'static str, kind: &str, help: &str) -> &mut Page {
        self.name = name;
        let _ = writeln!(self.text, "# HELP {name} {help}\n# TYPE {name} {kind}");
        self
    }

    pub fn sample(&mut self, labels: &[(&str, &str)], value: impl Display) -> &mut Page {
        self.part("", labels, value)
    }

    /// A metric with one value.
    pub fn one(&mut self, name: &'static str, kind: &str, help: &str, value: impl Display) {
        self.metric(name, kind, help).sample(&[], value);
    }

    fn part(&mut self, suffix: &str, labels: &[(&str, &str)], value: impl Display) -> &mut Page {
        let _ = write!(self.text, "{}{suffix}", self.name);
        for (i, (k, v)) in labels.iter().enumerate() {
            let v = v.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
            let _ = write!(self.text, "{}{k}=\"{v}\"", if i == 0 { "{" } else { "," });
        }
        let _ = writeln!(self.text, "{} {value}", if labels.is_empty() { "" } else { "}" });
        self
    }

    /// Durations by bucket: `counts` has one more than `bounds_us`, for all
    /// that took longer.
    pub fn histogram(&mut self, label: (&str, &str), bounds_us: &[u64], counts: &[u64], sum_us: u64) {
        let mut n = 0;
        for (i, count) in counts.iter().enumerate() {
            n += count;
            let up = bounds_us.get(i).map_or("+Inf".to_string(), |us| seconds(*us).to_string());
            self.part("_bucket", &[label, ("le", &up)], n);
        }
        self.part("_sum", &[label], seconds(sum_us)).part("_count", &[label], n);
    }

    pub fn text(self) -> String {
        self.text
    }
}

pub fn seconds(micros: u64) -> f64 {
    micros as f64 / 1e6
}

/// Whether the `Authorization` header has the token. Takes as long for a
/// token that starts right as for one that doesn't.
pub fn allowed(header: Option<&str>, token: &str) -> bool {
    let Some(given) = header.and_then(|h| h.strip_prefix("Bearer ")).map(str::trim) else { return false };
    given.len() == token.len() && given.bytes().zip(token.bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_what_prometheus_reads() {
        let mut p = Page::default();
        p.metric("dod_x_total", "counter", "Xs.").sample(&[("app", "a\"b\\c\n"), ("s", "2xx")], 3);
        p.one("dod_y", "gauge", "Y.", 0.5);
        p.metric("dod_d_seconds", "histogram", "D.").histogram(("app", "a"), &[1000, 50_000], &[1, 0, 2], 1_500_000);
        let want = "# HELP dod_x_total Xs.\n# TYPE dod_x_total counter\ndod_x_total{app=\"a\\\"b\\\\c\\n\",s=\"2xx\"} 3\n\
            # HELP dod_y Y.\n# TYPE dod_y gauge\ndod_y 0.5\n\
            # HELP dod_d_seconds D.\n# TYPE dod_d_seconds histogram\n\
            dod_d_seconds_bucket{app=\"a\",le=\"0.001\"} 1\ndod_d_seconds_bucket{app=\"a\",le=\"0.05\"} 1\ndod_d_seconds_bucket{app=\"a\",le=\"+Inf\"} 3\n\
            dod_d_seconds_sum{app=\"a\"} 1.5\ndod_d_seconds_count{app=\"a\"} 3\n";
        assert_eq!(p.text(), want);
    }

    #[test]
    fn needs_the_whole_token() {
        assert!(allowed(Some("Bearer secret-token"), "secret-token"));
        for bad in [None, Some("secret-token"), Some("Bearer "), Some("Bearer secret-toke"), Some("Bearer secret-tokeN")] {
            assert!(!allowed(bad, "secret-token"), "{bad:?}");
        }
    }
}
