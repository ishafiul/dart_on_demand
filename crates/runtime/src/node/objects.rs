//! Delivers durable-object requests, `[[cron]]` runs and `[[queue]]` batches to apps on this node: starts the app if
//! it is asleep, counts the request as the app's (so the app doesn't stop
//! under it), and sends it on the app's object socket, or for a cron job with a
//! `path`, to its web server.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;

use super::Node;
use crate::apps::supervisor::Ensured;
use crate::apps::{App, Instance};
use crate::launcher::OBJECT_SOCKET;
use crate::platform::cron::NO_RETRY;
use crate::platform::queue::NOT_TAKEN;
use crate::platform::objects::{Deliver, Delivered, ObjReq, ObjResp, MAX_BODY};
use crate::upstream::{connect_unix, Target};

/// How long a freshly started app has to open its object socket.
const SOCKET_WAIT: Duration = Duration::from_secs(10);

pub struct Delivery(pub Weak<Node>);

/// Leaves the app's copy 0 when the delivery ends, however it ends.
struct Entered {
    app: Arc<App>,
    instance: Arc<Instance>,
    cron: bool,
    /// The durable object it's for, claimed for this process.
    object: Option<String>,
}

impl Drop for Entered {
    fn drop(&mut self) {
        if let Some(key) = &self.object {
            self.app.release(key);
        }
        match self.cron {
            true => self.app.cron_done(&self.instance),
            false => self.app.leave(&self.instance),
        }
    }
}

impl Deliver for Delivery {
    fn deliver(&self, app: String, req: ObjReq) -> Delivered {
        let node = self.0.clone();
        Box::pin(async move {
            let node = node.upgrade().ok_or("the node is stopping")?;
            deliver(&node, &app, req).await
        })
    }

    fn web(&self, app: String, req: ObjReq) -> Delivered {
        let node = self.0.clone();
        Box::pin(async move {
            let node = node.upgrade().ok_or("the node is stopping")?;
            web(&node, &app, req).await
        })
    }

    fn live(&self, app: &str) -> bool {
        self.0.upgrade().is_some_and(|n| n.apps.catalog.exists(app))
    }

    fn ready(&self) -> bool {
        self.0.upgrade().is_some_and(|n| !n.supervisor.stopping.load(Ordering::SeqCst) && !n.supervisor.paused.load(Ordering::SeqCst))
    }
}

/// Enters the app's copy 0, starting it if it sleeps. `cron`: for a cron run
/// or a queue's batch, which may outlast a deploy.
async fn enter(node: &Node, name: &str, cron: bool) -> Result<Entered, String> {
    let app = node.apps.get(name).ok_or_else(|| format!("no app {name} on this node"))?;
    // Objects run in copy 0 only, so each lives in one process.
    let instance = match app.try_enter_copy(0) {
        Some((i, _)) => i,
        None => match node.supervisor.ensure_running(&app, &node.apps).await {
            Ensured::Ready { instance, .. } => instance,
            Ensured::Gone => return Err(format!("app {name} is gone")),
            Ensured::Stopping => return Err("the node is shutting down".into()),
            Ensured::Paused => return Err("the node is paused".into()),
            Ensured::Crashing(left, why) => return Err(format!("{name} keeps crashing ({why}): not started again for {:.0}s", left.as_secs_f64().ceil())),
            Ensured::Failed(e) => return Err(format!("{name} didn't start: {e}")),
        },
    };
    if cron {
        app.cron_started(&instance);
    }
    Ok(Entered { app, instance, cron, object: None })
}

