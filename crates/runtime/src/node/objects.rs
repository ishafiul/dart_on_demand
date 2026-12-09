//! Delivers durable-object requests to apps on this node: starts the app if
//! it is asleep, counts the request as the app's (so the app doesn't stop
//! under it), and sends it on the app's object socket.

use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper_util::rt::TokioIo;
use tokio::net::UnixStream;

use super::Node;
use crate::apps::supervisor::Ensured;
use crate::apps::App;
use crate::launcher::OBJECT_SOCKET;
use crate::platform::objects::{Deliver, ObjReq, ObjResp, MAX_BODY};

/// How long a freshly started app has to open its object socket.
const SOCKET_WAIT: Duration = Duration::from_secs(10);

pub struct Delivery(pub Weak<Node>);

/// Leaves the app's copy 0 when the delivery ends, however it ends.
struct Entered(Arc<App>);

impl Drop for Entered {
    fn drop(&mut self) {
        self.0.leave(0);
    }
}

impl Deliver for Delivery {
    fn deliver(&self, app: String, req: ObjReq) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<ObjResp, String>> + Send>> {
        let node = self.0.clone();
        Box::pin(async move {
            let node = node.upgrade().ok_or("the node is stopping")?;
            deliver(&node, &app, req).await
        })
    }
}

async fn deliver(node: &Node, name: &str, req: ObjReq) -> Result<ObjResp, String> {
    let app = node.apps.get(name).ok_or_else(|| format!("no app {name} on this node"))?;
    // Objects run in copy 0 only, so each lives in one process.
    if app.try_enter_copy(0).is_none() {
        match node.supervisor.ensure_running(&app, &node.apps).await {
            Ensured::Ready { .. } => {}
            Ensured::Gone => return Err(format!("app {name} is gone")),
            Ensured::Stopping => return Err("the node is shutting down".into()),
            Ensured::Paused => return Err("the node is paused".into()),
            Ensured::Failed(e) => return Err(format!("{name} didn't start: {e}")),
        }
    }
    let _entered = Entered(app.clone());
    let path = node.supervisor.app_dir(&app).join(OBJECT_SOCKET);

    // A cold app opens its object socket when it registers its classes.
    let started = Instant::now();
    let stream = loop {
        match UnixStream::connect(&path).await {
            Ok(s) => break s,
            Err(_) if started.elapsed() < SOCKET_WAIT => tokio::time::sleep(Duration::from_millis(20)).await,
            Err(e) => {
                return Err(format!(
                    "{name} doesn't serve durable objects ({e}): call DurableObjects.register(...) from dod_platform when it starts"
                ))
            }
        }
    };
    let (mut send, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|e| e.to_string())?;
    tokio::spawn(conn);
    let mut b = hyper::Request::builder().method(req.method.as_str()).uri(&req.path).header("host", "object");
    for (k, v) in &req.headers {
        b = b.header(k, v);
    }
    let r = b.body(Full::new(req.body)).map_err(|e| e.to_string())?;
    let resp = send.send_request(r).await.map_err(|e| format!("{name}'s object didn't answer: {e}"))?;
    let status = resp.status().as_u16();
    let headers = resp
        .headers()
        .iter()
        .filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_string())))
        .collect();
    let body: Bytes = Limited::new(resp.into_body(), MAX_BODY)
        .collect()
        .await
        .map_err(|_| format!("{name}'s object answered more than {MAX_BODY} bytes"))?
        .to_bytes();
    Ok(ObjResp { status, headers, body })
}
