//! How nodes find and recognize each other. Each one reports its public key
//! and where it can be reached; every node gets the list of the others, and
//! lets in only those on it. See `platform::link` for the nodes' side.

use std::net::IpAddr;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::header::AUTHORIZATION;
use axum::http::HeaderMap;
use axum::Json;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::time::Instant;
use utoipa::{IntoParams, ToSchema};

use super::{repo, NodeService};
use crate::audit::{self, Event};
use crate::auth::{token, AuthUser};
use crate::entity::node;
use crate::error::{ApiError, ApiResult, ErrorBody};
use crate::settings;
use crate::state::AppState;

/// Set while the main node shares requests.
const SHARE: &str = "share_requests";

/// Settings for all machines together.
#[derive(Serialize, Deserialize, ToSchema)]
pub struct FleetDto {
    /// The main machine passes visitors' requests on to the others when they
    /// suit an app better. Off at first.
    pub share_requests: bool,
}

/// What a node says about its link to the others.
#[derive(Deserialize, ToSchema)]
pub struct LinkReport {
    /// Its id in the bucket.
    pub node: String,
    /// Its public key (base64); none when nodes were connected by hand.
    pub key: Option<String>,
    /// Where it listens for the others.
    pub port: u16,
    /// Where they reach it, if not at the address it reports from:
    /// `10.0.0.5` or `node.example.com:9091`.
    pub address: Option<String>,
    /// Why it can't listen.
    pub problem: Option<String>,
    /// The others, as it last reached them.
    #[serde(default)]
    pub peers: Vec<PeerCheck>,
}

/// Whether a node reached another one the last time it looked (every few
/// seconds).
#[derive(Serialize, Deserialize, ToSchema, Clone, Debug)]
pub struct PeerCheck {
    /// The other node's name.
    pub name: String,
    pub ok: bool,
    /// Why not, and what to do about it.
    pub error: Option<String>,
    pub ms: Option<u64>,
}

/// A node's link to the others, for the Fleet page.
#[derive(Serialize, ToSchema, Clone, Debug)]
pub struct NodeLink {
    /// Connected by hand (`RUNTIME_PEER_*`): plain HTTP, and not with the
    /// nodes the deploy service connects.
    pub by_hand: bool,
    /// Why the others can't reach it.
    pub problem: Option<String>,
    /// The others, as it last reached them.
    pub peers: Vec<PeerCheck>,
}

/// Another node, for a node.
#[derive(Serialize, ToSchema, PartialEq, Debug)]
pub struct PeerDto {
    pub name: String,
    /// Its id in the bucket.
    pub node: String,
    /// Its public key.
    pub key: String,
    /// Where it's reached; none if that isn't known.
    pub address: Option<String>,
}

/// `GET /v1/node/peers`.
#[derive(Serialize, ToSchema, PartialEq, Debug)]
pub struct PeerList {
    /// Send it back as `have`.
    pub version: String,
    pub peers: Vec<PeerDto>,
    /// Ids of removed nodes: what they own is free to take over.
    pub removed: Vec<String>,
    /// For the main node: share visitors' requests with the others.
    pub share: bool,
}

impl PeerList {
    fn new(peers: Vec<PeerDto>, removed: Vec<String>, share: bool) -> PeerList {
        let said = serde_json::to_vec(&(&peers, &removed, share)).unwrap_or_default();
        let version = Sha256::digest(&said).iter().take(8).map(|b| format!("{b:02x}")).collect();
        PeerList { version, peers, removed, share }
    }
}

/// `address` with `port`, unless it has one.
fn with_port(address: &str, port: u16) -> Option<String> {
    if let Ok(ip) = address.trim_matches(['[', ']']).parse::<IpAddr>() {
        return Some(std::net::SocketAddr::new(ip.to_canonical(), port).to_string());
    }
    let (host, port) = match address.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (address, port),
    };
    let named = host.len() <= 253 && !host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b));
    let v6 = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).is_some_and(|h| h.parse::<std::net::Ipv6Addr>().is_ok());
    (named || v6).then(|| format!("{host}:{port}"))
}

