//! `api`: the deploy service.
//!
//! ```text
//! api                            serve (API_ADDR, default 127.0.0.1:8100)
//! api node add <name>            add a node and print its token
//! api bucket copy <to>           copy every object to another bucket
//! api bucket check <url>         create the bucket if needed, write and read a test object
//! api app adopt <team> [names]   give a team the apps no team owns
//! api user recover <email>       a way back in: a password link, two-step sign-in off
//! api backup                     back up the database and the secrets key to the bucket
//! api backup --to <file>         into a file (`-`: standard output)
//! api backup list                the backups there are
//! api backup key                 print the recovery key, which opens them
//! api restore <backup>           put one back: `latest`, a name, or a file
//! api take-over                  this server has the bucket again, not the one that replaced it
//! api openapi                    print the OpenAPI document
//! ```
//!
//! People are managed in the console. On a server with no accounts, `api`
//! prints a link to create the first admin in the browser (see `setup`).


use std::sync::Arc;

use clap::{Parser, Subcommand};

use api::config::Config;
use api::main_server::Place;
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
    /// Help someone sign in, from the server itself.
    User {
        #[command(subcommand)]
        cmd: UserCmd,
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
    /// Back up the database (accounts, teams, tokens, domains, app secrets)
    /// and the secrets key, encrypted, to backups/ in the bucket. The deploy
    /// service does it every day by itself. Apps and their data are in the
    /// bucket already and aren't part of it.
    #[command(args_conflicts_with_subcommands = true)]
    Backup {
        /// Write it to this file instead; `-` for standard output.
        #[arg(long)]
        to: Option<String>,
        #[command(subcommand)]
        cmd: Option<BackupCmd>,
    },
    /// Put a backup back, with the deploy service stopped. Needs the
    /// recovery key in API_BACKUP_KEY, unless it's this server's own.
    Restore {
        /// `latest`, a name from `api backup list`, a file (with a / in its
        /// path), or `-` for standard input.
        backup: String,
        /// Replace the accounts this server has. They are kept in a file
        /// beside the new ones.
        #[arg(long)]
        replace: bool,
    },
    /// Take the bucket back from a deploy service that replaced this one
    /// (after a restore on another machine). Stop the other one first; this
    /// one has the bucket from its next start.
    TakeOver,
    /// Print the OpenAPI document (JSON).
    Openapi,
}

#[derive(Subcommand)]
enum BackupCmd {
    /// The backups there are, newest first.
    List,
    /// Print the recovery key. Keep it off this server, in a password
    /// manager for example: no backup can be opened without it.
    Key,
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
enum UserCmd {
    /// For someone locked out whom no admin can help: turns off their
    /// two-step sign-in, and prints a link to set a new password.
    Recover { email: String },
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
    match &cmd {
        Cmd::Restore { backup, replace } => return restore(&cfg, backup, *replace).await,
        Cmd::Backup { cmd: Some(BackupCmd::List), .. } => return list_backups(&cfg),
        _ => {}
    }
    let db = api::db::open(&cfg.database_url).await.map_err(|e| format!("database {}: {e}", cfg.database_url))?;
    let bucket = Bucket::new(store::blob::open(&cfg.bucket)?);
    let describe = bucket.store.describe();
    let main = api::main_server::MainServer::new(db.clone(), bucket.store.clone(), &cfg.public_url);
    let (master, key_from) = cfg.master_key()?;
    let mail = api::mail::MailConfig::from_env()?;
    let sso = api::sso::SsoConfig::from_env()?;
    let fleet = api::nodes::Fleet {
        bucket: cfg.bucket.clone(),
        s3: match cfg.bucket.starts_with("s3://") {
            true => Some(store::blob::S3Config::from_env_prefixed("")?),
            false => None,
        },
    };
    let (backup_store, same_machine) = cfg.backup_store()?;
    let backups = api::backup::BackupConfig {
        store: backup_store,
        same_machine,
        key: cfg.recovery_key()?,
        daily: cfg.backup_daily,
        keep: cfg.keep_backups,
        tmp_dir: cfg.tmp_dir.clone(),
        version: store::VERSION.to_string(),
    };
    let database = db.clone();
    let state = AppState::new(db, bucket, master, cfg.tmp_dir.clone(), cfg.max_build, &cfg.public_url, cfg.app_url.clone())
        .with_fleet(fleet)
        .with_kept_logs(cfg.keep_logs)
        .with_maximums(cfg.memory, cfg.maximums.clone())
        .with_updates(api::updates::UpdateConfig { repo: cfg.releases_repo.clone(), current: store::VERSION.to_string() })
        .with_backups(backups)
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
        .with_sso(sso.clone())
        .with_site_origins(cfg.site_origins.clone())
        .with_metrics(cfg.metrics_token.clone());

