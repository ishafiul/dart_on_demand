//! Keeps the platform told of every app's `[[cron]]` jobs and `[[queue]]`s,
//! as its live version's settings have them. When they run is the work of
//! `platform::cron` and `platform::queue`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use super::Node;
use crate::platform::objects::Deliver;
use crate::telemetry::log::{log, Event};

/// How soon a deploy's schedules count. The catalog answers from memory (or
/// from small local files), so looking often costs next to nothing.
const EVERY: Duration = Duration::from_secs(2);
/// Between tries for an app whose jobs couldn't be scheduled.
const RETRY: Duration = Duration::from_secs(10);

pub async fn follow(node: Arc<Node>) {
    let objects = node.supervisor.platform.objects.clone();
    let deliver = super::objects::Delivery(Arc::downgrade(&node));
    // The settings each app's jobs were last taken from.
    let mut known: HashMap<String, String> = HashMap::new();
    let mut failed: HashMap<String, (tokio::time::Instant, String)> = HashMap::new();
    loop {
        // A paused node runs none, so it schedules none either.
        if deliver.ready() {
            let (catalog, defaults) = (node.apps.catalog.clone(), node.cfg.default_limits.clone());
            let now = tokio::task::spawn_blocking(move || catalog.all_settings()).await.unwrap_or_default();
            known.retain(|app, _| {
                let live = now.contains_key(app);
                if !live {
                    objects.forget_crons(app);
                    objects.forget_queues(app);
                }
                live
            });
            failed.retain(|app, _| now.contains_key(app));
            for (app, text) in now {
                if known.get(&app) == Some(&text) || failed.get(&app).is_some_and(|(at, _)| at.elapsed() < RETRY) {
                    continue;
                }
                let set = match store::settings::parse_settings(&text, &defaults) {
                    Ok(s) => {
                        // Twice the same job on the same data would be one too many.
                        let jobs = if node.apps.catalog.is_preview(&app) { Vec::new() } else { s.cron };
                        objects.set_crons(&app, jobs).await.and(objects.set_queues(&app, s.queue).await)
                    }
                    // Said when the app starts, too; until then its jobs stay.
                    Err(e) => Err(format!("cron and queues: its settings can't be read: {e}")),
                };
                match set {
                    Ok(()) => {
                        failed.remove(&app);
                        known.insert(app, text);
                    }
                    Err(e) => {
                        if failed.get(&app).is_none_or(|(_, last)| *last != e) {
                            log(Event::Warn, &app, &e);
                        }
                        failed.insert(app, (tokio::time::Instant::now(), e));
                    }
                }
            }
        }
        tokio::time::sleep(EVERY).await;
    }
}
