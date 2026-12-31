//! Hibernatable WebSockets: a durable object's sockets, held by the runner on
//! the object's owner node, so the app can sleep while they stay open.
//!
//! An object accepts a socket (`state.acceptWebSocket` in `dod_platform`):
//! the runner registers it, with its tags and a small attachment, and from
//! then on holds the connection itself. It answers pings, and for each
//! message or close it wakes the app (if asleep) and delivers the event to
//! the object. What the object sends goes back through the runner. So a
//! room with a thousand quiet users costs a few KB per socket here and
//! nothing in the app.
//!
//! A socket belongs to one activation of its object (its cell's epoch). When
//! the cell moves or this node fences itself, the runner closes the socket
//! (1012) and the client reconnects to wherever the object runs next. While
//! a cell has sockets it is pinned: never let go for being idle.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, Notify};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use super::kv::cell::Cell;
use super::objects::{ObjReq, Objects, Target};
use nodelog::log::{log, Event};

/// Largest message, either way.
pub const MAX_MESSAGE: usize = 1 << 20;
/// Most tags on a socket, and their length.
pub const MAX_TAGS: usize = 10;
pub const MAX_TAG: usize = 256;
/// Largest attachment (JSON).
pub const MAX_ATTACHMENT: usize = 2048;
/// An accepted socket must connect within this long.
const ATTACH_WITHIN: Duration = Duration::from_secs(30);

/// Most bytes waiting to be sent to one socket. Its client reads slower than
/// the object sends: over this, the connection is dropped.
const MAX_WAITING: usize = 4 << 20;
/// And to all sockets of one app.
const MAX_WAITING_APP: usize = 64 << 20;

/// Small buffers: a hibernating socket should cost little. tungstenite's
/// default read buffer alone is 128 KiB.
fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .read_buffer_size(4096)
        .write_buffer_size(0)
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE))
}

