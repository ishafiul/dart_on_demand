//! A Postgres connection pool in the node, so an app that wakes up doesn't
//! pay for a new connection to its database (TCP, TLS and login, often tens
//! of ms or more) and its copies share a few connections.
//!
//! An app declares `[[postgres]] binding = "DB"`; its secret `DB` holds the
//! real URL. The app never sees it: it gets a local URL in `DB` instead,
//! - a Unix socket in its private folder (identity: only it can reach it), and
//! - with network on, a loopback TCP port too, for clients without Unix
//!   sockets (Serverpod), with a random password that identifies the app.
//!
//! Session pooling: a connection is the app's from its login to its
//! disconnect, then reset (`ROLLBACK`, `DISCARD ALL`) and kept warm for the
//! next. Pools are per app, never shared. See `addr` for which hosts the node
//! connects to, and `server` for TLS (certificates are checked by default).

pub mod addr;
pub mod pool;
pub mod proto;
pub mod server;
pub mod url;

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use bytes::BytesMut;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, UnixListener};
use tokio::task::JoinHandle;

use self::pool::Pool;
use self::proto::{First, Framer};
use self::url::DbUrl;
use store::settings::PostgresBinding;

/// One app process asking for its databases.
pub struct AppDbs<'a> {
    pub app: &'a str,
    /// Its `[[postgres]]` bindings.
    pub bindings: &'a [PostgresBinding],
    /// Its environment and secrets: each binding's real URL is here, under
    /// the binding's name.
    pub env: &'a BTreeMap<String, String>,
    /// It may use the network (so it gets the loopback TCP port too).
    pub network: bool,
}

/// The node's pool settings (`RUNTIME_PG_*`).
#[derive(Clone, Debug)]
pub struct PgConfig {
    /// Loopback address for apps that can't use a Unix socket; None: off.
    pub listen: Option<String>,
    /// Databases on private or loopback addresses are allowed.
    pub allow_private: bool,
    /// Connections per app and database on this node, unless the binding
    /// sets its own.
    pub max_connections: usize,
    /// Idle connections close after this long.
    pub idle: Duration,
    /// How long a session waits for a free connection.
    pub wait: Duration,
    /// The folder of CA files an app's URL may name (`sslrootcert`).
    pub ca_dir: PathBuf,
}

/// A connection's (process id, secret key), for cancelling its query.
type CancelKey = (i32, i32);

/// How long a session that lost its app may take to finish its last query
/// before its connection is closed instead of reused.
const DRAIN: Duration = Duration::from_secs(5);

struct Entry {
    url: DbUrl,
    pool: Arc<Pool>,
    /// The TCP password that identifies this app and binding.
    token: String,
}

pub struct Postgres {
    pub cfg: PgConfig,
    /// (app, binding) -> its pool.
    pools: Mutex<HashMap<(String, String), Entry>>,
    /// TCP password -> pool.
    tokens: Mutex<HashMap<String, Arc<Pool>>>,
    /// The key a session was given -> its pool and the real connection's key.
    cancels: Mutex<HashMap<CancelKey, (Arc<Pool>, CancelKey)>>,
    tcp: OnceLock<SocketAddr>,
}

/// An app process's sockets, closed when it stops (its pools stay).
pub struct Serving(Vec<JoinHandle<()>>);

impl Drop for Serving {
    fn drop(&mut self) {
        for h in &self.0 {
            h.abort();
        }
    }
}

impl Postgres {
    pub fn new(cfg: PgConfig) -> Postgres {
        Postgres {
            cfg,
            pools: Mutex::default(),
            tokens: Mutex::default(),
            cancels: Mutex::default(),
            tcp: OnceLock::new(),
        }
    }

    /// Opens the loopback TCP listener, if configured.
    pub async fn listen(self: &Arc<Self>) -> Result<(), String> {
        let Some(addr) = &self.cfg.listen else { return Ok(()) };
        let l = TcpListener::bind(addr).await.map_err(|e| format!("RUNTIME_PG_LISTEN {addr}: {e}"))?;
        let local = l.local_addr().map_err(|e| e.to_string())?;
        if !local.ip().is_loopback() {
            return Err(format!("RUNTIME_PG_LISTEN {addr}: must be a loopback address"));
        }
        let _ = self.tcp.set(local);
        let me = self.clone();
        tokio::spawn(async move {
            let mut errors = nodelog::AcceptErrors::default();
            loop {
                let (s, _) = match l.accept().await {
                    Ok(c) => c,
                    Err(e) => {
                        tokio::time::sleep(errors.pause("the Postgres pool's port", &e)).await;
                        continue;
                    }
                };
                let _ = s.set_nodelay(true);
                tokio::spawn(me.clone().session(s, None));
            }
        });
        Ok(())
    }