/// Like `enter`, for a request to the durable object `key`. After a deploy, an
/// object the version before still works on waits until that's done (at most
/// as long as the old version gets to finish): it lives in one process.
async fn enter_object(node: &Node, name: &str, key: String) -> Result<Entered, String> {
    let began = Instant::now();
    loop {
        let mut entered = enter(node, name, false).await?;
        if entered.app.claim(&key, &entered.instance) {
            entered.object = Some(key);
            return Ok(entered);
        }
        let most = node.supervisor.finish_time(&entered.instance.spec) + node.supervisor.stop_grace + Duration::from_secs(1);
        drop(entered);
        if began.elapsed() > most {
            return Err(format!("the version of {name} before the last deploy still works on this object"));
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn deliver(node: &Node, name: &str, req: ObjReq) -> Result<ObjResp, String> {
    let cron = req.headers.iter().any(|(k, _)| k == "x-dod-cron");
    let queue = req.headers.iter().any(|(k, _)| k == "x-dod-queue");
    // Not taken: the app never got the messages, or the object's request.
    let not_taken = |why: String| ObjResp { status: 503, headers: vec![(NOT_TAKEN.into(), "1".into())], body: why.into() };
    let header = |n: &str| req.headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    let object = header("x-dod-object-id").map(|id| format!("{}/{id}", header("x-dod-object-binding").unwrap_or_default()));
    let of_object = object.is_some();
    let entered = match object {
        Some(key) => enter_object(node, name, key).await,
        None => enter(node, name, cron || queue).await,
    };
    let entered = match entered {
        Err(e) if queue || of_object => return Ok(not_taken(e)),
        e => e?,
    };
    let path = entered.instance.dir.join(OBJECT_SOCKET);

    // A cold app opens its object socket when it registers its classes, or
    // its cron or queue handlers.
    let started = Instant::now();
    let stream = loop {
        match connect_unix(&path).await {
            Ok(s) => break s,
            Err(_) if started.elapsed() < SOCKET_WAIT => tokio::time::sleep(Duration::from_millis(20)).await,
            Err(_) if cron => {
                return Ok(ObjResp {
                    status: 501,
                    headers: vec![(NO_RETRY.into(), "1".into())],
                    body: "the app has no handler: call CronJobs.on(...) from dod_platform when it starts, or give the job a path".into(),
                });
            }
            Err(_) if queue => return Ok(not_taken("the app has no handler: call Queues.on(...) from dod_platform when it starts".into())),
            Err(e) => {
                return Err(format!(
                    "{name} doesn't serve durable objects ({e}): call DurableObjects.register(...) from dod_platform when it starts"
                ))
            }
        }
    };
    let mut r = send(stream, "object", name, req).await?;
    if of_object {
        // The object got it, whatever it says.
        r.headers.retain(|(k, _)| k != NOT_TAKEN);
    }
    Ok(r)
}

/// To the app's own web server, on a connection of its own.
async fn web(node: &Node, name: &str, req: ObjReq) -> Result<ObjResp, String> {
    let entered = enter(node, name, true).await?;
    match &entered.instance.pool.target {
        Target::Unix(p) => send(connect_unix(p).await.map_err(|e| e.to_string())?, "localhost", name, req).await,
        Target::Tcp(a) => send(TcpStream::connect(a).await.map_err(|e| e.to_string())?, "localhost", name, req).await,
    }
}

async fn send<S>(stream: S, host: &str, name: &str, req: ObjReq) -> Result<ObjResp, String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut send, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|e| e.to_string())?;
    tokio::spawn(conn);
    let mut b = hyper::Request::builder().method(req.method.as_str()).uri(&req.path).header("host", host);
    for (k, v) in &req.headers {
        b = b.header(k, v);
    }
    let r = b.body(Full::new(req.body)).map_err(|e| e.to_string())?;
    let resp = send.send_request(r).await.map_err(|e| format!("{name} didn't answer: {e}"))?;
    let status = resp.status().as_u16();
    let headers = resp
        .headers()
        .iter()
        .filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_string())))
        .collect();
    let body: Bytes = Limited::new(resp.into_body(), MAX_BODY)
        .collect()
        .await
        .map_err(|_| format!("{name} answered more than {MAX_BODY} bytes"))?
        .to_bytes();
    Ok(ObjResp { status, headers, body })
}