impl NodeService {
    /// Keeps how the others reach `n`, from its report. `from`: where the
    /// report came from; `here`: this server's public IP, for its own node.
    pub async fn linked(&self, n: &node::Model, r: &LinkReport, from: Option<IpAddr>, here: Option<&str>) -> ApiResult<()> {
        let key = r.key.as_deref().filter(|k| k.len() <= 200 && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b)));
        if !store::valid_name(&r.node) {
            return Ok(());
        }
        let address = match (&r.address, n.main) {
            (Some(a), _) => with_port(a, r.port),
            (None, true) => here.and_then(|ip| with_port(ip, r.port)),
            (None, false) => from.and_then(|ip| with_port(&ip.to_string(), r.port)),
        };
        let address = address.filter(|_| key.is_some());
        let known = |key: Option<&str>, address: Option<&str>| {
            n.kv_node.as_deref() == Some(&r.node) && n.peer_key.as_deref() == key && n.peer_address.as_deref() == address
        };
        if known(key, address.as_deref()) {
            return Ok(());
        }
        let mut key = key;
        for other in repo::by_kv_node(&self.db, &r.node).await?.into_iter().filter(|o| o.id != n.id && o.peer_key.is_some()) {
            // A machine that joined again under another name has its old
            // entry still. Two that run now are copies of one disk, and
            // would take each other's data.
            if other.last_seen_at.is_some_and(|at| chrono::Utc::now() - at < chrono::Duration::minutes(2)) {
                key = None;
            } else {
                repo::set_link(&self.db, other.id, None, None, None).await?;
            }
        }
        let address = if key.is_some() { address.as_deref() } else { None };
        if known(key, address) {
            return Ok(());
        }
        repo::set_link(&self.db, n.id, Some(&r.node), key, address).await?;
        // It joined again.
        repo::forget_removed(&self.db, &r.node).await?;
        self.links_changed();
        Ok(())
    }

    /// Whether the main node shares visitors' requests with the others.
    async fn shares(&self) -> ApiResult<bool> {
        Ok(settings::get(&self.db, SHARE).await?.is_some())
    }

    pub async fn fleet(&self, me: &AuthUser) -> ApiResult<FleetDto> {
        me.require_admin()?;
        Ok(FleetDto { share_requests: self.shares().await? })
    }

    /// The main node follows at once.
    pub async fn update_fleet(&self, me: &AuthUser, req: FleetDto) -> ApiResult<FleetDto> {
        me.require_admin()?;
        if self.shares().await? != req.share_requests {
            settings::set(&self.db, SHARE, req.share_requests.then_some("on")).await?;
            let detail = if req.share_requests { "on" } else { "off" };
            let e = Event { user_id: Some(me.id()), team_id: None, app: None, action: "node.share", detail: detail.into() };
            audit::record(&self.db, e).await?;
            self.links_changed();
        }
        self.fleet(me).await
    }

    /// Nodes that wait for the list get it now.
    pub(super) fn links_changed(&self) {
        self.links.send_modify(|n| *n += 1);
    }

    /// The nodes that the one with this token works with, once the list isn't
    /// `have` any more, or after `wait`.
    pub async fn peers(&self, raw: &str, have: Option<&str>, wait: Duration) -> ApiResult<PeerList> {
        let until = Instant::now() + wait;
        let mut changed = self.links.subscribe();
        loop {
            changed.borrow_and_update();
            // Each time: it may be removed while it waits.
            let me = match self.authenticate(raw).await {
                Err(ApiError::Unauthorized) if repo::was_removed(&self.db, &token::hash(raw)).await? => {
                    return Err(ApiError::Gone("this node was removed on the console's Fleet page".into()));
                }
                me => me?,
            };
            let others = repo::all(&self.db).await?.into_iter().filter(|n| n.id != me.node.id);
            let peers = others
                .filter_map(|n| Some(PeerDto { name: n.name, node: n.kv_node?, key: n.peer_key?, address: n.peer_address }))
                .collect();
            let share = me.node.main && self.shares().await?;
            let list = PeerList::new(peers, repo::removed(&self.db).await?, share);
            if have != Some(list.version.as_str()) || tokio::time::timeout_at(until, changed.changed()).await.is_err() {
                return Ok(list);
            }
        }
    }

    /// Why the others can't be connected with `n`, as far as this service
    /// knows.
    pub(super) fn link_problem(n: &node::Model, all: &[node::Model]) -> Option<String> {
        let id = n.kv_node.as_deref()?;
        let twin = all.iter().find(|o| o.id != n.id && o.kv_node.as_deref() == Some(id) && o.peer_key.is_some());
        match (twin, &n.peer_key, &n.peer_address) {
            (Some(t), None, _) => Some(format!(
                "its disk is a copy of {}'s, so they count as one node: stop dod-node here, delete /var/lib/dod/node and start it again",
                t.name
            )),
            (_, Some(_), None) => Some("its public address isn't known: run the installer there with --peer-address".into()),
            _ => None,
        }
    }
}

