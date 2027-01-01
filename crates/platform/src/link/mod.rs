//! The link between nodes: how a request for data that another node owns gets
//! there. The machines may be at different providers, so everything between
//! them is encrypted, and both sides prove who they are ([`tls`]).
//!
//! Nothing is set by hand: each node makes its own key and reports the public
//! half to the deploy service, which gives every node the list of the others
//! (`GET /v1/node/peers`). Only nodes on that list get in. The list is kept in
//! `RUNTIME_DATA`, so nodes still reach each other while the service is down.
//! When one is removed, the others hear it at once: its connections are cut,
//! and what it owned may be taken over (see `kv::Kv::locate`).
//!
//! The port is open only while there is another node.
//!
//! `RUNTIME_PEER_LISTEN`, `RUNTIME_PEER_URL` and `RUNTIME_PEER_TOKEN` set the
//! older way by hand instead: plain HTTP with a shared token, for a private
//! network.

mod client;
mod tls;

use std::collections::HashMap;
use std::future::Future;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Semaphore};

pub use client::{whole, Body, BodyError, Failed, Kept, Unpassed};
use nodelog::log::{log, Event};
use tls::{Cuttable, Identity};

/// The address of a node on the list: `node://<its kv id>`.
const MANAGED: &str = "node://";
/// What a node says once it took the other one's key.
const ACCEPTED: [u8; 1] = [1];
/// A stranger's handshake may take this long, and this many run at once.
const HANDSHAKE_WITHIN: Duration = Duration::from_secs(5);
const HANDSHAKES: usize = 64;
/// How often this node looks whether it reaches the others.
const CHECK_EVERY: Duration = Duration::from_secs(5);
/// While it doesn't.
const CHECK_AGAIN: Duration = Duration::from_secs(2);
const CHECK_WITHIN: Duration = Duration::from_secs(5);
/// Checks in a row that fail before a node says so in its log.
const LOG_AFTER: u32 = 3;
/// Between tries to open the port.
const LISTEN_AGAIN: Duration = Duration::from_secs(5);

/// What the link needs from the node's settings.
#[derive(Clone, Debug)]
pub struct LinkConfig {
    /// `RUNTIME_PEER_PORT`.
    pub port: u16,
    /// `RUNTIME_PEER_ADDRESS`: how others reach this node, if not at the
    /// address its reports come from.
    pub address: Option<String>,
}

/// Another node, as the deploy service lists it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Peer {
    /// Its name on the Fleet page.
    pub name: String,
    /// Its id in the bucket (`kv::node_id`).
    pub node: String,
    /// Its public key.
    pub key: String,
    /// `203.0.113.7:8091`; None while the service doesn't know it.
    pub address: Option<String>,
}

/// The nodes this one works with.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Peers {
    /// Changes with the list.
    pub version: String,
    pub peers: Vec<Peer>,
    /// Ids of nodes that were removed: what they say they own is free.
    #[serde(default)]
    pub removed: Vec<String>,
    /// This node shares visitors' requests with the others (the main one,
    /// once an admin turned that on).
    #[serde(default)]
    pub share: bool,
}

/// What a node says about its link in its report.
#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub node: String,
    /// Its public key; none when the link is set by hand.
    pub key: Option<String>,
    pub port: u16,
    pub address: Option<String>,
    /// Why the port isn't open, when it should be.
    pub problem: Option<String>,
    pub peers: Vec<Check>,
}

/// Whether this node reached another one the last time it looked.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub error: Option<String>,
    pub ms: Option<u64>,
}

pub struct Link {
    /// None: nodes are connected by hand, or there are no others.
    identity: Option<Identity>,
    cfg: Option<LinkConfig>,
    list: watch::Sender<Arc<Peers>>,
    file: PathBuf,
    /// `RUNTIME_PEER_TOKEN`.
    token: Option<String>,
    idle: Mutex<HashMap<String, Vec<client::Idle>>>,
    checks: Mutex<HashMap<String, Check>>,
    /// Checks that failed in a row.
    failing: Mutex<HashMap<String, u32>>,
    problem: Mutex<Option<String>>,
    /// Runs requests for callers that can't wait themselves.
    runtime: tokio::runtime::Handle,
}

