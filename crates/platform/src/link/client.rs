//! Requests to other nodes, over connections that are used again.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::client::conn::http1::SendRequest;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::net::TcpStream;

use super::tls::Cuttable;
use super::{Link, ACCEPTED, MANAGED};

/// A connection must open (and both nodes know each other) within this long.
const CONNECT_WITHIN: Duration = Duration::from_secs(4);
/// The same for a node on a private network, set by hand.
const CONNECT_PLAIN: Duration = Duration::from_secs(2);
/// An unused connection is kept this long: less than the other side keeps it.
const KEEP_FOR: Duration = Duration::from_secs(20);
/// Unused connections kept per node.
const KEEP: usize = 256;
/// For a visitor's request, which can go to another node instead.
const CONNECT_SOON: Duration = Duration::from_secs(2);

/// A body between nodes, whole or as it comes.
pub type Body = UnsyncBoxBody<Bytes, BodyError>;
pub type BodyError = Box<dyn std::error::Error + Send + Sync>;

/// A body that is there already.
pub fn whole(b: impl Into<Full<Bytes>>) -> Body {
    b.into().map_err(|e| match e {}).boxed_unsync()
}

pub(super) type Sender = SendRequest<Body>;
pub(super) type Idle = (Sender, Instant);

/// A request that got no answer.
#[derive(Debug)]
pub struct Failed {
    /// Whether the other node may have got it (and run it).
    pub reached: bool,
    pub why: String,
}

/// A visitor's request that got no answer.
pub struct Unpassed {
    pub why: String,
    /// The request, if the other node surely didn't get it.
    pub unsent: Option<Request<Body>>,
}

/// The connection an answer comes over. Give it back once the answer was
/// read to its end; dropped before, it closes.
pub struct Kept {
    link: Arc<Link>,
    addr: String,
    sender: Sender,
}

impl Kept {
    pub fn give_back(self) {
        self.link.keep(&self.addr, self.sender);
    }
}

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

impl Link {
    /// Sends `req` (its URI is the path) to the node at `addr`, and reads the
    /// whole answer, of at most `max` bytes. Sent again only when the node
    /// surely didn't get it.
    pub async fn send(&self, addr: &str, req: Request<Full<Bytes>>, within: Duration, max: usize) -> Result<Response<Bytes>, Failed> {
        let mut req = req.map(whole);
        if let Some(t) = self.token_for(addr) {
            let v = t.parse().map_err(|_| Failed { reached: false, why: "RUNTIME_PEER_TOKEN can't be sent in a header".into() })?;
            req.headers_mut().insert("authorization", v);
        }
        req.headers_mut().insert("host", hyper::header::HeaderValue::from_static("node"));
        let until = tokio::time::Instant::now() + within;
        loop {
            let (mut sender, reused) = match self.idle(addr) {
                Some(s) => (s, true),
                None => (self.connect(addr).await.map_err(|why| Failed { reached: false, why })?, false),
            };
            let answer = match tokio::time::timeout_at(until, sender.try_send_request(req)).await {
                Ok(Ok(r)) => r,
                Ok(Err(mut e)) => match e.take_message() {
                    // The node had closed it meanwhile.
                    Some(unsent) if reused => {
                        req = unsent;
                        continue;
                    }
                    unsent => return Err(Failed { reached: unsent.is_none(), why: e.into_error().to_string() }),
                },
                Err(_) => return Err(Failed { reached: true, why: format!("no answer within {}s", within.as_secs()) }),
            };
            let (head, body) = answer.into_parts();
            let body = match tokio::time::timeout_at(until, Limited::new(body, max).collect()).await {
                Ok(Ok(b)) => b.to_bytes(),
                Ok(Err(e)) => return Err(Failed { reached: true, why: e.to_string() }),
                Err(_) => return Err(Failed { reached: true, why: format!("no whole answer within {}s", within.as_secs()) }),
            };
            self.keep(addr, sender);
            return Ok(Response::from_parts(head, body));
        }
    }

