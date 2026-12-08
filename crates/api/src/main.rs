//! `api`: the deploy service.
//!
//! ```text
//! api                            serve (API_ADDR, default 127.0.0.1:8100)
//! api user add <email> [--admin] add a user and print their first token
//! api node add <name>            add a node and print its token
//! api openapi                    print the OpenAPI document
//! ```


use clap::{Parser, Subcommand};

use api::config::Config;
use api::nodes::model::CreateNode;
use api::state::AppState;
use api::users::model::CreateUser;
use store::bucket::Bucket;

#[derive(Parser)]
#[command(name = "api", version = store::VERSION, about = "The deploy service for dod")]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Serve the API (the default).
    Serve,
    /// Manage users from the server itself (the first admin starts here).
    User {
        #[command(subcommand)]
        cmd: UserCmd,
    },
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
    /// Print the OpenAPI document (JSON).
    Openapi,
}

#[derive(Subcommand)]
enum NodeCmd {
    /// Add a node, and print the token for its RUNTIME_NODE_TOKEN.
    Add { name: String },
}

#[derive(Subcommand)]
enum AppCmd {
    /// Give a team the apps in the bucket that no team owns yet (deployed
    /// straight to the bucket): all of them, or the ones named.
    Adopt { team: String, names: Vec<String> },
}

#[derive(Subcommand)]
enum UserCmd {
    /// Add a user with a personal team, and print their first token.
    Add {
        email: String,
        /// Can manage users and every team.
        #[arg(long)]
        admin: bool,
    },
    /// Set someone's password: typed without echo, or read from stdin.
    Password { email: String },
}

/// A new password: typed twice without echo, or one line from stdin.
fn read_password(email: &str) -> Result<String, String> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).map_err(|e| format!("reading the password: {e}"))?;
        return Ok(line.trim_end_matches(['\r', '\n']).to_string());
    }
    let pw = rpassword::prompt_password(format!("new password for {email}: ")).map_err(|e| e.to_string())?;
    let again = rpassword::prompt_password("again: ").map_err(|e| e.to_string())?;
    if pw != again {
        return Err("the two passwords differ".into());
    }
    Ok(pw)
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
    let db = api::db::open(&cfg.database_url).await.map_err(|e| format!("database {}: {e}", cfg.database_url))?;
    let bucket = Bucket::new(store::blob::open(&cfg.bucket)?);
    let describe = bucket.store.describe();
    let (master, key_from) = cfg.master_key()?;
    let mail = api::mail::MailConfig::from_env()?;
    let state = AppState::new(db, bucket, master, cfg.tmp_dir.clone(), cfg.max_build, &cfg.public_url, cfg.app_url.clone())
        .with_mailer(api::mail::Mailer::new(&mail)?)
        .with_site_origins(cfg.site_origins.clone());

    match cmd {
        Cmd::Openapi => unreachable!(),
        Cmd::User { cmd: UserCmd::Add { email, admin } } => {
            let u = state.users.create(None, CreateUser { email, admin }).await.map_err(|e| e.to_string())?;
            println!("added {}{} (team {})", u.user.email, if admin { ", admin" } else { "" }, u.team);
            if u.emailed {
                println!("emailed {} a link to set a password", u.user.email);
            }
            println!("set a password (link good for 7 days): {}", u.setup_url);
            println!("then sign in from a terminal: dod login --api {}", cfg.public_url);
            println!("(no browser on that machine? dod login --token {})", u.token);
            Ok(())
        }
        Cmd::User { cmd: UserCmd::Password { email } } => {
            let pw = read_password(&email)?;
            state.users.set_password(&email, &pw).await.map_err(|e| e.to_string())?;
            println!("password set for {}", email.trim().to_lowercase());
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
        Cmd::Node { cmd: NodeCmd::Add { name } } => {
            let n = state.nodes.create(None, CreateNode { name }).await.map_err(|e| e.to_string())?;
            println!("added node {}", n.node.name);
            println!("token: {}", n.token);
            println!("it's shown only now. On the node, set RUNTIME_API=http://<this server> and RUNTIME_NODE_TOKEN=<token>");
            Ok(())
        }
        Cmd::Serve => {
            let users = state.users.count().await.map_err(|e| e.to_string())?;
            let listener = tokio::net::TcpListener::bind(cfg.addr).await.map_err(|e| format!("{}: {e}", cfg.addr))?;
            println!("api on http://{} (docs: /docs)", cfg.addr);
            println!("  public   {}", cfg.public_url);
            if let Some(u) = &cfg.app_url {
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
                Some(d) => println!("  console  {} (at {})", d.display(), cfg.public_url),
                None => println!("  console  not served (API_CONSOLE_DIR is unset): plain sign-in pages"),
            }
            if users == 0 {
                println!("  no users yet: add the first admin with `api user add you@example.com --admin`");
            }
            let app = api::app::with_console(state, cfg.console_dir.as_deref());
            // Connect info: the client's address, for throttling sign-ins.
            axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .with_graceful_shutdown(async {
                    let _ = tokio::signal::ctrl_c().await;
                })
                .await
                .map_err(|e| e.to_string())
        }
    }
}