    pub fn tcp_addr(&self) -> Option<SocketAddr> {
        self.tcp.get().copied()
    }

    /// Every 30 s, closes connections idle for `idle`.
    pub async fn close_idle(self: Arc<Self>) {
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            let pools: Vec<Arc<Pool>> = self.pools.lock().unwrap().values().map(|e| e.pool.clone()).collect();
            for p in pools {
                p.close_idle();
            }
        }
    }

    /// The pool for one of an app's bindings, made on first use (or anew
    /// when its URL changed), and its TCP password. A new `max` applies to the
    /// pool there is.
    fn pool_for(&self, app: &str, binding: &str, max: Option<usize>, raw: &str) -> Result<(Arc<Pool>, String), String> {
        let url = DbUrl::parse(binding, raw)?;
        let max = max.unwrap_or(self.cfg.max_connections);
        let key = (app.to_string(), binding.to_string());
        let same = |e: &&Entry| e.url == url;
        if let Some(e) = self.pools.lock().unwrap().get(&key).filter(same) {
            e.pool.set_max(max);
            return Ok((e.pool.clone(), e.token.clone()));
        }
        // Reads a file: not while holding the lock.
        let target = server::Target::new(url.clone(), app, self.cfg.allow_private, &self.cfg.ca_dir)
            .map_err(|e| format!("postgres {binding}: {e}"))?;
        let mut pools = self.pools.lock().unwrap();
        if let Some(e) = pools.get(&key).filter(same) {
            e.pool.set_max(max);
            return Ok((e.pool.clone(), e.token.clone())); // made meanwhile
        }
        let pool = Arc::new(Pool::new(binding, target, max, self.cfg.wait, self.cfg.idle));
        let token = random_hex(16);
        let mut tokens = self.tokens.lock().unwrap();
        if let Some(old) = pools.insert(key, Entry { url, pool: pool.clone(), token: token.clone() }) {
            tokens.remove(&old.token);
        }
        tokens.insert(token.clone(), pool.clone());
        Ok((pool, token))
    }

    /// Closes a removed app's pools and forgets its passwords.
    pub fn forget(&self, app: &str) {
        let mut pools = self.pools.lock().unwrap();
        let mut tokens = self.tokens.lock().unwrap();
        pools.retain(|(a, _), e| {
            let keep = a != app;
            if !keep {
                tokens.remove(&e.token);
            }
            keep
        });
    }

    /// For an app process starting in `dir`: a socket per `[[postgres]]`
    /// binding, and the variables that replace the real URLs.
    pub fn serve(self: &Arc<Self>, spec: &AppDbs, dir: &Path) -> Result<(Serving, BTreeMap<String, String>), String> {
        let mut handles = Vec::new();
        let mut env = BTreeMap::new();
        for (i, b) in spec.bindings.iter().enumerate() {
            let name = &b.binding;
            let raw = spec.env.get(name).ok_or_else(|| {
                format!("postgres {name}: its URL isn't set; set it as a secret: dod env set {name} postgres://user:password@host/database")
            })?;
            let (pool, token) = self.pool_for(spec.app, name, b.max_connections, raw)?;
            let sock_dir = dir.join(format!("pg{i}"));
            std::fs::create_dir_all(&sock_dir).map_err(|e| format!("create {}: {e}", sock_dir.display()))?;
            let sock = sock_dir.join(".s.PGSQL.5432");
            let l = UnixListener::bind(&sock).map_err(|e| format!("postgres socket {}: {e}", sock.display()))?;
            let me = self.clone();
            handles.push(tokio::spawn(async move {
                let mut errors = nodelog::AcceptErrors::default();
                loop {
                    let (s, _) = match l.accept().await {
                        Ok(c) => c,
                        Err(e) => {
                            tokio::time::sleep(errors.pause("an app's Postgres socket", &e)).await;
                            continue;
                        }
                    };
                    tokio::spawn(me.clone().session(s, Some(pool.clone())));
                }
            }));
            let u = &self.pools.lock().unwrap()[&(spec.app.to_string(), name.clone())].url;
            let (user, db) = (enc(&u.user), enc(&u.database));
            let sock_s = sock.display().to_string();
            // package:postgres takes the socket file itself as host.
            env.insert(name.clone(), format!("postgres://{user}@/{db}?host={}&sslmode=disable", enc(&sock_s)));
            env.insert(format!("{name}_SOCKET"), sock_s);
            env.insert(format!("{name}_SOCKET_DIR"), sock_dir.display().to_string());
            env.insert(format!("{name}_USER"), u.user.clone());
            env.insert(format!("{name}_NAME"), u.database.clone());
            if let (Some(tcp), true) = (self.tcp_addr(), spec.network) {
                env.insert(format!("{name}_HOST"), tcp.ip().to_string());
                env.insert(format!("{name}_PORT"), tcp.port().to_string());
                env.insert(format!("{name}_PASSWORD"), token.clone());
                env.insert(format!("{name}_TCP_URL"), format!("postgres://{user}:{token}@{tcp}/{db}?sslmode=disable"));
            }
        }
        Ok((Serving(handles), env))
    }

    /// One app connection: startup, then a pooled connection until it leaves.
    async fn session<C: AsyncRead + AsyncWrite + Unpin + Send>(self: Arc<Self>, mut c: C, pool: Option<Arc<Pool>>) {
        if let Err((code, msg)) = self.run_session(&mut c, pool).await {
            let mut b = BytesMut::new();
            proto::error(&mut b, code, &msg);
            let _ = c.write_all(&b).await;
        }
    }

    async fn run_session<C: AsyncRead + AsyncWrite + Unpin>(&self, c: &mut C, pool: Option<Arc<Pool>>) -> Result<(), (&'static str, String)> {
        let io = |e: std::io::Error| ("08006", e.to_string());
        let params = loop {
            match proto::read_first(c).await.map_err(|e| ("08P01", e))? {
                First::Encryption => c.write_all(b"N").await.map_err(io)?,
                First::Cancel { pid, key } => {
                    let found = self.cancels.lock().unwrap().get(&(pid, key)).cloned();
                    if let Some((pool, real)) = found {
                        let _ = pool.target.cancel(real).await;
                    }
                    return Ok(());
                }
                First::Startup { version: proto::PROTOCOL_3, params } => break params,
                First::Startup { .. } => return Err(("08P01", "only protocol 3.0 is supported".into())),
            }
        };
        if params.iter().any(|(k, _)| k == "replication") {
            return Err(("0A000", "replication isn't supported through the node's pool".into()));
        }
        let wanted = settings(&params).map_err(|e| ("0A000", e))?;
        let pool = match pool {
            Some(p) => p,
            None => {
                // Over TCP the password says which app this is.
                let mut b = BytesMut::new();
                proto::auth_cleartext(&mut b);
                c.write_all(&b).await.map_err(io)?;
                let (kind, body) = proto::read_message(c, 1024).await.map_err(|e| ("08P01", e))?;
                let token = std::str::from_utf8(body.strip_suffix(&[0]).unwrap_or(&body)).unwrap_or("");
                let found = (kind == b'p').then(|| self.tokens.lock().unwrap().get(token).cloned()).flatten();
                found.ok_or(("28P01", "password authentication failed: use the password in <BINDING>_PASSWORD".to_string()))?
            }
        };
        let mut lent = pool.get().await.map_err(|e| ("53300", format!("postgres {}: {e}", pool.binding)))?;
        let mut reported = lent.conn().params.clone();
        // The app's own settings from its startup (client_encoding, ...).
        let sets: Vec<String> = wanted
            .iter()
            .filter(|(k, v)| !reported.iter().any(|(rk, rv)| rk.eq_ignore_ascii_case(k) && rv == v))
            .map(|(k, v)| format!("SET {k} TO '{}'", v.replace('\'', "''")))
            .collect();
        if !sets.is_empty() {
            match lent.conn().simple(&sets.join("; ")).await {
                Ok((changed, _)) => {
                    for (k, v) in changed {
                        match reported.iter_mut().find(|(rk, _)| *rk == k) {
                            Some(r) => r.1 = v,
                            None => reported.push((k, v)),
                        }
                    }
                }
                Err(e) => {
                    lent.give_back(b'E').await;
                    return Err(("22023", e));
                }
            }
        }
        let (pid, key) = (random_i32().abs(), random_i32());
        let mut b = BytesMut::new();
        proto::auth_ok(&mut b);
        for (k, v) in &reported {
            proto::parameter_status(&mut b, k, v);
        }
        proto::backend_key(&mut b, pid, key);
        proto::ready(&mut b, b'I');
        c.write_all(&b).await.map_err(io)?;
        if let Some(real) = lent.conn().key {
            self.cancels.lock().unwrap().insert((pid, key), (pool.clone(), real));
        }
        let outcome = relay(c, &mut lent.conn().io).await;
        self.cancels.lock().unwrap().remove(&(pid, key));
        match outcome {
            Some(status) => lent.give_back(status).await,
            None => drop(lent), // closes it
        }
        Ok(())
    }
}