#[derive(Deserialize, IntoParams)]
pub(super) struct Have {
    /// The `version` of your last answer; none on the first call.
    have: Option<String>,
    /// Seconds to wait for another list (default 25, at most 50).
    wait: Option<u64>,
}

/// Settings for all machines together (admins only).
#[utoipa::path(get, path = "/fleet", tag = "nodes", security(("token" = [])),
    responses((status = 200, description = "OK", body = FleetDto), (status = 403, description = "Not allowed", body = ErrorBody)))]
pub(super) async fn fleet(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<FleetDto>> {
    Ok(Json(s.nodes.fleet(&me).await?))
}

/// Changes them (admins only). Machines follow at once.
#[utoipa::path(put, path = "/fleet", tag = "nodes", security(("token" = [])), request_body = FleetDto,
    responses((status = 200, description = "OK", body = FleetDto), (status = 403, description = "Not allowed", body = ErrorBody)))]
pub(super) async fn update_fleet(me: AuthUser, State(s): State<AppState>, Json(req): Json<FleetDto>) -> ApiResult<Json<FleetDto>> {
    Ok(Json(s.nodes.update_fleet(&me, req).await?))
}

/// For nodes (node token): the other nodes, to send them requests for data
/// they own and to know theirs. Waits up to `wait` seconds while the list is
/// still `have`, so a removed node is cut off at once.
#[utoipa::path(get, path = "/node/peers", tag = "nodes", security(("node_token" = [])), params(Have),
    responses((status = 200, description = "OK", body = PeerList), (status = 401, description = "Not a node token", body = ErrorBody),
        (status = 410, description = "This node was removed", body = ErrorBody)))]
pub(super) async fn node_peers(headers: HeaderMap, State(s): State<AppState>, Query(q): Query<Have>) -> ApiResult<Json<PeerList>> {
    let raw = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
    let raw = raw.map(str::trim).ok_or(ApiError::Unauthorized)?;
    let wait = Duration::from_secs(q.wait.unwrap_or(25).min(50));
    tokio::select! {
        list = s.nodes.peers(raw, q.have.as_deref(), wait) => Ok(Json(list?)),
        // The node asks again once the service is back.
        _ = s.apps.changes().stopped() => Err(ApiError::Unavailable("the deploy service is restarting".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::with_port;

    #[test]
    fn addresses_get_the_port() {
        let at = |a: &str| with_port(a, 8091);
        assert_eq!(at("203.0.113.7").as_deref(), Some("203.0.113.7:8091"));
        assert_eq!(at("::ffff:203.0.113.7").as_deref(), Some("203.0.113.7:8091"));
        assert_eq!(at("2001:db8::7").as_deref(), Some("[2001:db8::7]:8091"));
        assert_eq!(at("[2001:db8::7]:9000").as_deref(), Some("[2001:db8::7]:9000"));
        assert_eq!(at("eu.example.com").as_deref(), Some("eu.example.com:8091"));
        assert_eq!(at("eu.example.com:9000").as_deref(), Some("eu.example.com:9000"));
        for bad in ["", "a b", "http://x", "x:port", "x/y:1", "[nope]:1"] {
            assert_eq!(at(bad), None, "{bad}");
        }
    }
}