    match cmd {
        Cmd::Openapi | Cmd::Bucket { .. } | Cmd::Restore { .. } | Cmd::Backup { cmd: Some(BackupCmd::List), .. } => unreachable!(),
        Cmd::Backup { cmd: Some(BackupCmd::Key), .. } => {
            println!("{}", state.backups.show_key().await.map_err(|e| e.to_string())?);
            eprintln!("Keep this recovery key off this server, in a password manager for example. Backups can't be opened without it.");
            Ok(())
        }
        Cmd::Backup { to: None, .. } => {
            println!("{}", state.backups.run().await.map_err(|e| e.to_string())?);
            Ok(())
        }
        Cmd::Backup { to: Some(to), .. } => {
            let data = state.backups.pack().await.map_err(|e| e.to_string())?;
            match to.as_str() {
                "-" => std::io::Write::write_all(&mut std::io::stdout(), &data).map_err(|e| e.to_string())?,
                file => {
                    api::backup::restore::write_private(file.as_ref(), &data).map_err(|e| format!("{file}: {e}"))?;
                    println!("{file}");
                }
            }
            eprintln!("It opens with this server's recovery key: api backup key");
            Ok(())
        }
        Cmd::App { cmd: AppCmd::Adopt { team, names } } => {
            let adopted = state.apps.adopt(&team, names).await.map_err(|e| e.to_string())?;
            match adopted.as_slice() {
                [] => println!("nothing to adopt: every app in the bucket has a team"),
                a => println!("team {team} now owns {}", a.join(", ")),
            }
            Ok(())
        }
        Cmd::User { cmd: UserCmd::Recover { email } } => {
            let link = state.users.recover(&email).await.map_err(|e| e.to_string())?;
            println!("{link}");
            eprintln!("It works once, for 7 days, and ends the account's sessions and API tokens. Two-step sign-in is off for {email}: set it up again afterwards.");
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
        Cmd::TakeOver => {
            api::main_server::claim(&database).await.map_err(|e| e.to_string())?;
            println!("this server has the bucket from its next start (systemctl restart dod-api)");
            Ok(())
        }
        Cmd::Serve => {
            // A folder is this machine's alone.
            if cfg.bucket.starts_with("s3://") {
                match main.look().await {
                    Ok(Place::Main) => {}
                    Ok(Place::Replaced { by }) => stop_replaced(&by),
                    Ok(Place::New { other }) => {
                        let why = format!(
                            "this bucket has a deploy service already: {other}. To replace it with this server, with its accounts: \
                             dod-server restore latest. To start over without them: dod-server take-over, and restart this one"
                        );
                        println!("  {why}");
                        state.setup.refuse(&why);
                    }
                    // Then the bucket is down, and this may well be its server.
                    Err(e) => eprintln!("  can't check whose the bucket is: {e}"),
                }
                tokio::spawn(async move { stop_replaced(&main.replaced().await) });
            }
            let code_file = cfg.secret_key_file.parent().map(|d| d.join(api::setup::CODE_FILE));
            let setup_code = state.setup.prepare(code_file.as_deref()).await.map_err(|e| e.to_string())?;
            state.domains.load().await.map_err(|e| e.to_string())?;
            state.updates.watch();
            state.backups.watch();
            state.alerts.watch(state.clone());
            state.drains.watch();
            api::cleanup::watch(database, state.apps.clone(), state.previews.clone(), state.kv.clone(), cfg.keep_events, cfg.keep_versions);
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
            println!("  sign-in  {}", sso.describe());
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

/// Everything stops with it: also the daily work that deletes things.
fn stop_replaced(by: &str) -> ! {
    eprintln!("{}", api::main_server::stopped(by));
    std::process::exit(api::main_server::REPLACED)
}

fn list_backups(cfg: &Config) -> Result<(), String> {
    let (store, _) = cfg.backup_store()?;
    let names = api::backup::list(&*store)?;
    if names.is_empty() {
        eprintln!("no backups in {} yet", store.describe());
    }
    names.iter().for_each(|n| println!("{n}"));
    Ok(())
}

/// `api restore <backup>`.
async fn restore(cfg: &Config, from: &str, replace: bool) -> Result<(), String> {
    let database = api::db::file(&cfg.database_url).ok_or_else(|| format!("DATABASE_URL={}: only a sqlite:// file can be restored", cfg.database_url))?;
    // Its open database would go on being used, under the old one's name.
    if tokio::net::TcpStream::connect(cfg.addr).await.is_ok() {
        return Err(format!("something answers at {}: stop the deploy service first (systemctl stop dod-api)", cfg.addr));
    }
    if cfg.secret_key.is_some() {
        return Err("API_SECRET_KEY is set, and the backup brings its own key: unset it, so the key in API_SECRET_KEY_FILE is used".into());
    }
    let key = cfg.recovery_key()?;
    // Without one given, it's this server's: right only on the server the
    // backup is from.
    let hint = |e: String| match cfg.backup_key {
        None if e.contains("recovery key") => format!("{e}. Put the right one in API_BACKUP_KEY"),
        _ => e,
    };
    let (name, data) = match from {
        "-" => {
            let mut data = Vec::new();
            std::io::Read::read_to_end(&mut std::io::stdin(), &mut data).map_err(|e| e.to_string())?;
            ("the backup".to_string(), data)
        }
        file if file.contains('/') => (file.to_string(), std::fs::read(file).map_err(|e| format!("{file}: {e}"))?),
        name => api::backup::fetch(&*cfg.backup_store()?.0, name, &key).map_err(hint)?,
    };
    let done = api::backup::restore::Restore {
        backup: &data,
        key: &key,
        database,
        secret_key_file: cfg.secret_key_file.clone(),
        backup_key_file: cfg.backup_key_file.clone(),
        replace,
        node_token: std::env::var("RUNTIME_NODE_TOKEN").ok().filter(|t| !t.is_empty()),
    }
    .run()
    .await
    .map_err(hint)?;
    println!("restored {name}, made {}: {} accounts, {} apps", done.made_at.format("%Y-%m-%d %H:%M UTC"), done.users, done.apps);
    if let Some(node) = &done.main_node {
        println!("  this machine takes the place of the main node, {node}");
    }
    if done.unknown_node {
        println!("  the backup doesn't know this machine's node: api node add <name>, and put its token in RUNTIME_NODE_TOKEN (/etc/dod/node.env)");
    }
    for f in &done.kept {
        println!("  what was here before is in {}", f.display());
    }
    println!("  everyone signs in again; API tokens work as they did then");
    Ok(())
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
