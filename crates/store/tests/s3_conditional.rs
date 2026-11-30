//! Conditional writes on a real S3-compatible server. Needs the bucket from
//! `.env` (RustFS in compose.yaml):
//!
//!     set -a; . ./.env; set +a
//!     cargo test -p store --test s3_conditional -- --ignored

use store::blob::{BlobStore, S3Store};

#[test]
#[ignore]
fn one_writer_wins() {
    let s = S3Store::from_env("dod-cas-test").unwrap();
    s.prepare().unwrap();
    let key = format!("cas/{}.json", std::process::id());
    let t = s.put_if(&key, b"a", None).unwrap().expect("create when missing");
    assert_eq!(s.put_if(&key, b"b", None).unwrap(), None, "create when present must fail");
    assert_eq!(s.put_if(&key, b"b", Some("\"nope\"")).unwrap(), None, "stale tag must fail");
    let (data, tag) = s.get_tagged(&key).unwrap().unwrap();
    assert_eq!((data.as_slice(), tag.as_str()), (&b"a"[..], t.as_str()));
    let t2 = s.put_if(&key, b"b", Some(&t)).unwrap().expect("matching tag");
    assert_eq!(s.put_if(&key, b"c", Some(&t)).unwrap(), None, "old tag after a write must fail");
    assert_eq!(s.get_tagged(&key).unwrap().unwrap(), (b"b".to_vec(), t2));

    // Racing creators: exactly one wins.
    let key2 = format!("cas/{}-race.json", std::process::id());
    let s = std::sync::Arc::new(s);
    let wins: usize = (0..16)
        .map(|i| {
            let (s, k) = (s.clone(), key2.clone());
            std::thread::spawn(move || s.put_if(&k, format!("{i}").as_bytes(), None).unwrap().is_some() as usize)
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().unwrap())
        .sum();
    assert_eq!(wins, 1);

    // Batch delete.
    let many: Vec<String> = (0..1200).map(|i| format!("cas/{}-many/{i:04}", std::process::id())).collect();
    for k in many.iter().step_by(97) {
        s.put(k, b"x").unwrap();
    }
    s.delete_many(&[many.clone(), vec![key, key2]].concat()).unwrap();
    assert!(s.children(&format!("cas/{}-many/", std::process::id())).unwrap().is_empty());
    assert!(s.children("cas/").unwrap().iter().all(|n| !n.starts_with(&std::process::id().to_string())));
}