/// Copies messages both ways until the app leaves. Some(status) when the
/// connection is between queries (answered all it was asked), so it can be
/// reset and reused; None when its state isn't known.
async fn relay<C, S>(client: &mut C, server: &mut S) -> Option<u8>
where
    C: AsyncRead + AsyncWrite + Unpin,
    S: AsyncRead + AsyncWrite + Unpin + ?Sized,
{
    let (mut cbuf, mut sbuf) = (BytesMut::with_capacity(8192), BytesMut::with_capacity(16384));
    let (mut cf, mut sf) = (Framer::default(), Framer::default());
    let (mut asked, mut answered, mut status) = (0u64, 0u64, b'I');
    let mut gone: Option<tokio::time::Instant> = None;
    loop {
        if gone.is_some() && answered == asked && sf.at_boundary() {
            return Some(status);
        }
        tokio::select! {
            r = client.read_buf(&mut cbuf), if gone.is_none() => match r {
                Ok(n) if n > 0 => {
                    let s = cf.scan(&cbuf).ok()?;
                    asked += s.requests;
                    if s.end > 0 {
                        let chunk = cbuf.split_to(s.end);
                        server.write_all(&chunk).await.ok()?;
                    }
                    if s.terminate {
                        gone = Some(tokio::time::Instant::now() + DRAIN);
                    }
                }
                _ => {
                    // Left mid-message: the server has half a request.
                    if !cbuf.is_empty() || !cf.at_boundary() {
                        return None;
                    }
                    gone = Some(tokio::time::Instant::now() + DRAIN);
                }
            },
            r = server.read_buf(&mut sbuf) => match r {
                Ok(n) if n > 0 => {
                    let s = sf.scan(&sbuf).ok()?;
                    answered += s.ready;
                    if let Some(st) = s.status {
                        status = st;
                    }
                    let chunk = sbuf.split_to(s.end);
                    if gone.is_none() && client.write_all(&chunk).await.is_err() {
                        gone = Some(tokio::time::Instant::now() + DRAIN);
                    }
                }
                _ => return None,
            },
            _ = tokio::time::sleep_until(gone.unwrap_or_else(tokio::time::Instant::now)), if gone.is_some() => return None,
        }
    }
}

