//! Each app's requests, starts and crashes since it was made. A node counts
//! from 0 each time it starts, as after an update, so what it reports is
//! added up here and kept in the database.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

use chrono::{DateTime, Utc};
use sea_orm::sea_query::OnConflict;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, IntoActiveModel, QueryFilter};
use tokio::sync::OnceCell;

use super::model::AppReport;
use crate::entity::{app, app_count};
use crate::error::ApiResult;

/// Counts reach the database this often, and when a node or this service
/// stops. If this service crashes in between, the nodes still have them: they
/// report all they counted since their own start.
const SAVE_EVERY_SECS: i64 = 30;
/// `run` of a row the migration made from the stored minutes. Those may
/// have the same requests as an older node that still runs.
pub const FROM_MINUTES: &str = "minutes";

/// One app's counts over all nodes, also those that are gone.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counted {
    pub requests: u64,
    pub starts: u64,
    pub crashes: u64,
    pub early_stops: u64,
    /// Unix time in milliseconds.
    pub last_request_at: Option<i64>,
}

struct Kept {
    row: app_count::Model,
    unsaved: bool,
}

#[derive(Default)]
struct Inner {
    /// app -> node -> its counts.
    by_app: RwLock<HashMap<String, HashMap<String, Kept>>>,
    loaded: OnceCell<()>,
    saved_at: RwLock<Option<DateTime<Utc>>>,
}

#[derive(Clone, Default)]
pub struct Counts(Arc<Inner>);

impl Counts {
    /// Reads what's stored, the first time.
    pub async fn load(&self, db: &DatabaseConnection) -> ApiResult<()> {
        let read = || async {
            let rows = app_count::Entity::find().all(db).await?;
            let mut m = self.0.by_app.write().unwrap();
            for row in rows {
                m.entry(row.app.clone()).or_default().insert(row.node.clone(), Kept { row, unsaved: false });
            }
            ApiResult::Ok(())
        };
        self.0.loaded.get_or_try_init(read).await.map(|_| ())
    }

    /// Adds what `node` counted since its last report.
    pub fn add(&self, node: &str, run: &str, apps: &[AppReport], now: DateTime<Utc>) {
        let mut m = self.0.by_app.write().unwrap();
        for a in apps {
            // Most apps sleep: nothing to look up a second time for them.
            let known = m.get_mut(&a.name).and_then(|nodes| nodes.get_mut(node));
            match known {
                Some(k) => k.unsaved |= count(&mut k.row, run, a, now),
                None if a.requests + a.starts + a.crashes + a.early_stops == 0 => {}
                None => {
                    let mut row = empty(&a.name, node);
                    count(&mut row, run, a, now);
                    m.entry(a.name.clone()).or_default().insert(node.to_string(), Kept { row, unsaved: true });
                }
            }
        }
    }

    pub fn of(&self, app: &str) -> Counted {
        let m = self.0.by_app.read().unwrap();
        let mut c = Counted::default();
        for Kept { row, .. } in m.get(app).into_iter().flat_map(|nodes| nodes.values()) {
            c.requests += row.requests as u64;
            c.starts += row.starts as u64;
            c.crashes += row.crashes as u64;
            c.early_stops += row.early_stops as u64;
            c.last_request_at = c.last_request_at.max(row.last_request_at);
        }
        c
    }

    /// Stores what changed, if it's time to or `at_once`.
    pub async fn save(&self, db: &DatabaseConnection, now: DateTime<Utc>, at_once: bool) -> ApiResult<()> {
        {
            let mut at = self.0.saved_at.write().unwrap();
            if !at_once && at.is_some_and(|t| (now - t).num_seconds() < SAVE_EVERY_SECS) {
                return Ok(());
            }
            *at = Some(now);
        }
        let mut rows: Vec<app_count::Model> = Vec::new();
        for k in self.0.by_app.write().unwrap().values_mut().flat_map(|nodes| nodes.values_mut()) {
            if std::mem::take(&mut k.unsaved) {
                rows.push(k.row.clone());
            }
        }
        if rows.is_empty() {
            return Ok(());
        }
        let stored = self.store(db, &rows).await;
        if stored.is_err() {
            // With the next ones.
            let mut m = self.0.by_app.write().unwrap();
            for r in &rows {
                if let Some(k) = m.get_mut(&r.app).and_then(|nodes| nodes.get_mut(&r.node)) {
                    k.unsaved = true;
                }
            }
        }
        stored
    }

    async fn store(&self, db: &DatabaseConnection, rows: &[app_count::Model]) -> ApiResult<()> {
        use app_count::Column::*;
        // Not those of an app that was deleted meanwhile.
        let mut there: HashSet<String> = HashSet::new();
        for some in rows.chunks(1000) {
            let named = app::Column::Name.is_in(some.iter().map(|r| r.app.as_str()));
            there.extend(app::Entity::find().filter(named).all(db).await?.into_iter().map(|a| a.name));
        }
        let (keep, gone): (Vec<_>, Vec<_>) = rows.iter().partition(|r| there.contains(&r.app));
        // SQLite allows ~32k bound values per statement.
        for some in keep.chunks(1000) {
            let columns = [Requests, Starts, Crashes, EarlyStops, LastRequestAt, Run, RunRequests, RunStarts, RunCrashes, RunEarlyStops];
            let replace = OnConflict::columns([App, Node]).update_columns(columns).to_owned();
            let some = some.iter().map(|r| (*r).clone().into_active_model().reset_all());
            app_count::Entity::insert_many(some).on_conflict(replace).exec_without_returning(db).await?;
        }
        let mut m = self.0.by_app.write().unwrap();
        for r in gone {
            m.remove(&r.app);
        }
        Ok(())
    }
}

