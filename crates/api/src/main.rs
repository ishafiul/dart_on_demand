//! `api`: the deploy service.
//!
//! ```text
//! api                            serve (API_ADDR, default 127.0.0.1:8100)
//! api node add <name>            add a node and print its token
//! api bucket copy <to>           copy every object to another bucket
//! api bucket check <url>         create the bucket if needed, write and read a test object
//! api app adopt <team> [names]   give a team the apps no team owns
//! api openapi                    print the OpenAPI document
//! ```
//!
//! People are managed in the console. On a server with no accounts, `api`
//! prints a link to create the first admin in the browser (see `setup`).


use std::sync::Arc;

use clap::{Parser, Subcommand};

use api::config::Config;
use api::nodes::model::CreateNode;
use api::state::AppState;
use store::bucket::Bucket;

#[derive(Parser)]
#[command(name = "api", version = store::VERSION, about = "The deploy service for dod")]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

/// How long requests in progress may take once the service is told to stop.
const STOP_WITHIN: std::time::Duration = std::time::Duration::from_secs(20);

#[derive(Subcommand)]
enum Cmd {
    /// Serve the API (the default).
    Serve,
    /// Manage apps from the server itself.
    App {
        #[command(subcommand)]
        cmd: AppCmd,
    },
    /// Manage nodes from the server itself.
    Node {
        #[command(subcommand)]
        cmd: NodeCmd,
    },
    /// Copy apps between buckets.
    Bucket {
        #[command(subcommand)]
        cmd: BucketCmd,
    },
    /// Print the OpenAPI document (JSON).
    Openapi,
}

#[derive(Subcommand)]
enum BucketCmd {
    /// Copy every object from RUNTIME_BUCKET to <to>: s3://<name>, with
    /// TO_S3_ENDPOINT, TO_AWS_REGION, TO_AWS_ACCESS_KEY_ID and
    /// TO_AWS_SECRET_ACCESS_KEY (or the usual S3 settings), or a folder.
    /// Stop the services first, so nothing changes meanwhile. Safe to run
    /// again; it changes no settings (`dod-server bucket move` does).
    Copy { to: String },
    /// Check a bucket works before using it: creates it if it doesn't
    /// exist, then writes, reads and deletes a test object. An s3:// bucket
    /// uses the usual S3 settings (S3_ENDPOINT, AWS_REGION, AWS_*).
    Check { url: String },
}

#[derive(Subcommand)]
enum NodeCmd {
    /// Add a node, and print the token for its RUNTIME_NODE_TOKEN.
    Add { name: String },
    /// Mark the node whose token is in RUNTIME_NODE_TOKEN as the main one:
    /// the node on this machine, which can't be paused or removed.
    Main,
}

#[derive(Subcommand)]
enum AppCmd {
    /// Give a team the apps in the bucket that no team owns yet (deployed
    /// straight to the bucket): all of them, or the ones named.
    Adopt { team: String, names: Vec<String> },
}

#[tokio::main]
async fn main() {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("API_LOG").unwrap_or_else(|_| "api=info,tower_http=info".into()),
        )
        .init();
    if let Err(e) = run(Cli::parse().cmd.unwrap_or(Cmd::Serve)).await {
        eprintln!("api: {e}");
        std::process::exit(1);
    }
}