/// The settings an app's startup asks for, as (name, value): its parameters
/// besides user and database, and `-c name=value` in `options`.
fn settings(params: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
    let valid = |k: &str| {
        !k.is_empty()
            && k.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
    };
    let mut out = Vec::new();
    for (k, v) in params {
        match k.as_str() {
            "user" | "database" => {}
            "options" => {
                let mut words = v.split_whitespace();
                while let Some(w) = words.next() {
                    let kv = match w {
                        "-c" => words.next().unwrap_or(""),
                        w if w.starts_with("-c") => &w[2..],
                        w if w.starts_with("--") => &w[2..],
                        w => return Err(format!("startup option {w:?} isn't supported through the node's pool")),
                    };
                    let (name, value) = kv.split_once('=').ok_or_else(|| format!("startup option {kv:?} needs name=value"))?;
                    if !valid(name) {
                        return Err(format!("{name:?} isn't a setting name"));
                    }
                    out.push((name.to_string(), value.to_string()));
                }
            }
            k if valid(k) => out.push((k.to_string(), v.clone())),
            k => return Err(format!("{k:?} isn't a setting name")),
        }
    }
    Ok(out)
}

/// For values put in a URL.
fn enc(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

fn random_hex(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    getrandom::fill(&mut b).expect("random bytes");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn random_i32() -> i32 {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).expect("random bytes");
    i32::from_be_bytes(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_settings() {
        let p = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        let s = settings(&p(&[("user", "x"), ("database", "y"), ("client_encoding", "UTF8"), ("options", "-c search_path=app --statement_timeout=5s")])).unwrap();
        assert_eq!(s, p(&[("client_encoding", "UTF8"), ("search_path", "app"), ("statement_timeout", "5s")]));
        assert!(settings(&p(&[("options", "-x")])).is_err());
        assert!(settings(&p(&[("bad name;", "1")])).is_err());
        assert!(settings(&p(&[("options", "-c a;b=1")])).is_err());
    }
}