fn runtime() -> tokio::runtime::Handle {
    static OWN: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    tokio::runtime::Handle::try_current().unwrap_or_else(|_| {
        let own = OWN.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().expect("start a runtime")
        });
        own.handle().clone()
    })
}

impl Link {
    fn new(identity: Option<Identity>, cfg: Option<LinkConfig>, token: Option<String>, file: PathBuf, list: Peers) -> Arc<Link> {
        Arc::new(Link {
            identity,
            cfg,
            list: watch::Sender::new(Arc::new(list)),
            file,
            token,
            idle: Default::default(),
            checks: Default::default(),
            failing: Default::default(),
            problem: Default::default(),
            runtime: runtime(),
        })
    }

    /// Nodes connected by hand with a shared token; without one, no others.
    pub fn by_hand(token: Option<String>) -> Arc<Link> {
        Link::new(None, None, token, PathBuf::new(), Peers::default())
    }

    /// With this node's key and the list it last had, both in `dir`.
    pub fn open(dir: &Path, cfg: LinkConfig) -> Result<Arc<Link>, String> {
        let file = dir.join("peers.json");
        let list = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Ok(Link::new(Some(Identity::open(dir)?), Some(cfg), None, file, list))
    }

    /// Whether the deploy service connects this node to the others.
    pub fn managed(&self) -> bool {
        self.identity.is_some()
    }

    /// The version of the list this node has.
    pub fn version(&self) -> String {
        self.list.borrow().version.clone()
    }

    /// Follows the deploy service's list. Nodes that left it are cut off.
    pub fn set(&self, list: Peers) {
        if !self.managed() || **self.list.borrow() == list {
            return;
        }
        let names: Vec<&str> = list.peers.iter().map(|p| p.name.as_str()).collect();
        log(Event::Info, "-", match names.as_slice() {
            [] => "nodes: this is the only one".to_string(),
            n => format!("nodes: connected with {}", n.join(", ")),
        });
        self.checks.lock().unwrap().retain(|node, _| list.peers.iter().any(|p| p.node == *node));
        self.failing.lock().unwrap().retain(|node, _| list.peers.iter().any(|p| p.node == *node));
        let kept = serde_json::to_string(&list).unwrap_or_default();
        let dir = self.file.parent().unwrap_or(Path::new("."));
        if let Err(e) = write_private(dir, &self.file, &kept) {
            log(Event::Warn, "-", format!("{}: {e}", self.file.display()));
        }
        self.list.send_replace(Arc::new(list));
    }

    /// The other nodes, and whether to share visitors' requests with them.
    pub fn others(&self) -> Arc<Peers> {
        self.list.borrow().clone()
    }

    fn peer(&self, node: &str) -> Option<Peer> {
        self.list.borrow().peers.iter().find(|p| p.node == node).cloned()
    }

    /// Whether an admin removed the node with this id.
    pub fn removed(&self, node: &str) -> bool {
        self.list.borrow().removed.iter().any(|n| n == node)
    }

    /// Where to send a request for `node`, whose lease says `said`. None if
    /// this node can't reach it.
    pub fn address(&self, node: &str, said: Option<&str>) -> Option<String> {
        if self.peer(node).is_some() {
            return Some(format!("{MANAGED}{node}"));
        }
        said.filter(|_| self.token.is_some()).map(str::to_string)
    }