/// What the object asks of a socket.
enum Out {
    Send(Message, #[allow(dead_code)] Held), // counted until it's sent
    Close(u16, String),
}

/// A message's bytes, counted as waiting while this lives.
struct Held {
    bytes: usize,
    socket: Arc<AtomicUsize>,
    app: Arc<AtomicUsize>,
}

impl Held {
    /// None if that is more than may wait.
    fn new(bytes: usize, socket: &Arc<AtomicUsize>, app: &Arc<AtomicUsize>) -> Option<Held> {
        let of_socket = socket.fetch_add(bytes, Ordering::Relaxed) + bytes;
        let of_app = app.fetch_add(bytes, Ordering::Relaxed) + bytes;
        let held = Held { bytes, socket: socket.clone(), app: app.clone() };
        (of_socket <= MAX_WAITING && of_app <= MAX_WAITING_APP).then_some(held)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.socket.fetch_sub(self.bytes, Ordering::Relaxed);
        self.app.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

/// One socket, as the object sees it.
#[derive(Clone, serde::Serialize)]
pub struct Info {
    pub id: String,
    pub tags: Vec<String>,
    /// JSON text the object stored with the socket.
    pub attachment: String,
}

struct Sock {
    app: String,
    binding: String,
    object: String,
    epoch: u64,
    info: Info,
    cell: Arc<Cell>,
    /// To the connection's task, once connected.
    out: Option<mpsc::UnboundedSender<Out>>,
    /// What the object sent before the connection arrived.
    queued: Vec<Out>,
    /// Bytes waiting to be sent, here and in `queued`.
    waiting: Arc<AtomicUsize>,
    /// Ends the connection at once, even while a send waits for the client.
    drop_now: Arc<Notify>,
    accepted: Instant,
}

#[derive(Default)]
pub struct Registry {
    socks: Mutex<HashMap<String, Sock>>,
    /// Bytes waiting to be sent, per app.
    waiting: Mutex<HashMap<String, Arc<AtomicUsize>>>,
}

pub fn valid_socket_id(id: &str) -> bool {
    (16..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Tags and attachment as the SDK sends them: base64 of JSON.
pub fn parse_accept(tags: Option<&str>, attachment: Option<&str>) -> Result<(Vec<String>, String), String> {
    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.decode(s).map_err(|e| e.to_string());
    let tags: Vec<String> = match tags {
        Some(t) => serde_json::from_slice(&b64(t)?).map_err(|e| format!("tags: {e}"))?,
        None => vec![],
    };
    if tags.len() > MAX_TAGS || tags.iter().any(|t| t.is_empty() || t.len() > MAX_TAG) {
        return Err(format!("at most {MAX_TAGS} tags of 1 to {MAX_TAG} bytes"));
    }
    let attachment = match attachment {
        Some(a) => String::from_utf8(b64(a)?).map_err(|_| "attachment is not UTF-8".to_string())?,
        None => "null".into(),
    };
    if attachment.len() > MAX_ATTACHMENT {
        return Err(format!("the attachment is over {MAX_ATTACHMENT} bytes"));
    }
    Ok((tags, attachment))
}

impl Registry {
    /// Holds a socket an object just accepted, until its connection arrives,
    /// with what the object already sent it.
    pub fn register(&self, app: &str, t: &Target, epoch: u64, cell: Arc<Cell>, info: Info, queued: Vec<Command>) -> Result<(), String> {
        let (waiting, of_app) = (Arc::new(AtomicUsize::new(0)), self.waiting_of(app));
        let queued = queued.into_iter().filter_map(|c| to_out(c, &waiting, &of_app).transpose()).collect::<Result<Vec<_>, _>>()?;
        cell.pin();
        let sock = Sock {
            app: app.into(),
            binding: t.binding.clone(),
            object: t.id.clone(),
            epoch,
            info: info.clone(),
            cell,
            out: None,
            queued,
            waiting,
            drop_now: Arc::default(),
            accepted: Instant::now(),
        };
        if let Some(old) = self.socks.lock().unwrap().insert(info.id.clone(), sock) {
            old.cell.unpin();
        }
        Ok(())
    }

    /// The count of bytes waiting for `app`'s clients.
    fn waiting_of(&self, app: &str) -> Arc<AtomicUsize> {
        let mut all = self.waiting.lock().unwrap();
        if let Some(n) = all.get(app) {
            return n.clone();
        }
        // Forget apps with nothing waiting and no socket.
        all.retain(|_, n| Arc::strong_count(n) > 1);
        all.entry(app.to_string()).or_default().clone()
    }

    /// The object's sockets (for its activation).
    pub fn of(&self, app: &str, binding: &str, object: &str) -> Vec<Info> {
        let socks = self.socks.lock().unwrap();
        let mut v: Vec<Info> = socks
            .values()
            .filter(|s| s.app == app && s.binding == binding && s.object == object)
            .map(|s| s.info.clone())
            .collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    pub fn count(&self) -> usize {
        self.socks.lock().unwrap().len()
    }

    /// Open sockets of `app`'s objects, per binding.
    pub fn by_binding(&self, app: &str) -> std::collections::BTreeMap<String, u64> {
        let mut out = std::collections::BTreeMap::new();
        for s in self.socks.lock().unwrap().values().filter(|s| s.app == app && s.out.is_some()) {
            *out.entry(s.binding.clone()).or_insert(0) += 1;
        }
        out
    }

    fn remove(&self, id: &str) -> Option<Sock> {
        let s = self.socks.lock().unwrap().remove(id);
        if let Some(s) = &s {
            s.cell.unpin();
        }
        s
    }

    /// Sends, closes, or stores attachments for the object's own sockets.
    pub fn command(&self, app: &str, binding: &str, object: &str, epoch: u64, mut cmd: Command) -> Result<(), String> {
        let mut socks = self.socks.lock().unwrap();
        let Some(s) = socks.get_mut(&cmd.id) else { return Ok(()) }; // closed meanwhile
        if s.app != app || s.binding != binding || s.object != object {
            return Err(format!("socket {} isn't this object's", cmd.id));
        }
        if s.epoch != epoch {
            return Err("the object moved".into());
        }
        let cmd_id = cmd.id.clone();
        if let Some(a) = cmd.attachment.take() {
            if a.len() > MAX_ATTACHMENT {
                return Err(format!("the attachment is over {MAX_ATTACHMENT} bytes"));
            }
            s.info.attachment = a;
        }
        match (to_out(cmd, &s.waiting, &self.waiting_of(app)), &s.out) {
            (Ok(None), _) => {}
            (Ok(Some(m)), Some(out)) => {
                let _ = out.send(m);
            }
            (Ok(Some(m)), None) => s.queued.push(m),
            (Err(Refused::Bad(e)), _) => return Err(e),
            // The object goes on: to it, this client just went away.
            (Err(Refused::TooMuch), Some(_)) => s.drop_now.notify_one(),
            (Err(Refused::TooMuch), None) => {
                if let Some(s) = socks.remove(&cmd_id) {
                    s.cell.unpin();
                }
            }
        }
        Ok(())
    }

    /// Closes sockets that no longer belong where they are: the node fenced
    /// itself, the cell moved, or a connection never arrived.
    pub fn sweep(&self, fenced: bool) {
        let mut socks = self.socks.lock().unwrap();
        let gone: Vec<String> = socks
            .iter()
            .filter(|(_, s)| {
                fenced
                    || s.cell.is_closed()
                    || s.cell.epoch() != s.epoch
                    || (s.out.is_none() && s.accepted.elapsed() > ATTACH_WITHIN)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in gone {
            if let Some(s) = socks.remove(&id) {
                s.cell.unpin();
                if let Some(out) = s.out {
                    let _ = out.send(Out::Close(1012, "the object moved; reconnect".into()));
                }
            }
        }
    }

    /// Closes every socket (shutdown).
    pub fn close_all(&self, code: u16, reason: &str) {
        for (_, s) in self.socks.lock().unwrap().drain() {
            s.cell.unpin();
            if let Some(out) = s.out {
                let _ = out.send(Out::Close(code, reason.to_string()));
            }
        }
    }
}

/// Why a command isn't done.
enum Refused {
    Bad(String),
    /// Too many bytes wait for the client already.
    TooMuch,
}

impl From<Refused> for String {
    fn from(r: Refused) -> String {
        match r {
            Refused::Bad(e) => e,
            Refused::TooMuch => "too much sent to the socket before it connected".into(),
        }
    }
}

/// What a command asks the connection to do (nothing for an attachment).
fn to_out(cmd: Command, socket: &Arc<AtomicUsize>, app: &Arc<AtomicUsize>) -> Result<Option<Out>, Refused> {
    let send = |m: Message| Held::new(m.len(), socket, app).map(|held| Some(Out::Send(m, held))).ok_or(Refused::TooMuch);
    Ok(match (cmd.text, cmd.binary, cmd.close) {
        (Some(t), _, _) => send(Message::Text(t.into()))?,
        (_, Some(b), _) => {
            let b = base64::engine::general_purpose::STANDARD.decode(b).map_err(|e| Refused::Bad(e.to_string()))?;
            send(Message::Binary(b.into()))?
        }
        (_, _, Some(code)) => Some(Out::Close(code, cmd.reason.unwrap_or_default())),
        _ => None,
    })
}

/// One instruction from the object for one of its sockets.
#[derive(serde::Deserialize)]
pub struct Command {
    pub id: String,
    pub text: Option<String>,
    /// base64.
    pub binary: Option<String>,
    pub close: Option<u16>,
    pub reason: Option<String>,
    /// New attachment, JSON text.
    pub attachment: Option<String>,
}

impl Objects {
    /// Takes over the connection of socket `id` (accepted by its object),
    /// already past the HTTP handshake. False if no such socket waits.
    pub fn attach<S>(self: &Arc<Self>, id: &str, io: S) -> bool
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (tx, rx) = mpsc::unbounded_channel();
        let (app, t, drop_now) = {
            let mut socks = self.sockets.socks.lock().unwrap();
            let Some(s) = socks.get_mut(id) else { return false };
            if s.out.is_some() {
                return false;
            }
            for m in s.queued.drain(..) {
                let _ = tx.send(m);
            }
            s.out = Some(tx);
            (s.app.clone(), Target { binding: s.binding.clone(), id: s.object.clone(), name: None }, s.drop_now.clone())
        };
        let me = self.clone();
        let id = id.to_string();
        tokio::spawn(async move {
            let ws = WebSocketStream::from_raw_socket(io, Role::Server, Some(ws_config())).await;
            let slow = tokio::select! {
                _ = me.run_socket(&app, &t, &id, ws, rx) => false,
                _ = drop_now.notified() => true,
            };
            if slow {
                log(Event::Warn, &app, format!("{} {}: a WebSocket was closed: its client reads too slowly", t.binding, short(&t.id)));
                me.socket_closed(&app, &t, &id, 1006, "the client reads too slowly".into()).await;
            }
            me.sockets.remove(&id);
        });
        true
    }

    async fn run_socket<S>(self: &Arc<Self>, app: &str, t: &Target, id: &str, mut ws: WebSocketStream<S>, mut rx: mpsc::UnboundedReceiver<Out>)
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        loop {
            tokio::select! {
                msg = ws.next() => match msg {
                    Some(Ok(Message::Text(s))) => {
                        if !self.socket_event(app, t, id, "ws-message", vec![], s.as_bytes().to_vec()).await {
                            let _ = ws.close(Some(self.unhandled(id))).await;
                            return;
                        }
                    }
                    Some(Ok(Message::Binary(b))) => {
                        let binary = vec![("x-dod-ws-binary".to_string(), "1".to_string())];
                        if !self.socket_event(app, t, id, "ws-message", binary, b.to_vec()).await {
                            let _ = ws.close(Some(self.unhandled(id))).await;
                            return;
                        }
                    }
                    // Pings are answered here, without waking the app.
                    Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => {
                        let _ = ws.flush().await;
                    }
                    Some(Ok(Message::Close(frame))) => {
                        let (code, reason) = frame.map(|f| (u16::from(f.code), f.reason.to_string())).unwrap_or((1005, String::new()));
                        // Finish the close handshake first: the client waits for
                        // it. tungstenite queued the reply when it read the frame.
                        let _ = ws.flush().await;
                        let _ = ws.close(None).await;
                        self.socket_closed(app, t, id, code, reason).await;
                        return;
                    }
                    Some(Err(_)) | None => {
                        self.socket_closed(app, t, id, 1006, "the connection was lost".into()).await;
                        return;
                    }
                },
                out = rx.recv() => match out {
                    Some(Out::Send(m, _held)) => {
                        if ws.send(m).await.is_err() {
                            self.socket_closed(app, t, id, 1006, "the connection was lost".into()).await;
                            return;
                        }
                    }
                    Some(Out::Close(code, reason)) => {
                        let _ = ws.close(Some(close(code, &reason))).await;
                        return;
                    }
                    None => return,
                },
            }
        }
    }

    /// Why socket `id` is closed after an event its object didn't handle.
    fn unhandled(&self, id: &str) -> CloseFrame {
        let moved = self.sockets.socks.lock().unwrap().get(id).is_none_or(|s| s.cell.is_closed());
        match moved {
            true => close(1012, "the object moved; reconnect"),
            false => close(1011, "the object failed"),
        }
    }

    async fn socket_closed(self: &Arc<Self>, app: &str, t: &Target, id: &str, code: u16, reason: String) {
        let h = vec![("x-dod-ws-code".to_string(), code.to_string())];
        self.socket_event(app, t, id, "ws-close", h, reason.into_bytes()).await;
    }

    /// Delivers one socket event to the object, waking the app if needed.
    /// False if the object can't take it (moved, or failed).
    async fn socket_event(self: &Arc<Self>, app: &str, t: &Target, id: &str, kind: &str, mut extra: Vec<(String, String)>, body: Vec<u8>) -> bool {
        let epoch = {
            let socks = self.sockets.socks.lock().unwrap();
            match socks.get(id) {
                Some(s) if !s.cell.is_closed() && s.cell.epoch() == s.epoch => s.epoch,
                _ => return false,
            }
        };
        extra.push(("x-dod-event".into(), kind.into()));
        extra.push(("x-dod-ws-id".into(), id.into()));
        let req = ObjReq { method: "POST".into(), path: "/".into(), headers: vec![], body: body.into(), trusted: extra };
        let r = self.deliver_here(app, t, epoch, req).await;
        if !(200..300).contains(&r.status) {
            log(Event::Warn, app, format!("{} {}: {kind} not handled: {} {}", t.binding, short(&t.id), r.status, String::from_utf8_lossy(&r.body)));
            return false;
        }
        true
    }
}

fn close(code: u16, reason: &str) -> CloseFrame {
    // A close reason is at most 123 bytes.
    let mut end = reason.len().min(123);
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    CloseFrame { code: CloseCode::from(code), reason: reason[..end].to_string().into() }
}

pub fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}

impl Registry {
    /// Accepted by its object and waiting for its connection.
    pub fn is_waiting(&self, id: &str) -> bool {
        self.socks.lock().unwrap().get(id).is_some_and(|s| s.out.is_none())
    }
}

/// `GET /ws/<id>` from another node, upgraded to a raw tunnel: that node
/// did the client's handshake and now relays the socket's bytes to the
/// owner (here), which holds the socket.
pub(crate) fn peer_tunnel(
    objects: &Arc<Objects>,
    path: &str,
    mut req: hyper::Request<hyper::body::Incoming>,
) -> hyper::Response<http_body_util::Full<bytes::Bytes>> {
    let id = path.strip_prefix("/ws/").unwrap_or("").to_string();
    if !valid_socket_id(&id) || !objects.sockets.is_waiting(&id) {
        return super::error(hyper::StatusCode::NOT_FOUND, "no such socket waiting");
    }
    let on = hyper::upgrade::on(&mut req);
    let me = objects.clone();
    tokio::spawn(async move {
        if let Ok(up) = on.await {
            me.attach(&id, hyper_util::rt::TokioIo::new(up));
        }
    });
    hyper::Response::builder()
        .status(hyper::StatusCode::SWITCHING_PROTOCOLS)
        .header("connection", "upgrade")
        .header("upgrade", "dod-tunnel")
        .body(http_body_util::Full::new(bytes::Bytes::new()))
        .unwrap()
}

impl Objects {
    /// Relays an upgraded client connection to the owner node holding its
    /// socket `id` (see [`peer_tunnel`]).
    pub async fn tunnel<S>(&self, addr: &str, id: &str, mut client: S) -> Result<(), String>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let host = addr.trim_end_matches('/').rsplit("://").next().unwrap_or(addr).to_string();
        let stream = tokio::net::TcpStream::connect(&host).await.map_err(|e| format!("{host}: {e}"))?;
        let _ = stream.set_nodelay(true);
        let (mut send, conn) = hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .map_err(|e| e.to_string())?;
        tokio::spawn(conn.with_upgrades());
        let req = hyper::Request::get(format!("/ws/{id}"))
            .header("host", &host)
            .header("authorization", format!("Bearer {}", self.token.as_deref().unwrap_or("")))
            .header("connection", "upgrade")
            .header("upgrade", "dod-tunnel")
            .body(http_body_util::Empty::<bytes::Bytes>::new())
            .map_err(|e| e.to_string())?;
        let resp = send.send_request(req).await.map_err(|e| e.to_string())?;
        if resp.status() != hyper::StatusCode::SWITCHING_PROTOCOLS {
            return Err(format!("{host} answered {} for socket {id}", resp.status()));
        }
        let up = hyper::upgrade::on(resp).await.map_err(|e| e.to_string())?;
        let mut owner = hyper_util::rt::TokioIo::new(up);
        let _ = tokio::io::copy_bidirectional(&mut client, &mut owner).await;
        Ok(())
    }
}
