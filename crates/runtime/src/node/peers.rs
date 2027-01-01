//! Waits on the deploy service for the list of the other nodes
//! (`GET /v1/node/peers`), which the link to them follows. See
//! `platform::link`.

use std::sync::Arc;
use std::time::Duration;

use super::Node;
use crate::catalog::secrets::Service;
use crate::platform::link::Peers;
use crate::telemetry::log::{log, Event};

/// How long the service may hold a request open, in seconds.
const WAIT: u64 = 25;
/// Between tries while the service can't be reached (the report says so).
const RETRY: Duration = Duration::from_secs(3);
/// Between tries with a deploy service that has no list yet.
const OLD_SERVICE: Duration = Duration::from_secs(300);

enum Next {
    List(Peers),
    /// An admin removed this node.
    Removed,
    /// The service is older than this node.
    NoSuchThing,
}

fn next(agent: &ureq::Agent, url: &str, auth: &str) -> Result<Next, String> {
    let mut resp = agent.get(url).header("authorization", auth).call().map_err(|e| e.to_string())?;
    match resp.status().as_u16() {
        200 => resp.body_mut().read_json().map(Next::List).map_err(|e| e.to_string()),
        404 => Ok(Next::NoSuchThing),
        410 => Ok(Next::Removed),
        s => Err(format!("answered {s}")),
    }
}

pub async fn follow(node: Arc<Node>, api: Service, token: String) {
    let link = node.supervisor.platform.kv.link().clone();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(WAIT + 15)))
        .build()
        .into();
    let auth = format!("Bearer {token}");
    // A thread of its own waits: one of tokio's would hold up the node's stop
    // until the service answers.
    let (tell, mut answers) = tokio::sync::mpsc::channel(1);
    let l = link.clone();
    std::thread::Builder::new()
        .name("peers".into())
        .spawn(move || loop {
            let url = format!("{}/v1/node/peers?have={}&wait={WAIT}", api.url(), l.version());
            let got = next(&agent, &url, &auth);
            let pause = match &got {
                Ok(Next::List(_)) => Duration::ZERO,
                Ok(Next::NoSuchThing) => OLD_SERVICE,
                Ok(Next::Removed) | Err(_) => RETRY,
            };
            let removed = matches!(got, Ok(Next::Removed));
            // The link has the list before the next question names it.
            if let Ok(Next::List(list)) = got {
                l.set(list);
            }
            if removed && tell.blocking_send(()).is_err() || tell.is_closed() {
                return;
            }
            std::thread::sleep(pause);
        })
        .expect("spawn peers");
    if answers.recv().await.is_none() {
        return;
    }
    // The others take over its data, so this one must stop using it. It
    // joins again with a new token, and a restart.
    log(Event::Warn, "-", "this node was removed on the console's Fleet page: stopping every app and letting go of their data");
    drop(answers);
    node.supervisor.pause(&node.apps).await;
    let kv = node.supervisor.platform.kv.clone();
    let _ = tokio::task::spawn_blocking(move || kv.leave()).await;
    link.set(Peers { version: "removed".into(), ..Peers::default() });
}