    /// Sends a visitor's request to `node` and gives its answer as it comes.
    /// The request comes back when the node surely didn't get it.
    pub async fn pass(self: &Arc<Self>, node: &str, mut req: Request<Body>) -> Result<(Response<Incoming>, Kept), Box<Unpassed>> {
        let addr = format!("{MANAGED}{node}");
        loop {
            let (mut sender, reused) = match self.idle(&addr) {
                Some(s) => (s, true),
                None => {
                    let opened = tokio::time::timeout(CONNECT_SOON, self.connect(&addr)).await;
                    match opened.unwrap_or_else(|_| Err("no connection in time".into())) {
                        Ok(s) => (s, false),
                        Err(why) => return Err(Box::new(Unpassed { why, unsent: Some(req) })),
                    }
                }
            };
            match sender.try_send_request(req).await {
                Ok(r) => return Ok((r, Kept { link: self.clone(), addr, sender })),
                Err(mut e) => match e.take_message() {
                    Some(unsent) if reused => req = unsent,
                    unsent => return Err(Box::new(Unpassed { why: e.into_error().to_string(), unsent })),
                },
            }
        }
    }

    /// The `authorization` for a node connected by hand.
    pub(crate) fn token_for(&self, addr: &str) -> Option<String> {
        self.token.as_ref().filter(|_| !addr.starts_with(MANAGED)).map(|t| format!("Bearer {t}"))
    }

    fn idle(&self, addr: &str) -> Option<Sender> {
        let mut all = self.idle.lock().unwrap();
        let list = all.get_mut(addr)?;
        while let Some((s, since)) = list.pop() {
            if since.elapsed() < KEEP_FOR && s.is_ready() {
                return Some(s);
            }
        }
        None
    }

    fn keep(&self, addr: &str, sender: Sender) {
        if sender.is_closed() {
            return;
        }
        let mut all = self.idle.lock().unwrap();
        for list in all.values_mut() {
            list.retain(|(s, since)| since.elapsed() < KEEP_FOR && !s.is_closed());
        }
        all.retain(|_, list| !list.is_empty());
        let list = all.entry(addr.to_string()).or_default();
        if list.len() < KEEP {
            list.push((sender, Instant::now()));
        }
    }

    /// Opens a connection to the node at `addr`. Fails before anything was
    /// sent on it.
    pub(crate) async fn connect(&self, addr: &str) -> Result<Sender, String> {
        let io: Box<dyn Io> = match addr.strip_prefix(MANAGED) {
            Some(node) => Box::new(self.dial(node).await?),
            None => {
                let host = addr.trim_end_matches('/').rsplit("://").next().unwrap_or(addr);
                let tcp = tokio::time::timeout(CONNECT_PLAIN, TcpStream::connect(host)).await;
                let tcp = tcp.map_err(|_| "timed out".to_string()).and_then(|r| r.map_err(|e| e.to_string()));
                let tcp = tcp.map_err(|e| format!("no connection to {host}: {e}"))?;
                let _ = tcp.set_nodelay(true);
                Box::new(tcp)
            }
        };
        let (sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(io)).await.map_err(|e| e.to_string())?;
        tokio::spawn(conn.with_upgrades());
        Ok(sender)
    }

    /// An encrypted connection to a node on the list, once it took ours.
    async fn dial(&self, node: &str) -> Result<impl Io, String> {
        let me = self.identity.as_ref().ok_or("this node has no key for the others")?;
        let peer = self.peer(node).ok_or_else(|| format!("node {node} isn't one of this server's nodes (any more)"))?;
        let address = peer.address.as_deref().ok_or_else(|| {
            format!("the address of {} isn't known: run the installer there with --peer-address", peer.name)
        })?;
        let open = async {
            let tcp = TcpStream::connect(address).await.map_err(|e| closed(&peer.name, address, &e.to_string()))?;
            let _ = tcp.set_nodelay(true);
            let tls = tokio_rustls::TlsConnector::from(std::sync::Arc::new(me.client(peer.key.clone())?));
            let name = rustls::pki_types::ServerName::try_from("node").map_err(|e| e.to_string())?;
            let mut io = tls
                .connect(name, tcp)
                .await
                .map_err(|e| format!("{address} answered, but didn't prove it is {}: {e}", peer.name))?;
            // In TLS 1.3 the other side checks our key after our handshake
            // is done. It says when it did, so a request that it would refuse
            // is never sent.
            let mut ok = [0u8; 1];
            match io.read_exact(&mut ok).await {
                Ok(_) if ok == ACCEPTED => Ok(io),
                _ => Err(format!("{} doesn't know this node's key (yet)", peer.name)),
            }
        };
        let io = tokio::time::timeout(CONNECT_WITHIN, open).await.map_err(|_| closed(&peer.name, address, "timed out"))??;
        Ok(Cuttable::new(io, self.gone(peer.key.clone())))
    }
}

fn closed(name: &str, address: &str, why: &str) -> String {
    let port = address.rsplit(':').next().unwrap_or_default();
    format!("no connection to {address} ({why}): open TCP port {port} on {name}, also in its provider's firewall")
}