async fn run(cmd: Cmd) -> Result<(), String> {
    if let Cmd::Openapi = cmd {
        println!("{}", api::app::openapi().to_pretty_json().map_err(|e| e.to_string())?);
        return Ok(());
    }
    let cfg = Config::from_env()?;
    if let Cmd::Bucket { cmd: BucketCmd::Copy { to } } = &cmd {
        return copy_bucket(&cfg, to);
    }
    if let Cmd::Bucket { cmd: BucketCmd::Check { url } } = &cmd {
        return check_bucket(url);
    }
    let db = api::db::open(&cfg.database_url).await.map_err(|e| format!("database {}: {e}", cfg.database_url))?;
    let bucket = Bucket::new(store::blob::open(&cfg.bucket)?);
    let describe = bucket.store.describe();
    let (master, key_from) = cfg.master_key()?;
    let mail = api::mail::MailConfig::from_env()?;
    let fleet = api::nodes::Fleet {
        bucket: cfg.bucket.clone(),
        s3: match cfg.bucket.starts_with("s3://") {
            true => Some(store::blob::S3Config::from_env_prefixed("")?),
            false => None,
        },
    };
    let database = db.clone();
    let state = AppState::new(db, bucket, master, cfg.tmp_dir.clone(), cfg.max_build, &cfg.public_url, cfg.app_url.clone())
        .with_fleet(fleet)
        .with_kept_logs(cfg.keep_logs)
        .with_maximums(cfg.maximums.clone())
        .with_updates(api::updates::UpdateConfig { repo: cfg.releases_repo.clone(), current: store::VERSION.to_string() })
        .with_domains(api::domains::DomainConfig {
            caddy_admin: cfg.caddy_admin.clone(),
            public_ip: cfg.public_ip.clone(),
            api_addr: cfg.addr.to_string(),
            node_addr: cfg.node_addr.clone(),
            public_url: cfg.public_url.clone(),
            app_url: cfg.app_url.clone(),
            local_certs: cfg.caddy_local_certs,
            http_port: cfg.caddy_http_port,
            https_port: cfg.caddy_https_port,
        })
        .with_mailer(api::mail::Mailer::new(&mail)?)
        .with_site_origins(cfg.site_origins.clone());

    match cmd {
        Cmd::Openapi | Cmd::Bucket { .. } => unreachable!(),
        Cmd::App { cmd: AppCmd::Adopt { team, names } } => {
            let adopted = state.apps.adopt(&team, names).await.map_err(|e| e.to_string())?;
            match adopted.as_slice() {
                [] => println!("nothing to adopt: every app in the bucket has a team"),
                a => println!("team {team} now owns {}", a.join(", ")),
            }
            Ok(())
        }
        Cmd::Node { cmd: NodeCmd::Main } => {
            let token = std::env::var("RUNTIME_NODE_TOKEN")
                .ok()
                .filter(|t| !t.is_empty())
                .ok_or("set RUNTIME_NODE_TOKEN to the node's token (/etc/dod/node.env)")?;
            let name = state.nodes.mark_main(&token).await.map_err(|e| e.to_string())?;
            println!("{name} is the main node: it can't be paused or removed");
            Ok(())
        }
        Cmd::Node { cmd: NodeCmd::Add { name } } => {
            let n = state.nodes.create(None, CreateNode { name, allow_http: true }).await.map_err(|e| e.to_string())?;
            println!("added node {}", n.node.name);
            println!("token: {}", n.token);
            println!("it's shown only now. On the node, set RUNTIME_API to this service's address (https://, or anyone on the way can read the bucket's keys) and RUNTIME_NODE_TOKEN=<token>");
            Ok(())
        }
        Cmd::Serve => {
            let code_file = cfg.secret_key_file.parent().map(|d| d.join(api::setup::CODE_FILE));
            let setup_code = state.setup.prepare(code_file.as_deref()).await.map_err(|e| e.to_string())?;
            state.domains.load().await.map_err(|e| e.to_string())?;
            state.updates.watch();
            api::cleanup::watch(database, state.apps.clone(), state.kv.clone(), cfg.keep_events, cfg.keep_versions);
            let listener = tokio::net::TcpListener::bind(cfg.addr).await.map_err(|e| format!("{}: {e}", cfg.addr))?;
            // The saved domains: the addresses everyone uses now, and Caddy's
            // configuration once this service answers its questions.
            let domains = state.domains.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                if let Err(e) = domains.start().await {
                    eprintln!("  domains: {e}");
                }
            });
            println!("api on http://{} (docs: /docs)", cfg.addr);
            println!("  public   {}", state.site.public_url());
            if let Some(u) = &state.site.app_url() {
                println!("  apps at  {}", u.pattern());
            }
            println!("  bucket   {describe}");
            println!("  database {}", cfg.database_url);
            println!("  secrets  key from {key_from}");
            println!("  email    {}", mail.describe());
            if !cfg.site_origins.is_empty() {
                println!("  sites    {} may send invite requests (API_SITE_ORIGINS)", cfg.site_origins.join(", "));
            }
            match &cfg.console_dir {
                Some(d) => println!("  console  {} (at {})", d.display(), state.site.public_url()),
                None => println!("  console  not served (API_CONSOLE_DIR is unset): plain sign-in pages"),
            }
            if let Some(code) = &setup_code {
                println!();
                println!("  No accounts yet. Create the first admin in the browser:");
                println!("    {}/welcome?code={code}", state.site.public_url());
                println!();
            }
            // Secrets set before nodes read them from the bucket, or while
            // the bucket was down, or with an env key replaced since: sealed
            // into it now.
            state.secrets.seal_soon();
            let apps = state.apps.clone();
            let app = api::app::with_console(state, cfg.console_dir.as_deref());
            // Connect info: the client's address, for throttling sign-ins.
            let stop = Arc::new(tokio::sync::Notify::new());
            let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).map_err(|e| e.to_string())?;
            let told = stop.clone();
            let serve = axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .with_graceful_shutdown(async move {
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => {}
                        _ = term.recv() => {}
                    }
                    println!("stopping: uploads and deploys in progress have {}s to finish", STOP_WITHIN.as_secs());
                    apps.changes().stop();
                    told.notify_one();
                });
            tokio::select! {
                r = serve => r.map_err(|e| e.to_string()),
                _ = async { stop.notified().await; tokio::time::sleep(STOP_WITHIN).await } => {
                    eprintln!("stopped with requests still open");
                    Ok(())
                }
            }
        }
    }
}

/// `api bucket copy <to>`: every object from RUNTIME_BUCKET into `to`.
fn copy_bucket(cfg: &Config, to: &str) -> Result<(), String> {
    let from = store::blob::open(&cfg.bucket)?;
    let s3 = match to.starts_with("s3://") {
        // TO_* when given, else the usual S3 settings.
        true => Some(
            store::blob::S3Config::from_env_prefixed("TO_").or_else(|_| store::blob::S3Config::from_env_prefixed(""))?,
        ),
        false => None,
    };
    let dest = store::blob::open_with(to, s3.as_ref())?;
    if from.describe() == dest.describe() {
        return Err(format!("{to} is the bucket in use already"));
    }
    println!("copying {} -> {}", from.describe(), dest.describe());
    let mut last = std::time::Instant::now();
    let n = store::blob::copy_all(&*from, &*dest, &cfg.tmp_dir, |done, total, key| {
        if done == total || last.elapsed() > std::time::Duration::from_secs(2) {
            println!("  {done}/{total}  {key}");
            last = std::time::Instant::now();
        }
    })?;
    println!("copied {n} objects, each checked in {}", dest.describe());
    Ok(())
}

/// `api bucket check <url>`: the bucket exists (or is made) and takes writes.
fn check_bucket(url: &str) -> Result<(), String> {
    let b = store::blob::open(url)?;
    b.prepare()?;
    let key = format!("dod-check-{}", std::process::id());
    b.put(&key, b"ok")?;
    let back = b.get(&key)?;
    b.delete(&key)?;
    if back.as_deref() != Some(b"ok".as_slice()) {
        return Err(format!("{}: wrote a test object but couldn't read it back", b.describe()));
    }
    println!("{} works: created if missing, written, read and cleaned up", b.describe());
    Ok(())
}