    /// Why [`Link::address`] found none.
    pub fn unreachable(&self) -> &'static str {
        match self.managed() {
            true => "which this node isn't connected with: see the Fleet page",
            false => "which this node can't reach (set RUNTIME_PEER_LISTEN, RUNTIME_PEER_URL and RUNTIME_PEER_TOKEN on both)",
        }
    }

    /// Ends when the node with `key` is no longer on the list.
    fn gone(&self, key: String) -> impl Future<Output = ()> + Send + 'static {
        let mut list = self.list.subscribe();
        async move {
            let _ = list.wait_for(|l| !l.peers.iter().any(|p| p.key == key)).await;
        }
    }

    /// Waits for `f` on a thread that isn't one of tokio's own.
    pub fn block_on<F: Future>(&self, f: F) -> F::Output {
        self.runtime.block_on(f)
    }

    /// For the node's report. None when there's nothing to say: this node
    /// works alone.
    pub fn status(&self, node: &str) -> Option<Status> {
        let cfg = match (&self.cfg, &self.token) {
            (Some(c), _) => c.clone(),
            (None, Some(_)) => LinkConfig { port: 0, address: None },
            (None, None) => return None,
        };
        let mut peers: Vec<Check> = self.checks.lock().unwrap().values().cloned().collect();
        peers.sort_by(|a, b| a.name.cmp(&b.name));
        Some(Status {
            node: node.to_string(),
            key: self.identity.as_ref().map(Identity::public),
            port: cfg.port,
            address: cfg.address,
            problem: self.problem.lock().unwrap().clone(),
            peers,
        })
    }

    /// Opens the port while there are other nodes, and hands each of their
    /// connections to `serve`. Also looks whether this node reaches them.
    pub fn start<F, R>(self: &Arc<Self>, serve: F)
    where
        F: Fn(Connection) -> R + Clone + Send + Sync + 'static,
        R: Future<Output = ()> + Send + 'static,
    {
        let Some(port) = self.cfg.as_ref().map(|c| c.port).filter(|_| self.managed()) else { return };
        let me = self.clone();
        tokio::spawn(async move {
            let mut list = me.list.subscribe();
            loop {
                if list.wait_for(|l| !l.peers.is_empty()).await.is_err() {
                    return;
                }
                let listener = match listen(port).await {
                    Ok(l) => l,
                    Err(e) => {
                        let why = format!("can't open port {port} for the other nodes: {e}");
                        if me.problem.lock().unwrap().replace(why.clone()).is_none() {
                            log(Event::Warn, "-", why);
                        }
                        tokio::time::sleep(LISTEN_AGAIN).await;
                        continue;
                    }
                };
                *me.problem.lock().unwrap() = None;
                log(Event::Info, "-", format!("nodes: taking connections from the others on port {port} (encrypted)"));
                let alone = async { list.wait_for(|l| l.peers.is_empty()).await.map(|_| ()) };
                tokio::select! {
                    _ = me.accept(listener, serve.clone()) => {}
                    _ = alone => log(Event::Info, "-", format!("nodes: no others left, port {port} is closed")),
                }
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            let mut list = me.list.subscribe();
            loop {
                let all = list.borrow_and_update().peers.clone();
                futures_util::future::join_all(all.iter().map(|p| me.check(p))).await;
                let well = me.checks.lock().unwrap().values().all(|c| c.ok);
                tokio::select! {
                    _ = tokio::time::sleep(if well { CHECK_EVERY } else { CHECK_AGAIN }) => {}
                    r = list.changed() => if r.is_err() { return },
                }
            }
        });
    }

    async fn accept<F, R>(self: &Arc<Self>, listener: TcpListener, serve: F)
    where
        F: Fn(Connection) -> R + Clone + Send + Sync + 'static,
        R: Future<Output = ()> + Send + 'static,
    {
        let known = self.list.subscribe();
        let keys = move |key: &str| known.borrow().peers.iter().any(|p| p.key == key);
        let cfg = match self.identity.as_ref().map(|i| i.server(keys)) {
            Some(Ok(c)) => Arc::new(c),
            _ => return log(Event::Warn, "-", "nodes: can't use this node's key"),
        };
        let tls = tokio_rustls::TlsAcceptor::from(cfg);
        let strangers = Arc::new(Semaphore::new(HANDSHAKES));
        let mut errors = nodelog::AcceptErrors::default();
        loop {
            let (tcp, from) = match listener.accept().await {
                Ok(c) => c,
                Err(e) => {
                    tokio::time::sleep(errors.pause("the port for other nodes", &e)).await;
                    continue;
                }
            };
            // Strangers can't keep the nodes out by opening many.
            let place = match self.is_address(from.ip()) {
                true => None,
                false => match strangers.clone().try_acquire_owned() {
                    Ok(p) => Some(p),
                    Err(_) => continue,
                },
            };
            let (me, tls, serve) = (self.clone(), tls.clone(), serve.clone());
            tokio::spawn(async move {
                let _ = tcp.set_nodelay(true);
                let opened = tokio::time::timeout(HANDSHAKE_WITHIN, async {
                    let mut io = tls.accept(tcp).await.ok()?;
                    let key = tls::text(io.get_ref().1.peer_certificates()?.first()?);
                    io.write_all(&ACCEPTED).await.ok()?;
                    io.flush().await.ok()?;
                    Some((io, key))
                });
                // Scanners find every open port: nothing is logged for them.
                let Ok(Some((io, key))) = opened.await else { return };
                drop(place);
                serve(Cuttable::new(io, me.gone(key))).await;
            });
        }
    }

    /// Whether a node on the list is at `ip`.
    fn is_address(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        self.list.borrow().peers.iter().filter_map(|p| p.address.as_deref()).any(|a| {
            a.rsplit_once(':').and_then(|(h, _)| h.trim_matches(['[', ']']).parse::<IpAddr>().ok()) == Some(ip)
        })
    }

    async fn check(&self, peer: &Peer) {
        let started = Instant::now();
        let req = hyper::Request::get("/ping").body(Default::default()).expect("a fixed request");
        let error = match self.send(&format!("{MANAGED}{}", peer.node), req, CHECK_WITHIN, 1 << 10).await {
            Ok(r) if r.status().is_success() => None,
            Ok(r) => Some(format!("{} answered {}", peer.name, r.status())),
            Err(f) => Some(f.why),
        };
        let now = Check {
            name: peer.name.clone(),
            ok: error.is_none(),
            ms: error.is_none().then(|| started.elapsed().as_millis() as u64),
            error,
        };
        self.checks.lock().unwrap().insert(peer.node.clone(), now.clone());
        // Logged from the third failure in a row: a node that just joined is
        // heard of before it has opened its port.
        let mut failing = self.failing.lock().unwrap();
        match now.error {
            Some(e) => {
                let times = failing.entry(peer.node.clone()).or_default();
                *times = times.saturating_add(1);
                if *times == LOG_AFTER {
                    log(Event::Warn, "-", format!("nodes: can't reach {}: {e}", peer.name));
                }
            }
            None => {
                if failing.remove(&peer.node).is_some_and(|times| times >= LOG_AFTER) {
                    log(Event::Info, "-", format!("nodes: reaching {} again", peer.name));
                }
            }
        }
    }
}

/// A connection from another node, which proved who it is.
pub type Connection = Cuttable<tokio_rustls::server::TlsStream<TcpStream>>;

async fn listen(port: u16) -> std::io::Result<TcpListener> {
    match TcpListener::bind(("::", port)).await {
        // No IPv6 on this machine.
        Err(e) if e.kind() != std::io::ErrorKind::AddrInUse => TcpListener::bind(("0.0.0.0", port)).await,
        r => r,
    }
}

/// Writes `text` into `file` (in `dir`), readable by this user only.
pub fn write_private(dir: &Path, file: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::create_dir_all(dir)?;
    let tmp = file.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, file)
}

#[cfg(test)]
mod tests;
