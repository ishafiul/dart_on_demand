//! Several nodes in one process, sharing a directory as their bucket.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use store::blob::{BlobStore, FsStore};

use super::owner::{node_key, NodeLease};
use super::*;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tmp(name: &str) -> Dir {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("kv-test-{}-{name}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    Dir(d)
}

fn bucket(d: &Dir) -> Arc<dyn BlobStore> {
    Arc::new(FsStore::open(&d.0.join("bucket")).unwrap())
}

fn node(d: &Dir, store: &Arc<dyn BlobStore>, id: &str, durability: Durability, addr: Option<String>) -> Arc<Kv> {
    limited(d, store, id, durability, addr, None)
}

fn limited(
    d: &Dir,
    store: &Arc<dyn BlobStore>,
    id: &str,
    durability: Durability,
    addr: Option<String>,
    write_limit: Option<u64>,
) -> Arc<Kv> {
    sized(d, store, id, durability, addr, write_limit, (None, None))
}

fn sized(
    d: &Dir,
    store: &Arc<dyn BlobStore>,
    id: &str,
    durability: Durability,
    addr: Option<String>,
    write_limit: Option<u64>,
    (store_limit, app_limit): (Option<u64>, Option<u64>),
) -> Arc<Kv> {
    Kv::open(
        KvConfig {
            dir: d.0.join(id),
            node: id.into(),
            addr,
            link: crate::link::Link::by_hand(Some("secret".into())),
            durability,
            release_after: Duration::from_secs(3600),
            write_limit,
            store_limit,
            app_limit,
        },
        store.clone(),
    )
    .unwrap()
}

fn put(kv: &Kv, key: &str, value: &str) {
    kv.call("shop", "CACHE", Action::Put(key.into(), value.into(), None), false).unwrap();
}

fn get(kv: &Kv, key: &str) -> Option<String> {
    match kv.call("shop", "CACHE", Action::Get(key.into()), false).unwrap() {
        Outcome::Value(v) => v.map(|e| String::from_utf8(e.value).unwrap()),
        o => panic!("{o:?}"),
    }
}

fn names(kv: &Kv) -> Vec<String> {
    match kv.call("shop", "CACHE", Action::List { prefix: String::new(), cursor: None, limit: 1000 }, false).unwrap() {
        Outcome::Page(p) => p.keys.into_iter().map(|k| k.name).collect(),
        o => panic!("{o:?}"),
    }
}

/// What other nodes see once `id` has been gone for a lease.
fn dead(store: &Arc<dyn BlobStore>, kv: &Kv) {
    kv.lease.stop();
    let rec = NodeLease { node: kv.node().into(), addr: None, expires_at: 1 };
    store.put(&node_key(kv.node()), &serde_json::to_vec(&rec).unwrap()).unwrap();
}

#[test]
fn reads_writes_and_ships_to_the_bucket() {
    let d = tmp("basic");
    let store = bucket(&d);
    let a = node(&d, &store, "a", Durability::Bucket, None);
    assert_eq!(get(&a, "k"), None);
    put(&a, "k", "1");
    put(&a, "k", "2");
    put(&a, "user:1", "x");
    assert_eq!(get(&a, "k").as_deref(), Some("2"));
    assert_eq!(names(&a), ["k", "user:1"]);
    a.call("shop", "CACHE", Action::Delete("k".into()), false).unwrap();
    assert_eq!(get(&a, "k"), None);
    // Durability::Bucket: every acknowledged write is already a segment.
    let logs = store.children("kv/cells/shop/CACHE/log/").unwrap();
    assert_eq!(logs.len(), 4, "{logs:?}");
    let o = owner::read(&*store, "kv/cells/shop/CACHE/").unwrap().unwrap().0;
    assert_eq!((o.node.as_str(), o.epoch), ("a", 1));
    // Limits.
    let big = Action::Put("v".into(), vec![0; MAX_VALUE + 1], None);
    assert_eq!(a.call("shop", "CACHE", big, false).unwrap_err().status, 413);
    assert_eq!(a.call("shop", "CACHE", Action::Get(String::new()), false).unwrap_err().status, 400);
}

#[test]
fn another_node_rebuilds_from_the_bucket() {
    let d = tmp("rebuild");
    let store = bucket(&d);
    let a = node(&d, &store, "a", Durability::Local, None);
    for i in 0..50 {
        put(&a, &format!("k{i:02}"), &format!("v{i}"));
    }
    a.call("shop", "CACHE", Action::Put("ttl".into(), b"t".to_vec(), Some(Duration::from_secs(60))), false).unwrap();
    // A clean stop: everything shipped, the cell let go.
    a.close_all();
    assert_eq!(owner::read(&*store, "kv/cells/shop/CACHE/").unwrap().unwrap().0.node, "");
    let b = node(&d, &store, "b", Durability::Local, None);
    assert_eq!(get(&b, "k07").as_deref(), Some("v7"));
    assert_eq!(names(&b).len(), 51);
    match b.call("shop", "CACHE", Action::Get("ttl".into()), false).unwrap() {
        Outcome::Value(Some(e)) => assert!(e.expires_at.unwrap() > now_ms() + 50_000),
        o => panic!("{o:?}"),
    }
    let o = owner::read(&*store, "kv/cells/shop/CACHE/").unwrap().unwrap().0;
    assert_eq!((o.node.as_str(), o.epoch), ("b", 2));
}

#[test]
fn takes_over_from_a_dead_node_and_fences_it() {
    let d = tmp("takeover");
    let store = bucket(&d);
    let a = node(&d, &store, "a", Durability::Bucket, None);
    put(&a, "before", "1");
    dead(&store, &a);
    // The dead node no longer answers, even reads.
    assert_eq!(a.call("shop", "CACHE", Action::Get("before".into()), false).unwrap_err().status, 503);
    let b = node(&d, &store, "b", Durability::Bucket, None);
    assert_eq!(get(&b, "before").as_deref(), Some("1"));
    put(&b, "after", "2");
    let o = owner::read(&*store, "kv/cells/shop/CACHE/").unwrap().unwrap().0;
    assert_eq!((o.node.as_str(), o.epoch), ("b", 2));

    // A segment the old owner uploads late (it didn't know): ignored.
    let late = log::LogName { first: 2, last: 2, epoch: 1 };
    let mut ops = Vec::new();
    log::encode_ops(&[Op::Put(b"zombie".to_vec(), 0, b"!".to_vec())], &mut ops);
    store.put(&late.key("kv/cells/shop/CACHE/"), &Segment::encode(false, 1, 2, 2, &ops)).unwrap();
    b.close_all();
    let c = node(&d, &store, "c", Durability::Bucket, None);
    assert_eq!(get(&c, "zombie"), None);
    assert_eq!(get(&c, "after").as_deref(), Some("2"));
}

#[test]
fn snapshots_replace_old_logs() {
    let d = tmp("snap");
    let store = bucket(&d);
    let a = node(&d, &store, "a", Durability::Bucket, None);
    // One write at a time: one segment each.
    for i in 0..530 {
        put(&a, &format!("k{}", i % 40), &format!("{i}"));
    }
    a.call("shop", "CACHE", Action::Delete("k0".into()), false).unwrap();
    let wait = std::time::Instant::now();
    while store.children("kv/cells/shop/CACHE/snap/").unwrap().is_empty() {
        assert!(wait.elapsed() < Duration::from_secs(5), "no snapshot");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(200));
    let logs = store.children("kv/cells/shop/CACHE/log/").unwrap();
    assert!(logs.len() < 40, "{} logs left", logs.len());
    a.close_all();
    let b = node(&d, &store, "b", Durability::Bucket, None);
    assert_eq!(names(&b).len(), 39);
    assert_eq!(get(&b, "k1").as_deref(), Some("521"));
    assert_eq!(get(&b, "k0"), None);
}

#[test]
fn many_writers_share_commits() {
    let d = tmp("batch");
    let store = bucket(&d);
    let a = node(&d, &store, "a", Durability::Bucket, None);
    let threads: Vec<_> = (0..8)
        .map(|t| {
            let a = a.clone();
            std::thread::spawn(move || {
                for i in 0..40 {
                    put(&a, &format!("{t}:{i}"), "v");
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(names(&a).len(), 320);
    a.close_all();
    let b = node(&d, &store, "b", Durability::Bucket, None);
    assert_eq!(names(&b).len(), 320);
}

#[test]
fn going_offline_keeps_the_data() {
    let d = tmp("offline");
    let store = bucket(&d);
    let (a, b) = (node(&d, &store, "a", Durability::Local, None), node(&d, &store, "b", Durability::Local, None));
    put(&a, "k", "v");
    a.rest("shop");
    // Let go, so any node has it when the app is back.
    assert_eq!(owner::read(&*store, "kv/cells/shop/CACHE/").unwrap().unwrap().0.node, "");
    assert_eq!(get(&b, "k").as_deref(), Some("v"));
}

#[test]
fn an_old_copy_never_passes_for_a_new_store() {
    let d = tmp("reborn");
    let store = bucket(&d);
    // Given a node with a copy, that is down while the data is deleted
    let a = node(&d, &store, "a", Durability::Bucket, None);
    put(&a, "old", "1");
    a.close_all();
    log::erase(&*store, "shop").unwrap();
    // And the app stores as much again, from another node
    let b = node(&d, &store, "b", Durability::Bucket, None);
    put(&b, "new", "2");
    b.close_all();
    // When the first node has the store again, then nothing old is in it
    assert_eq!(names(&a), ["new"]);
}

#[test]
fn removing_an_app_deletes_its_data() {
    let d = tmp("remove");
    let store = bucket(&d);
    let a = node(&d, &store, "a", Durability::Bucket, None);
    put(&a, "k", "v");
    assert_eq!(a.local_apps(), ["shop"]);
    a.remove_app("shop").unwrap();
    assert!(store.children("kv/cells/").unwrap().is_empty());
    assert!(a.local_apps().is_empty());
    assert_eq!(get(&a, "k"), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn forwards_to_the_owner() {
    let d = tmp("peer");
    let store = bucket(&d);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let (a, b) = tokio::task::spawn_blocking({
        let store = store.clone();
        let d0 = d.0.clone();
        move || {
            let d = Dir(d0);
            let a = node(&d, &store, "a", Durability::Bucket, Some(addr));
            let b = node(&d, &store, "b", Durability::Bucket, None);
            std::mem::forget(d);
            (a, b)
        }
    })
    .await
    .unwrap();
    tokio::spawn(peer::serve(listener, a.clone(), None, "secret".into()));
    let (a2, b2) = (a.clone(), b.clone());
    tokio::task::spawn_blocking(move || {
        put(&a2, "k", "from a");
        // b doesn't own it: it asks a.
        assert_eq!(get(&b2, "k").as_deref(), Some("from a"));
        put(&b2, "k", "from b");
        b2.call("shop", "CACHE", Action::Put("t".into(), b"x".to_vec(), Some(Duration::from_secs(30))), false).unwrap();
        assert_eq!(get(&a2, "k").as_deref(), Some("from b"));
        assert_eq!(names(&b2), ["k", "t"]);
        match b2.call("shop", "CACHE", Action::Get("t".into()), false).unwrap() {
            Outcome::Value(Some(e)) => assert!(e.expires_at.is_some()),
            o => panic!("{o:?}"),
        }
        assert_eq!(b2.call("shop", "CACHE", Action::Put("v".into(), vec![0; MAX_VALUE + 1], None), false).unwrap_err().status, 413);
        assert_eq!(owner::read(&*b2.store, "kv/cells/shop/CACHE/").unwrap().unwrap().0.node, "a");
        // Wrong token: refused.
        let bad = crate::link::Link::by_hand(Some("nope".into()));
        let addr = a2.cfg.addr.clone().unwrap();
        assert_eq!(peer::call(&bad, &addr, "shop", "CACHE", &Action::Get("k".into())).unwrap_err().status, 401);
    })
    .await
    .unwrap();
}

#[test]
fn months_in_utc() {
    // 2026-11-30T23:59:59Z and a second later.
    assert_eq!(month(1_796_083_199_000), "2026-11");
    assert_eq!(month(1_796_083_200_000), "2026-12");
    assert_eq!(next_month(1_796_083_199_000), "2026-12-01");
    assert_eq!(next_month(1_798_761_600_000), "2027-02-01"); // 2027-01-01
    assert_eq!(month(951_782_400_000), "2000-02"); // 2000-02-29, a leap day
    assert_eq!(month(0), "1970-01");
}

#[test]
fn limits_writes_per_app_per_month() {
    let d = tmp("limit");
    let store = bucket(&d);
    let a = limited(&d, &store, "a", Durability::Bucket, None, Some(5));
    let w = |kv: &Kv, binding: &str, k: &str| kv.call("shop", binding, Action::Put(k.into(), b"v".to_vec(), None), false);
    // Five writes over two bindings: the app's total.
    for k in ["1", "2", "3"] {
        w(&a, "CACHE", k).unwrap();
    }
    w(&a, "NOTES", "1").unwrap();
    a.call("shop", "NOTES", Action::Delete("1".into()), false).unwrap();
    let e = w(&a, "CACHE", "4").unwrap_err();
    assert_eq!(e.status, 429, "{e}");
    assert!(e.msg.contains("5 kv writes"), "{}", e.msg);
    assert_eq!(a.call("shop", "NOTES", Action::Delete("x".into()), false).unwrap_err().status, 429);
    // Reads still work; other apps aren't affected.
    assert_eq!(get(&a, "2").as_deref(), Some("v"));
    a.call("blog", "CACHE", Action::Put("k".into(), b"v".to_vec(), None), false).unwrap();

    // The count moves with the cells: another node rebuilds them from the
    // bucket and knows they're used up.
    a.close_all();
    let b = limited(&d, &store, "b", Durability::Bucket, None, Some(5));
    b.declare("shop", &["CACHE".into(), "NOTES".into()]);
    assert_eq!(get(&b, "1").as_deref(), Some("v"));
    assert_eq!(b.writes("shop", &month(now_ms())), 5);
    assert_eq!(w(&b, "CACHE", "4").unwrap_err().status, 429);
}

#[test]
fn closed_cells_are_dropped_from_memory_but_still_counted() {
    // Given an app that wrote to one of many cells, all closed since
    let d = tmp("unused");
    let store = bucket(&d);
    let a = limited(&d, &store, "a", Durability::Bucket, None, Some(3));
    a.declare("shop", &["CACHE".into()]);
    let w = |binding: &str| a.call("shop", binding, Action::Put("k".into(), b"v".to_vec(), None), false);
    w("CACHE").unwrap();
    w("CACHE").unwrap();
    for i in 0..20 {
        a.call("shop", &format!("N{i}"), Action::Get("k".into()), false).unwrap();
        a.let_go("shop", &format!("N{i}"));
    }
    a.let_go("shop", "CACHE");
    w("OPEN").unwrap();
    assert_eq!(a.slots.lock().unwrap().len(), 22);
    // When the unused are dropped
    a.drop_unused(now_ms());
    // Then the open one stays, and the writes of the others still count
    assert_eq!(a.slots.lock().unwrap().len(), 1);
    assert_eq!(a.known_writes("shop", &month(now_ms()), false), 3);
    assert_eq!(w("CACHE").unwrap_err().status, 429);
    // And a dropped cell opens again with what it had
    assert_eq!(get(&a, "k").as_deref(), Some("v"));
    assert_eq!(a.known_writes("shop", &month(now_ms()), false), 3, "not counted twice");
}

/// A "node" that takes each request and hangs up without answering, as a
/// node does when it dies mid-request. Counts the connections it got.
fn black_hole() -> (String, Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::Read;
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", l.local_addr().unwrap());
    let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let s = seen.clone();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            s.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut c = c;
            let _ = c.read(&mut [0; 4096]);
            drop(c);
        }
    });
    (addr, seen)
}

#[test]
fn forwarded_writes_are_not_sent_twice() {
    let client = crate::link::Link::by_hand(Some("secret".into()));
    let write = Action::Put("k".into(), b"v".to_vec(), None);
    let read = Action::Get("k".into());

    // Nobody listening: the request surely didn't arrive, so it may go again.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let nobody = format!("http://{free}");
    assert_eq!(peer::call(&client, &nobody, "shop", "CACHE", &write).unwrap_err().status, MOVED);

    // It arrived and the node hung up: the write may have been saved.
    let (addr, seen) = black_hole();
    let e = peer::call(&client, &addr, "shop", "CACHE", &write).unwrap_err();
    assert_eq!(e.status, 503, "{e}");
    assert!(e.msg.contains("may or may not have been saved"), "{}", e.msg);
    // A read changes nothing: it may go again.
    assert_eq!(peer::call(&client, &addr, "shop", "CACHE", &read).unwrap_err().status, MOVED);

    // Through a node: the owner's lease is alive, so b forwards to it.
    let d = tmp("at-most-once");
    let store = bucket(&d);
    let a = node(&d, &store, "a", Durability::Bucket, Some(addr.clone()));
    put(&a, "k", "1");
    let b = node(&d, &store, "b", Durability::Bucket, None);
    let before = seen.load(std::sync::atomic::Ordering::SeqCst);
    let e = b.call("shop", "CACHE", Action::Put("k".into(), b"2".to_vec(), None), false).unwrap_err();
    assert_eq!(e.status, 503, "{e}");
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst) - before, 1, "the write was sent once");
    // Reads are tried again (and fail here: the owner never answers).
    let before = seen.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(b.call("shop", "CACHE", Action::Get("k".into()), false).unwrap_err().status, 503);
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst) - before, 3, "reads are retried");
    // The real owner still has the old value: nothing was applied twice.
    assert_eq!(get(&a, "k").as_deref(), Some("1"));
}

#[test]
fn a_full_store_takes_no_more_but_still_frees() {
    // Given stores of at most 1000 bytes, and 1500 for the app
    let d = tmp("full");
    let store = bucket(&d);
    let a = sized(&d, &store, "a", Durability::Bucket, None, None, (Some(1000), Some(1500)));
    let set = |kv: &Kv, b: &str, k: &str, n: usize| kv.call("shop", b, Action::Put(k.into(), vec![b'x'; n], None), false);
    set(&a, "CACHE", "a", 599).unwrap();
    // When one more value doesn't fit, then it's refused
    let e = set(&a, "CACHE", "b", 600).unwrap_err();
    assert_eq!(e.status, 507, "{e}");
    // And replacing a value counts what it replaces
    set(&a, "CACHE", "a", 900).unwrap();
    assert_eq!(a.stored("shop"), 901);
    // And another store is refused once the app is full
    set(&a, "OTHER", "a", 500).unwrap();
    assert_eq!(set(&a, "OTHER", "b", 200).unwrap_err().status, 507);
    // And another app has its own room
    a.call("blog", "CACHE", Action::Put("a".into(), vec![b'x'; 900], None), false).unwrap();
    // And deleting makes room
    a.call("shop", "CACHE", Action::Delete("a".into()), false).unwrap();
    set(&a, "OTHER", "b", 200).unwrap();
    assert_eq!(a.stored("shop"), 702);

    // When the node starts again, then what's in stores nobody opened counts
    a.close_all();
    drop(a);
    let a = sized(&d, &store, "a", Durability::Bucket, None, None, (Some(1000), Some(1500)));
    a.declare("shop", &["CACHE".into()]);
    for _ in 0..200 {
        if a.stored("shop") == 702 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(a.stored("shop"), 702);
    // And a node that rebuilds it from the bucket has the same size
    a.close_all();
    let b = sized(&d, &store, "b", Durability::Bucket, None, None, (Some(1000), None));
    b.call("shop", "OTHER", Action::Get("a".into()), false).unwrap();
    assert_eq!(b.stored("shop"), 702);
}

#[test]
fn many_writes_at_once_stay_within_the_store() {
    // Given a store with room for ten values
    let d = tmp("race");
    let store = bucket(&d);
    let a = sized(&d, &store, "a", Durability::Local, None, None, (Some(1000), None));
    // When forty are written at once
    let took: usize = std::thread::scope(|s| {
        let all: Vec<_> = (0..40)
            .map(|i| {
                let a = &a;
                s.spawn(move || a.call("shop", "CACHE", Action::Put(format!("{i:02}"), vec![b'x'; 98], None), false).is_ok())
            })
            .collect();
        all.into_iter().map(|t| t.join().unwrap() as usize).sum()
    });
    // Then ten are kept
    assert_eq!((took, a.stored("shop")), (10, 1000));
}

#[test]
fn a_team_over_its_quota_can_read_and_free_but_not_grow() {
    let d = tmp("held");
    let store = bucket(&d);
    let a = node(&d, &store, "a", Durability::Local, None);
    put(&a, "k", "12345");
    a.hold(vec!["shop".into()], vec![]);
    let write = |v: &str| a.call("shop", "CACHE", Action::Put("k".into(), v.into(), None), false);
    assert!(write("a longer value").unwrap_err().msg.contains("team stores as much as it can"));
    write("1").unwrap();
    assert_eq!(get(&a, "k").as_deref(), Some("1"), "less than before is fine");

    a.hold(vec![], vec!["shop".into()]);
    assert_eq!(write("2").unwrap_err().status, 429);
    assert_eq!(get(&a, "k").as_deref(), Some("1"));
    a.call("other", "CACHE", Action::Put("k".into(), "2".into(), None), false).unwrap();

    a.hold(vec![], vec![]);
    write("a longer value").unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn nodes_connected_by_the_service_share_and_take_over() {
    use crate::link::{Link, LinkConfig, Peer, Peers};
    // Given nodes a and b that know each other, over the encrypted link
    let d = tmp("linked");
    let store = bucket(&d);
    let start = |id: &'static str| {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let link = Link::open(&d.0.join(format!("{id}-data")), LinkConfig { port, address: None }).unwrap();
        let cfg = KvConfig {
            dir: d.0.join(id),
            node: id.into(),
            addr: None,
            link: link.clone(),
            durability: Durability::Bucket,
            release_after: Duration::from_secs(3600),
            write_limit: None,
            store_limit: None,
            app_limit: None,
        };
        let kv = Kv::open(cfg, store.clone()).unwrap();
        let served = kv.clone();
        link.start(move |io| peer::connection(io, served.clone(), None, None, None));
        let key = link.status(id).unwrap().key.unwrap();
        (kv, Peer { name: id.into(), node: id.into(), key, address: Some(format!("127.0.0.1:{port}")) })
    };
    let ((a, pa), (b, pb)) = (start("a"), start("b"));
    let list = |peers: &[&Peer], removed: &[&str]| Peers {
        version: format!("{}{}", peers.len(), removed.len()),
        peers: peers.iter().map(|p| (*p).clone()).collect(),
        removed: removed.iter().map(|r| r.to_string()).collect(),
        share: false,
    };
    let run = |f: Box<dyn FnOnce() + Send>| async { tokio::task::spawn_blocking(f).await.unwrap() };

    // When they aren't connected yet, then a's data is refused to b, not lost
    let (a1, b1) = (a.clone(), b.clone());
    run(Box::new(move || {
        put(&a1, "k", "from a");
        let e = b1.call("shop", "CACHE", Action::Get("k".into()), false).unwrap_err();
        assert!(e.status == 503 && e.msg.contains("Fleet page"), "{e}");
    }))
    .await;
    a.link().set(list(&[&pb], &[]));
    b.link().set(list(&[&pa], &[]));
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Then b reads and writes what a owns
    let (a1, b1) = (a.clone(), b.clone());
    run(Box::new(move || {
        assert_eq!(get(&b1, "k").as_deref(), Some("from a"));
        put(&b1, "k", "from b");
        assert_eq!(get(&a1, "k").as_deref(), Some("from b"));
        assert_eq!(owner::read(&*b1.store, "kv/cells/shop/CACHE/").unwrap().unwrap().0.node, "a");
    }))
    .await;

    // When a is removed while it still runs and renews its lease, then b
    // takes its data over at once, with everything a had answered
    b.link().set(list(&[], &["a"]));
    let (a1, b1) = (a.clone(), b.clone());
    run(Box::new(move || {
        let t0 = Instant::now();
        assert_eq!(get(&b1, "k").as_deref(), Some("from b"));
        assert!(t0.elapsed() < Duration::from_secs(5), "without waiting for a's lease");
        put(&b1, "k", "b's now");
        // And a, told that it was removed, serves no data
        a1.leave();
        assert_eq!(a1.call("shop", "CACHE", Action::Get("k".into()), false).unwrap_err().status, 503);
        assert_eq!(get(&b1, "k").as_deref(), Some("b's now"));
        assert_eq!(owner::read(&*b1.store, "kv/cells/shop/CACHE/").unwrap().unwrap().0.node, "b");
    }))
    .await;
}
