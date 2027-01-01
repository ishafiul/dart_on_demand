//! Changes to an app's data that people make from outside it ([`Task`]):
//! done here, or on the node that owns the data. The app's limits hold as
//! for its own writes.

use std::time::Duration;

use futures_util::StreamExt;
use serde_json::json;
use store::work::{Done, Put, Task, UNKNOWN};

use super::kv::{Action, KvError, MIN_TTL};
use super::objects::ObjResp;
use super::Platform;

/// Keys written side by side: they share trips to the bucket.
const AT_ONCE: usize = 32;

fn answered(r: ObjResp) -> Done {
    Done { status: r.status, body: serde_json::from_slice(&r.body).unwrap_or_default() }
}

impl Platform {
    pub async fn work(&self, app: &str, task: serde_json::Value) -> Done {
        let done = match serde_json::from_value(task) {
            Ok(Task::KvPut { binding, entries }) => self.put_keys(app, &binding, entries).await,
            Ok(Task::KvDelete { binding, key }) => self.kv_change(app, &binding, Action::Delete(key)).await.map(|_| json!({})),
            Ok(Task::QueueSend { queue, body, delay }) => {
                let messages = json!({ "messages": [{ "body": body, "delay": delay }] });
                return answered(self.objects.send_queue(app, &queue, messages.to_string().as_bytes()).await);
            }
            Ok(Task::QueueEdit { queue, edit }) => return answered(self.objects.change_queue(app, &queue, &edit).await),
            Ok(Task::CronEdit { job, edit }) => return answered(self.objects.change_cron(app, &job, edit).await),
            // The runtime's, which has the processes.
            Ok(Task::Check { .. }) | Err(_) => return Done::error(UNKNOWN, "this node doesn't know how to do that: update it"),
        };
        match done {
            Ok(body) => Done::ok(body),
            Err(e) => Done::error(e.status, e.msg),
        }
    }

    async fn put_keys(&self, app: &str, binding: &str, entries: Vec<Put>) -> Result<serde_json::Value, KvError> {
        let all = entries.len();
        let writes = entries.into_iter().map(|p| async move {
            let ttl = p.ttl.map(|s| Duration::try_from_secs_f64(s).unwrap_or(MIN_TTL).max(MIN_TTL));
            self.kv_change(app, binding, Action::Put(p.key, p.value, ttl)).await
        });
        let ended: Vec<_> = futures_util::stream::iter(writes).buffer_unordered(AT_ONCE).collect().await;
        let written = ended.iter().filter(|r| r.is_ok()).count();
        match ended.into_iter().find_map(|r| r.err()) {
            None => Ok(json!({ "written": written })),
            Some(e) if all == 1 => Err(e),
            Some(e) => Err(KvError { msg: format!("{written} of {all} keys were written: {}", e.msg), ..e }),
        }
    }

    async fn kv_change(&self, app: &str, binding: &str, action: Action) -> Result<(), KvError> {
        let (kv, app, binding) = (self.kv.clone(), app.to_string(), binding.to_string());
        let done = tokio::task::spawn_blocking(move || kv.call(&app, &binding, action, false)).await;
        done.map_err(|e| KvError::internal(e.to_string()))?.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kv::{Durability, Outcome};
    use crate::PlatformConfig;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_preview_that_shares_uses_its_apps_stores() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let dir = std::path::PathBuf::from("/tmp").join(format!("dod-share-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = PlatformConfig {
            data_dir: dir.join("data"),
            bucket: None,
            kv_bucket: None,
            peer_listen: None,
            peer_url: None,
            peer_token: None,
            link: None,
            kv_durability: Durability::Bucket,
            kv_release: Duration::from_secs(3600),
            kv_write_limit: None,
            kv_store_limit: None,
            kv_app_limit: None,
            queue_limit: None,
        };
        let p = Platform::open(&cfg).unwrap();
        let stores = ["CACHE".to_string()];
        // Given a preview on its app's stores, and one on its own
        for (preview, of) in [("shop-pr-1", Some("shop")), ("shop-pr-2", None)] {
            let path = dir.join(format!("{preview}.sock"));
            let _serving = p.serve(preview, of, &stores, &[], &[], &path).unwrap();
            // When each writes a key
            let mut s = tokio::net::UnixStream::connect(&path).await.unwrap();
            let req = format!("PUT /kv/CACHE/{preview} HTTP/1.1\r\nhost: x\r\nconnection: close\r\ncontent-length: 1\r\n\r\n1");
            s.write_all(req.as_bytes()).await.unwrap();
            let mut answer = String::new();
            s.read_to_string(&mut answer).await.unwrap();
            assert!(answer.starts_with("HTTP/1.1 20"), "{answer}");
        }
        // Then the app has the first one's, and only that
        let has = |app: &str, key: &str| match p.kv.call(app, "CACHE", Action::Get(key.into()), false).unwrap() {
            Outcome::Value(v) => v.is_some(),
            _ => unreachable!(),
        };
        assert!(has("shop", "shop-pr-1") && !has("shop-pr-1", "shop-pr-1"));
        assert!(has("shop-pr-2", "shop-pr-2") && !has("shop", "shop-pr-2"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sets_and_deletes_within_the_apps_limits() {
        let dir = std::env::temp_dir().join(format!("work-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = PlatformConfig {
            data_dir: dir.clone(),
            bucket: None,
            kv_bucket: None,
            peer_listen: None,
            peer_url: None,
            peer_token: None,
            link: None,
            kv_durability: Durability::Bucket,
            kv_release: Duration::from_secs(3600),
            kv_write_limit: Some(41),
            kv_store_limit: None,
            kv_app_limit: None,
            queue_limit: None,
        };
        let p = Platform::open(&cfg).unwrap();
        let put = |keys: Vec<String>, size: usize| {
            let entries = keys.into_iter().map(|key| Put { key, value: vec![0; size], ttl: Some(0.1) }).collect();
            serde_json::to_value(Task::KvPut { binding: "CACHE".into(), entries }).unwrap()
        };
        let r = p.work("shop", put((0..40).map(|n| n.to_string()).collect(), 1)).await;
        assert_eq!(r, Done::ok(json!({ "written": 40 })));
        let get = |k: &str| match p.kv.call("shop", "CACHE", Action::Get(k.into()), false).unwrap() {
            Outcome::Value(v) => v,
            _ => unreachable!(),
        };
        assert!(get("39").unwrap().expires_at.is_some(), "the shortest expiry is 1 s");

        let r = p.work("shop", put(vec!["big".into()], crate::kv::MAX_VALUE + 1)).await;
        assert_eq!(r.status, 413);
        let r = p.work("shop", put(vec!["ok".into(), String::new()], 1)).await;
        assert!(r.status == 400 && r.body["error"].as_str().unwrap().starts_with("1 of 2 keys were written"), "{r:?}");
        let r = p.work("shop", put(vec!["over".into()], 1)).await;
        assert_eq!(r.status, 429, "the app's own monthly limit");
        assert!(get("over").is_none());

        // The month's writes are used up for the app too.
        let delete = serde_json::to_value(Task::KvDelete { binding: "CACHE".into(), key: "1".into() }).unwrap();
        assert_eq!(p.work("shop", delete.clone()).await.status, 429);
        assert_eq!(p.work("blog", delete).await, Done::ok(json!({})), "no such key is fine");
        assert_eq!(p.work("shop", json!({ "do": "make_tea" })).await.status, UNKNOWN);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
