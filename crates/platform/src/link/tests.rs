//! Three nodes in one process, connected as the deploy service does it.

use std::sync::atomic::{AtomicUsize, Ordering};

use bytes::Bytes;
use http_body_util::Full;
use hyper::{Request, Response};

use super::*;

struct Node {
    link: Arc<Link>,
    peer: Peer,
    asked: Arc<AtomicUsize>,
    _dir: Dir,
}

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir(name: &str) -> Dir {
    static N: AtomicUsize = AtomicUsize::new(0);
    Dir(std::env::temp_dir().join(format!("link-{}-{name}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))))
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn node(name: &str) -> Node {
    let (d, port) = (dir(name), free_port());
    let link = Link::open(&d.0, LinkConfig { port, address: None }).unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let n = asked.clone();
    link.start(move |io| {
        let n = n.clone();
        async move {
            let svc = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                if req.uri().path() != "/ping" {
                    n.fetch_add(1, Ordering::SeqCst);
                }
                async { Ok::<_, std::convert::Infallible>(Response::new(Full::new(Bytes::from("here")))) }
            });
            let io = hyper_util::rt::TokioIo::new(io);
            let _ = hyper::server::conn::http1::Builder::new().serve_connection(io, svc).await;
        }
    });
    let key = link.status(name).unwrap().key.unwrap();
    let peer = Peer { name: name.into(), node: format!("id-{name}"), key, address: Some(format!("127.0.0.1:{port}")) };
    Node { link, peer, asked, _dir: d }
}

/// Gives every node the list of the others.
fn connect(nodes: &[&Node]) {
    for n in nodes {
        let peers = nodes.iter().filter(|o| o.peer != n.peer).map(|o| o.peer.clone()).collect();
        n.link.set(Peers { version: "1".into(), peers, removed: vec![], share: false });
    }
}

async fn ask(from: &Node, to: &Node) -> Result<Response<Bytes>, Failed> {
    let addr = from.link.address(&to.peer.node, None).unwrap_or_else(|| format!("{MANAGED}{}", to.peer.node));
    from.link.send(&addr, Request::get("/x").body(Full::default()).unwrap(), Duration::from_secs(5), 100).await
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..200 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("not in 5 s: {what}");
}

fn sees(n: &Node, other: &Node) -> bool {
    n.link.status("x").unwrap().peers.iter().any(|c| c.name == other.peer.name && c.ok)
}

#[tokio::test(flavor = "multi_thread")]
async fn nodes_on_the_list_reach_each_other() {
    // Given two nodes, each with the other on its list
    let (a, b) = (node("a"), node("b"));
    connect(&[&a, &b]);
    // Then both say they reach each other
    until("both reach", || sees(&a, &b) && sees(&b, &a)).await;
    // And a request gets there, over a connection that is used again
    for _ in 0..3 {
        assert_eq!(ask(&a, &b).await.unwrap().body(), "here");
    }
    assert_eq!(b.asked.load(Ordering::SeqCst), 3);
    assert_eq!(a.link.idle.lock().unwrap().values().map(Vec::len).sum::<usize>(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_alone_opens_no_port() {
    let a = node("alone");
    let address = a.peer.address.clone().unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(TcpStream::connect(&address).await.is_err());
    // It opens with the first other node, and closes with the last.
    let b = node("b");
    connect(&[&a, &b]);
    until("the port is open", || std::net::TcpStream::connect(&address).is_ok()).await;
    a.link.set(Peers { version: "2".into(), ..Default::default() });
    until("the port is closed", || std::net::TcpStream::connect(&address).is_err()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn strangers_get_nothing() {
    // Given two nodes, and one that has their keys but isn't on their lists
    let (a, b, stranger) = (node("a"), node("b"), node("stranger"));
    connect(&[&a, &b]);
    until("both reach", || sees(&a, &b) && sees(&b, &a)).await;
    stranger.link.set(Peers { version: "1".into(), peers: vec![b.peer.clone()], removed: vec![], share: false });
    // Then its request isn't even sent
    let e = ask(&stranger, &b).await.unwrap_err();
    assert!(!e.reached && e.why.contains("doesn't know this node's key"), "{e:?}");
    // And plain HTTP, or TLS without a key, gets no answer
    use tokio::io::AsyncReadExt;
    let mut tcp = TcpStream::connect(b.peer.address.as_deref().unwrap()).await.unwrap();
    tcp.write_all(b"GET /x HTTP/1.1\r\nhost: b\r\n\r\n").await.unwrap();
    let mut got = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(8), tcp.read_to_end(&mut got)).await.expect("it closes");
    assert!(!got.starts_with(b"HTTP"), "{got:?}");
    assert_eq!(b.asked.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_must_prove_it_is_the_one_asked() {
    // Given a list that has another key for b than b's own
    let (a, b, c) = (node("a"), node("b"), node("c"));
    connect(&[&a, &b]);
    until("both reach", || sees(&a, &b) && sees(&b, &a)).await;
    let other = Peer { key: c.peer.key.clone(), ..b.peer.clone() };
    a.link.set(Peers { version: "2".into(), peers: vec![other], removed: vec![], share: false });
    // Then nothing is sent to it
    let e = ask(&a, &b).await.unwrap_err();
    assert!(!e.reached && e.why.contains("didn't prove"), "{e:?}");
    assert_eq!(b.asked.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_node_is_cut_off_at_once() {
    // Given two connected nodes with a connection in use, and the same
    // connection as a raw stream
    let (a, b) = (node("a"), node("b"));
    connect(&[&a, &b]);
    until("both reach", || sees(&a, &b) && sees(&b, &a)).await;
    ask(&b, &a).await.unwrap();
    // When a hears that b was removed (and b hears nothing)
    a.link.set(Peers { version: "2".into(), peers: vec![], removed: vec![b.peer.node.clone()], share: false });
    // Then b's connections are of no use any more, and it gets no new one
    tokio::time::sleep(Duration::from_millis(100)).await;
    let before = a.asked.load(Ordering::SeqCst);
    assert!(ask(&b, &a).await.is_err());
    assert_eq!(a.asked.load(Ordering::SeqCst), before);
    assert!(a.link.removed(&b.peer.node));
    assert_eq!(a.link.address(&b.peer.node, Some("http://127.0.0.1:1")), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_key_and_the_list_survive_a_restart() {
    let (a, b) = (node("a"), node("b"));
    connect(&[&a, &b]);
    let again = Link::open(&a._dir.0, LinkConfig { port: 1, address: None }).unwrap();
    assert_eq!(again.status("x").unwrap().key, a.link.status("x").unwrap().key);
    assert_eq!(again.version(), "1");
    assert_eq!(again.peer(&b.peer.node), Some(b.peer.clone()));
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(a._dir.0.join("peer-key")).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}
