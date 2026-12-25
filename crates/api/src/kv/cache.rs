//! What pages read from the bucket lately, so a store that didn't change
//! isn't downloaded again. Limited: stores can be large, and there can be
//! many.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use store::kv::View;

/// Most bytes of stores kept together; a larger one isn't kept at all.
const MAX_BYTES: usize = 64 << 20;
/// Stores nobody looked at for this long go.
const KEEP_UNUSED: Duration = Duration::from_secs(15 * 60);
/// Most summaries kept (each is small).
const MAX_SUMMARIES: usize = 10_000;
/// About what a key costs in memory besides its bytes.
const PER_KEY: usize = 96;

/// (app, binding)
pub type Cell = (String, String);

struct Kept {
    /// The segments it was read from: the same ones mean it didn't change.
    segments: Vec<String>,
    view: Arc<View>,
    bytes: usize,
    used: Instant,
}

/// What an overview shows of a store.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub keys: u64,
    pub bytes: u64,
    pub writes: u64,
    /// The month `writes` counts.
    pub month: String,
    /// When its next key expires (ms since the epoch): it's right until then.
    pub until: Option<u64>,
}

#[derive(Default)]
pub struct Cache {
    views: HashMap<Cell, Kept>,
    bytes: usize,
    summaries: HashMap<Cell, (Vec<String>, Summary)>,
}

fn size(v: &View) -> usize {
    v.data.iter().map(|(k, (_, v))| k.len() + v.len() + PER_KEY).sum()
}

impl Cache {
    /// The store as last read, if `segments` are still what it's made of.
    pub fn view(&mut self, cell: &Cell, segments: &[String]) -> Option<Arc<View>> {
        let kept = self.views.get_mut(cell).filter(|k| k.segments == segments)?;
        kept.used = Instant::now();
        Some(kept.view.clone())
    }

    pub fn keep(&mut self, cell: Cell, segments: Vec<String>, view: Arc<View>) {
        self.drop_view(&cell);
        let bytes = size(&view);
        if bytes > MAX_BYTES {
            return;
        }
        while self.bytes + bytes > MAX_BYTES {
            let Some(oldest) = self.views.iter().min_by_key(|(_, k)| k.used).map(|(c, _)| c.clone()) else { break };
            self.drop_view(&oldest);
        }
        self.bytes += bytes;
        self.views.insert(cell, Kept { segments, view, bytes, used: Instant::now() });
    }

    fn drop_view(&mut self, cell: &Cell) {
        if let Some(k) = self.views.remove(cell) {
            self.bytes -= k.bytes;
        }
    }

    /// The store's summary, if it's still right.
    pub fn summary(&self, cell: &Cell, segments: &[String], month: &str, now: u64) -> Option<Summary> {
        let (of, s) = self.summaries.get(cell)?;
        (of == segments && s.month == month && s.until.is_none_or(|t| t > now)).then(|| s.clone())
    }

    pub fn keep_summary(&mut self, cell: Cell, segments: Vec<String>, s: Summary) {
        if self.summaries.len() >= MAX_SUMMARIES && !self.summaries.contains_key(&cell) {
            self.summaries.clear();
        }
        self.summaries.insert(cell, (segments, s));
    }

    /// Lets go of stores nobody looked at for a while.
    pub fn drop_unused(&mut self) {
        self.drop_unused_for(KEEP_UNUSED);
    }

    fn drop_unused_for(&mut self, long: Duration) {
        self.views.retain(|_, k| k.used.elapsed() < long);
        self.bytes = self.views.values().map(|k| k.bytes).sum();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(bytes: usize) -> Arc<View> {
        let mut v = View::default();
        v.data.insert(b"k".to_vec(), (0, vec![0; bytes]));
        Arc::new(v)
    }

    fn cell(n: &str) -> Cell {
        ("shop".into(), n.into())
    }

    #[test]
    fn keeps_what_was_used_last_within_its_limit() {
        let mut c = Cache::default();
        let of = |n: &str| vec![format!("{n}/log/1")];
        for n in ["A", "B"] {
            c.keep(cell(n), of(n), view(25 << 20));
        }
        assert!(c.view(&cell("A"), &of("A")).is_some());
        assert!(c.view(&cell("A"), &of("changed")).is_none());
        // No room for a third: B wasn't used since.
        c.keep(cell("C"), of("C"), view(25 << 20));
        assert!(c.view(&cell("A"), &of("A")).is_some() && c.view(&cell("C"), &of("C")).is_some());
        assert!(c.view(&cell("B"), &of("B")).is_none());
        // Too large to keep; the others stay.
        c.keep(cell("D"), of("D"), view(MAX_BYTES));
        assert!(c.view(&cell("D"), &of("D")).is_none() && c.view(&cell("A"), &of("A")).is_some());
        // Read again after a change, it's counted once.
        c.keep(cell("A"), of("A2"), view(10));
        assert!(c.bytes < 26 << 20, "{}", c.bytes);
        c.drop_unused_for(Duration::ZERO);
        assert_eq!((c.views.len(), c.bytes), (0, 0));
    }

    #[test]
    fn a_summary_holds_until_a_change_an_expiry_or_a_new_month() {
        let mut c = Cache::default();
        let (seg, s) = (vec!["1".to_string()], Summary { keys: 2, bytes: 9, writes: 5, month: "2026-11".into(), until: Some(1000) });
        c.keep_summary(cell("A"), seg.clone(), s.clone());
        assert_eq!(c.summary(&cell("A"), &seg, "2026-11", 999), Some(s));
        assert_eq!(c.summary(&cell("A"), &seg, "2026-11", 1000), None);
        assert_eq!(c.summary(&cell("A"), &seg, "2026-12", 999), None);
        assert_eq!(c.summary(&cell("A"), &["2".to_string()], "2026-11", 999), None);
    }
}