fn empty(app: &str, node: &str) -> app_count::Model {
    app_count::Model {
        app: app.into(),
        node: node.into(),
        requests: 0,
        starts: 0,
        crashes: 0,
        early_stops: 0,
        last_request_at: None,
        run: String::new(),
        run_requests: 0,
        run_starts: 0,
        run_crashes: 0,
        run_early_stops: 0,
    }
}

/// Adds a report to a row. True if that changed it.
fn count(row: &mut app_count::Model, run: &str, a: &AppReport, now: DateTime<Utc>) -> bool {
    let said = [a.requests as i64, a.starts as i64, a.crashes as i64, a.early_stops as i64];
    let before = [row.run_requests, row.run_starts, row.run_crashes, row.run_early_stops];
    if row.run == run && before == said {
        return false;
    }
    let from_minutes = row.run == FROM_MINUTES;
    // Older nodes don't say which run it is: one that counted less started
    // again.
    let same = row.run == run && said.iter().zip(before).all(|(s, b)| *s >= b);
    let totals = [&mut row.requests, &mut row.starts, &mut row.crashes, &mut row.early_stops];
    for ((total, said), before) in totals.into_iter().zip(said).zip(before) {
        *total = match same {
            true => *total + said - before,
            false if from_minutes && run.is_empty() => said.max(*total),
            false => *total + said,
        };
    }
    if said[0] > if same { before[0] } else { 0 } {
        let at = now.timestamp_millis() - a.idle_secs as i64 * 1000;
        row.last_request_at = row.last_request_at.max(Some(at));
    }
    row.run = run.into();
    [row.run_requests, row.run_starts, row.run_crashes, row.run_early_stops] = said;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(requests: u64, starts: u64) -> AppReport {
        let a = serde_json::json!({ "name": "shop", "state": "idle", "in_flight": 0, "idle_secs": 5,
            "requests": requests, "starts": starts, "crashes": 0 });
        serde_json::from_value(a).unwrap()
    }

    fn total(c: &Counts) -> (u64, u64) {
        let c = c.of("shop");
        (c.requests, c.starts)
    }

    #[test]
    fn a_node_that_starts_again_is_added() {
        let (c, now) = (Counts::default(), Utc::now());
        c.add("a", "r1", &[said(10, 1)], now);
        c.add("a", "r1", &[said(12, 2)], now);
        assert_eq!(total(&c), (12, 2));
        c.add("a", "r2", &[said(0, 0)], now);
        assert_eq!(total(&c), (12, 2), "started again");
        c.add("a", "r2", &[said(20, 1)], now);
        assert_eq!(total(&c), (32, 3));
        c.add("a", "r3", &[said(25, 1)], now);
        assert_eq!(total(&c), (57, 4), "more than the run before, but another run");
        c.add("b", "r1", &[said(3, 1)], now);
        assert_eq!(total(&c), (60, 5), "every node counts");
    }

    #[test]
    fn older_nodes_start_again_when_they_count_less() {
        let (c, now) = (Counts::default(), Utc::now());
        c.add("a", "", &[said(10, 1)], now);
        c.add("a", "", &[said(2, 1)], now);
        assert_eq!(total(&c), (12, 2));
        c.add("a", "r1", &[said(4, 1)], now);
        assert_eq!(total(&c), (16, 3), "updated to one that says its run");
    }

    #[test]
    fn what_the_stored_minutes_say_isnt_counted_twice() {
        let now = Utc::now();
        let from_minutes = |requests| {
            let c = Counts::default();
            let row = app_count::Model { requests, run: FROM_MINUTES.into(), ..empty("shop", "a") };
            c.0.by_app.write().unwrap().entry("shop".into()).or_default().insert("a".into(), Kept { row, unsaved: false });
            c
        };
        let c = from_minutes(100);
        c.add("a", "", &[said(40, 1)], now);
        assert_eq!(total(&c), (100, 1), "the older node's are in the minutes");
        c.add("a", "", &[said(41, 1)], now);
        assert_eq!(total(&c), (101, 1));
        c.add("a", "r1", &[said(1, 1)], now);
        assert_eq!(total(&c), (102, 2));

        let c = from_minutes(100);
        c.add("a", "", &[said(500, 1)], now);
        assert_eq!(total(&c), (500, 1), "it ran for longer than minutes are kept");
        let c = from_minutes(100);
        c.add("a", "r1", &[said(3, 1)], now);
        assert_eq!(total(&c), (103, 1), "a new node counts from 0");
    }

    #[test]
    fn the_last_request_is_known_after_a_restart() {
        let (c, now) = (Counts::default(), Utc::now());
        c.add("a", "r1", &[said(1, 1)], now);
        let at = c.of("shop").last_request_at;
        assert_eq!(at, Some(now.timestamp_millis() - 5000));
        c.add("a", "r2", &[said(0, 0)], now + chrono::Duration::hours(1));
        assert_eq!(c.of("shop").last_request_at, at);
    }
}
