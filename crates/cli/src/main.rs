//! `dod`: deploy and manage apps. Runtime nodes serving the bucket pick up
//! changes within a poll.
//!
//! Two ways to reach the bucket:
//! - **the deploy service** (`crates/api`), after `dod login`: it holds the
//!   bucket's keys and checks who may do what ([`remote`]).
//! - **the bucket itself**, with `--bucket` (or `RUNTIME_BUCKET` when not
//!   signed in): for operators on the server, with the bucket's own keys.
//!
//! Neither talks to a node, so deploys work the same with one node or many,
//! and while nodes are down. `dod deploy` in a Dart project folder builds it
//! ([`build`]) first.

mod browser;
mod build;
mod login;
mod remote;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clap::{Parser, Subcommand};

use store::blob;
use store::bucket::{Bucket, Built, Manifest};

use remote::Client;

#[derive(Parser)]
#[command(name = "dod", version, about = "Deploy and manage apps for the runtime", long_about = None)]
struct Cli {
    /// Write to this bucket directly instead of through the deploy service:
    /// s3://<bucket>, a path or file:// (the runtime's RUNTIME_BUCKET). Used
    /// by default from RUNTIME_BUCKET when you're not signed in.
    #[arg(long, global = true, value_name = "URL")]
    bucket: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Sign in: opens the browser, where you sign in and allow dod access.
    Login {
        /// The service, e.g. https://deploy.example.com (default: the last one,
        /// or http://127.0.0.1:8100).
        #[arg(long, env = "DOD_API", value_name = "URL")]
        api: Option<String>,
        /// Use this token instead of the browser (machines without one).
        #[arg(long, env = "DOD_TOKEN", hide_env_values = true)]
        token: Option<String>,
        /// Paste a token instead of using the browser.
        #[arg(long, conflicts_with = "token")]
        paste: bool,
    },
    /// Sign out: revoke this machine's token and forget it.
    Logout,
    /// Who you are signed in as, and your teams.
    Whoami,
    /// Build a Dart project, upload it and make it the app's live version.
    Deploy {
        /// A Dart project folder (default: this one), or an already built .aot file.
        path: Option<PathBuf>,
        /// App name, which becomes <name>.your-domain. Default: `name` in
        /// pubspec.yaml, or the .aot file's name.
        #[arg(long, short)]
        name: Option<String>,
        /// The file with main(). Default: bin/server.dart, bin/main.dart or bin/<name>.dart.
        #[arg(long, value_name = "FILE")]
        entry: Option<PathBuf>,
        /// Limits and env (TOML). Default: app.toml in the project, or
        /// <name>.toml next to an .aot file, if it exists.
        #[arg(long, value_name = "FILE", conflicts_with = "no_settings")]
        settings: Option<PathBuf>,
        /// Deploy with default limits and no env, even if a settings file exists.
        #[arg(long)]
        no_settings: bool,
        /// The team that gets the app on its first deploy (default: your only team).
        #[arg(long, short)]
        team: Option<String>,
    },
    /// Build a Dart project into .dart_tool/dod/<name>.aot without uploading it.
    Build {
        /// A Dart project folder (default: this one).
        path: Option<PathBuf>,
        #[arg(long, value_name = "FILE")]
        entry: Option<PathBuf>,
    },
    /// List deployed apps and their live version.
    Apps,
    /// List an app's versions, newest first (* = live).
    Versions { app: String },
    /// Make an earlier version live: VERSION (a prefix is enough), or the one before.
    Rollback { app: String, version: Option<String> },
    /// Take an app offline. Its versions stay, so it can be rolled back.
    Remove { app: String },
    /// Who deployed, rolled back or removed an app, newest first.
    History { app: String },
    /// An app's env variables and secrets. Values are encrypted and can't be
    /// read back; the app restarts with them.
    #[command(subcommand)]
    Env(EnvCmd),
    /// Your API tokens, e.g. one for CI.
    #[command(subcommand)]
    Token(TokenCmd),
    /// Teams own apps; owners add members.
    #[command(subcommand)]
    Team(TeamCmd),
    /// Accounts (admins only).
    #[command(subcommand)]
    User(UserCmd),
    /// Runtime nodes that may fetch app secrets (admins only).
    #[command(subcommand)]
    Node(NodeCmd),
}

#[derive(Subcommand)]
enum EnvCmd {
    /// List an app's variables: names, never values.
    List {
        /// Default: the Dart project in this folder.
        #[arg(long, short)]
        app: Option<String>,
    },
    /// Set variables: KEY=VALUE, or just KEY to type the value without echo
    /// (keeps secrets out of your shell history).
    Set {
        #[arg(required = true, value_name = "KEY[=VALUE]")]
        vars: Vec<String>,
        #[arg(long, short)]
        app: Option<String>,
        /// The team that gets the app, if it's new.
        #[arg(long, short)]
        team: Option<String>,
    },
    /// Remove variables.
    Unset {
        #[arg(required = true, value_name = "KEY")]
        keys: Vec<String>,
        #[arg(long, short)]
        app: Option<String>,
    },
}

#[derive(Subcommand)]
enum NodeCmd {
    /// List nodes.
    List,
    /// Add a node; prints the token for its RUNTIME_NODE_TOKEN.
    Add { name: String },
    /// Remove a node; its token stops working.
    Remove { name: String },
}

#[derive(Subcommand)]
enum TokenCmd {
    /// List your tokens.
    List,
    /// Create a token; it's shown once.
    Create {
        name: String,
        /// Stop working after this many days.
        #[arg(long, value_name = "DAYS")]
        expires: Option<u32>,
    },
    /// Revoke a token by its id (see `dod token list`).
    Revoke { id: i64 },
}

#[derive(Subcommand)]
enum TeamCmd {
    /// List your teams.
    List,
    /// Create a team; you become its owner.
    Create { name: String },
    /// List a team's members.
    Members { team: String },
    /// Add someone with an account to a team, or change their role.
    Add {
        team: String,
        email: String,
        /// As an owner, who can manage members.
        #[arg(long)]
        owner: bool,
    },
    /// Remove someone from a team (or yourself, to leave it).
    Remove { team: String, email: String },
}

#[derive(Subcommand)]
enum UserCmd {
    /// List every account.
    List,
    /// Add an account; prints a link for them to set a password.
    Add {
        email: String,
        #[arg(long)]
        admin: bool,
    },
    /// A new password link for someone (they forgot it, or the first expired).
    Invite { email: String },
}

/// Where commands go.
enum Backend {
    Api(Client),
    Bucket(Bucket),
}

/// `--bucket` wins; then the saved login; then RUNTIME_BUCKET.
fn backend(flag: Option<&str>) -> Result<Backend, String> {
    if let Some(url) = flag {
        return Ok(Backend::Bucket(Bucket::new(blob::open(url)?)));
    }
    if let Some(l) = login::load() {
        return Ok(Backend::Api(Client::new(&l.api, &l.token)));
    }
    match std::env::var("RUNTIME_BUCKET").ok().filter(|v| !v.is_empty()) {
        Some(url) => Ok(Backend::Bucket(Bucket::new(blob::open(&url)?))),
        None => Err("not signed in: run `dod login --api <url>` with a token from your admin \
                     (on the server itself, --bucket writes to the bucket directly)"
            .into()),
    }
}

fn api(b: Backend) -> Result<Client, String> {
    match b {
        Backend::Api(c) => Ok(c),
        Backend::Bucket(_) => Err("this needs the deploy service: run `dod login --api <url>`".into()),
    }
}

fn main() {
    // .env in this directory or a parent; variables already set win. Its
    // folder is also where the repo's Dart SDK is (.cache/dart-sdk).
    let env_dir = dotenvy::dotenv().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let args = Cli::parse();
    if let Err(e) = run(args.bucket.as_deref(), args.cmd, env_dir.as_deref()) {
        eprintln!("dod: {e}");
        std::process::exit(1);
    }
}

fn run(bucket: Option<&str>, cmd: Cmd, env_dir: Option<&Path>) -> Result<(), String> {
    match cmd {
        Cmd::Build { path, entry } => {
            let project = build::Project::open(&path.unwrap_or_else(|| ".".into()), entry.as_deref())?;
            let out = project.build(&build::Sdk::find(env_dir)?)?;
            let size = std::fs::metadata(&out.aot).map(|m| m.len()).unwrap_or(0);
            println!("built {} ({}, {})", out.aot.display(), mb(size), out.built.target);
            Ok(())
        }
        Cmd::Login { api, token, paste } => sign_in(api, token, paste),
        Cmd::Logout => {
            let revoked = match login::load() {
                Some(l) => Client::new(&l.api, &l.token).revoke_current(),
                None => Ok(()),
            };
            let had = login::forget()?;
            match (had, revoked) {
                (false, _) => println!("you weren't signed in"),
                (true, Ok(())) => println!("signed out; this machine's token is revoked"),
                (true, Err(e)) => println!("signed out here, but the token may still work: {e}"),
            }
            Ok(())
        }
        Cmd::Deploy { path, name, entry, settings, no_settings, team } => {
            let backend = backend(bucket)?;
            let path = path.unwrap_or_else(|| ".".into());
            let is_aot = path.extension().is_some_and(|e| e == "aot");
            let (app, aot, built, default_settings) = if is_aot {
                if entry.is_some() {
                    return Err("--entry is for building a project, not for an .aot file".into());
                }
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
                let app = name.unwrap_or(stem);
                (app, path.clone(), Built::default(), path.with_extension("toml"))
            } else {
                let project = build::Project::open(&path, entry.as_deref())?;
                let out = project.build(&build::Sdk::find(env_dir)?)?;
                let app = name.unwrap_or_else(|| project.name.clone());
                (app, out.aot, out.built, project.dir.join("app.toml"))
            };
            let settings = match (settings, no_settings) {
                (_, true) => None,
                (Some(p), _) => Some(p),
                (None, _) => Some(default_settings).filter(|p| p.is_file()),
            };
            match backend {
                Backend::Bucket(b) => {
                    if team.is_some() {
                        return Err("--team is for the deploy service; the bucket has no teams".into());
                    }
                    deploy(&b, &app, &aot, settings, &built)
                }
                Backend::Api(c) => deploy_api(&c, &app, &aot, settings, &built, team),
            }
        }
        Cmd::Apps => match backend(bucket)? {
            Backend::Bucket(b) => apps(&b),
            Backend::Api(c) => apps_api(&c),
        },
        Cmd::Versions { app } => match backend(bucket)? {
            Backend::Bucket(b) => versions(&b, &app),
            Backend::Api(c) => versions_api(&c, &app),
        },
        Cmd::Rollback { app, version } => {
            let (to, from) = match backend(bucket)? {
                Backend::Bucket(b) => {
                    let (from, to) = b.rollback(&app, version.as_deref(), None)?;
                    (to.version, from.map(|m| m.version))
                }
                Backend::Api(c) => {
                    let r = c.rollback(&app, version.as_deref())?;
                    (r.version, r.previous)
                }
            };
            let was = from.map(|v| format!(" (was {v})")).unwrap_or_default();
            println!("{app}: version {to} is live again{was}");
            Ok(())
        }
        Cmd::Remove { app } => {
            match backend(bucket)? {
                Backend::Bucket(b) => {
                    if !b.remove(&app)? {
                        return Err(format!("{app} is not deployed"));
                    }
                }
                Backend::Api(c) => c.remove(&app)?,
            }
            println!("{app}: removed. Running nodes stop it within a poll; `dod rollback {app}` brings it back.");
            Ok(())
        }
        Cmd::History { app } => history(&api(backend(bucket)?)?, &app),
        Cmd::Whoami => {
            let c = api(backend(bucket)?)?;
            let me = c.me()?;
            println!("{}{} on {}", me.email, if me.admin { " (admin)" } else { "" }, c.describe());
            let teams: Vec<_> = me.teams.iter().map(|t| format!("{} ({})", t.name, t.role)).collect();
            println!("teams: {}", if teams.is_empty() { "none".into() } else { teams.join(", ") });
            println!("permissions: {}", if me.scopes.is_empty() { "your account only".into() } else { me.scopes.join(", ") });
            Ok(())
        }
        Cmd::Env(cmd) => env(&api(backend(bucket)?)?, cmd),
        Cmd::Node(cmd) => nodes(&api(backend(bucket)?)?, cmd),
        Cmd::Token(cmd) => tokens(&api(backend(bucket)?)?, cmd),
        Cmd::Team(cmd) => teams(&api(backend(bucket)?)?, cmd),
        Cmd::User(cmd) => users(&api(backend(bucket)?)?, cmd),
    }
}

fn sign_in(api: Option<String>, token: Option<String>, paste: bool) -> Result<(), String> {
    let saved = login::saved();
    let api = api.or((!saved.api.is_empty()).then_some(saved.api)).unwrap_or_else(|| "http://127.0.0.1:8100".into());
    let api = api.trim_end_matches('/').to_string();
    let token = match (token, paste) {
        (Some(t), _) => t,
        (None, true) => rpassword::prompt_password(format!("token for {api}: ")).map_err(|e| format!("reading the token: {e}"))?,
        (None, false) => browser::login(&api)?,
    };
    let token = token.trim().to_string();
    if token.is_empty() {
        return Err("no token given".into());
    }
    // Check it before saving, and show what it can do.
    let c = Client::new(&api, &token);
    let me = c.me()?;
    let path = login::save(&login::Login { api: api.clone(), token })?;
    println!("\nSuccessfully logged in as {}{} on {api}", me.email, if me.admin { " (admin)" } else { "" });
    let scopes = if me.scopes.is_empty() { "your account only".into() } else { me.scopes.join(", ") };
    println!("Permissions: {scopes}");
    println!("Token saved in {}", path.display());
    Ok(())
}

fn deploy_api(
    c: &Client,
    app: &str,
    aot: &Path,
    settings_file: Option<PathBuf>,
    built: &Built,
    team: Option<String>,
) -> Result<(), String> {
    let text = match &settings_file {
        Some(p) => std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?,
        None => String::new(),
    };
    store::bucket::check_snapshot(aot)?;
    let (sha, size) = store::bucket::sha256_file(aot)?;
    let team = match (c.app(app)?, team) {
        (Some(a), Some(t)) if a.team != t => return Err(format!("{app} belongs to team {}, not {t}", a.team)),
        (Some(a), _) => a.team,
        (None, Some(t)) => t,
        (None, None) => {
            let me = c.me()?;
            match me.teams.as_slice() {
                [only] => only.name.clone(),
                [] => return Err("you're not in any team".into()),
                many => {
                    let names: Vec<_> = many.iter().map(|t| t.name.as_str()).collect();
                    return Err(format!("{app} is new and you're in several teams ({}): pick one with --team", names.join(", ")));
                }
            }
        }
    };
    if c.upload(&team, aot, &sha, &built.dart, &built.target)? {
        println!("uploaded build {} ({})", &sha[..12], mb(size));
    } else {
        println!("build {} is already uploaded", &sha[..12]);
    }
    match &settings_file {
        Some(p) => println!("settings from {}", p.display()),
        None => println!("default settings"),
    }
    let d = c.deploy(app, &team, &sha, &text).map_err(|e| match &settings_file {
        Some(p) if e.starts_with("settings:") => format!("{}: {}", p.display(), &e["settings: ".len()..]),
        _ => e,
    })?;
    match &d.previous {
        Some(p) if *p == d.version => println!("{app}: version {} was already live", d.version),
        Some(p) => println!("{app}: version {} is live (was {p})", d.version),
        None if d.created => println!("{app}: version {} is live (first deploy, team {})", d.version, d.team),
        None => println!("{app}: version {} is live", d.version),
    }
    if let Some(url) = &d.url {
        println!("  {url}");
    }
    Ok(())
}

fn apps_api(c: &Client) -> Result<(), String> {
    let all = c.apps()?;
    if all.is_empty() {
        println!("no apps yet. Deploy one: run `dod deploy` in a Dart project folder");
        return Ok(());
    }
    println!("{:<20} {:<16} {:<13} {:>8}  DEPLOYED", "APP", "TEAM", "VERSION", "SIZE");
    for a in all {
        match &a.live {
            Some(v) => println!("{:<20} {:<16} {:<13} {:>8}  {}", a.name, a.team, v.version, mb(v.size), since(v.deployed_at)),
            None => println!("{:<20} {:<16} {:<13} {:>8}  -", a.name, a.team, "(removed)", "-"),
        }
    }
    Ok(())
}

fn versions_api(c: &Client, app: &str) -> Result<(), String> {
    let all = c.versions(app)?;
    if all.is_empty() {
        return Err(format!("{app} was never deployed"));
    }
    println!("  {:<13} {:>8}  {:<14} {:<13} SETTINGS", "VERSION", "SIZE", "DEPLOYED", "BUILD");
    for v in &all {
        let mut parts = v.settings.limits.clone();
        if !v.settings.env.is_empty() {
            parts.push(format!("env: {}", v.settings.env.join(" ")));
        }
        let settings = if parts.is_empty() { "defaults".into() } else { parts.join(", ") };
        let mark = if v.live { "*" } else { " " };
        println!("{mark} {:<13} {:>8}  {:<14} {:<13} {settings}", v.version, mb(v.size), since(v.deployed_at), &v.build[..12]);
    }
    if !all.iter().any(|v| v.live) {
        println!("(removed: no version is live; `dod rollback {app}` makes the newest one live)");
    }
    Ok(())
}

fn history(c: &Client, app: &str) -> Result<(), String> {
    let events = c.events(app)?;
    println!("{:<14} {:<10} {:<24} DETAIL", "WHEN", "ACTION", "BY");
    for e in events {
        println!("{:<14} {:<10} {:<24} {}", since(e.at), e.action, e.by.unwrap_or_else(|| "-".into()), e.detail);
    }
    Ok(())
}

/// `--app`, or the Dart project in this folder.
fn app_name(app: Option<String>) -> Result<String, String> {
    app.or_else(|| build::project_name(Path::new(".")))
        .ok_or_else(|| "which app? pass --app <name>, or run this in the app's project folder".into())
}

fn env(c: &Client, cmd: EnvCmd) -> Result<(), String> {
    let print = |app: &str, vars: &[remote::EnvVar]| {
        if vars.is_empty() {
            println!("{app} has no env variables");
        }
        for v in vars {
            let by = v.updated_by.as_deref().unwrap_or("-");
            println!("{:<32} set {} by {by}", v.name, since(v.updated_at));
        }
    };
    let report = |app: &str, r: &remote::EnvChanged, changed: bool| {
        for k in &r.not_set {
            println!("{k} isn't set with `dod env` (a value in app.toml changes with a deploy)");
        }
        match (changed, r.restarting) {
            (false, _) => println!("{app}: nothing changed"),
            (true, true) => println!("{app}: restarting with the new env within a poll (same build)"),
            (true, false) => println!("{app}: saved; used from its next deploy"),
        }
    };
    match cmd {
        EnvCmd::List { app } => {
            let app = app_name(app)?;
            print(&app, &c.env(&app)?);
        }
        EnvCmd::Set { vars, app, team } => {
            let app = app_name(app)?;
            let mut set = std::collections::BTreeMap::new();
            for v in vars {
                let (k, val) = match v.split_once('=') {
                    Some((k, val)) => (k.to_string(), val.to_string()),
                    None => {
                        let val = rpassword::prompt_password(format!("{v} for {app}: "))
                            .map_err(|e| format!("reading {v}: {e}"))?;
                        (v, val)
                    }
                };
                set.insert(k, val);
            }
            let names: Vec<_> = set.keys().cloned().collect();
            let r = c.change_env(&app, &set, &[], team.as_deref())?;
            println!("set {}", names.join(", "));
            report(&app, &r, true);
        }
        EnvCmd::Unset { keys, app } => {
            let app = app_name(app)?;
            let r = c.change_env(&app, &Default::default(), &keys, None)?;
            let removed: Vec<_> = keys.iter().filter(|k| !r.not_set.contains(k)).cloned().collect();
            if !removed.is_empty() {
                println!("removed {}", removed.join(", "));
            }
            report(&app, &r, !removed.is_empty());
        }
    }
    Ok(())
}

fn nodes(c: &Client, cmd: NodeCmd) -> Result<(), String> {
    match cmd {
        NodeCmd::List => {
            println!("{:<24} {:<14} LAST SEEN", "NODE", "ADDED");
            for n in c.nodes()? {
                let seen = n.last_seen_at.map(since).unwrap_or_else(|| "never".into());
                println!("{:<24} {:<14} {seen}", n.name, since(n.created_at));
            }
        }
        NodeCmd::Add { name } => {
            let n = c.create_node(&name)?;
            println!("added node {}", n.name);
            println!("token: {}", n.token);
            println!("it's shown only now. On the node: RUNTIME_API={} RUNTIME_NODE_TOKEN=<token>", c.describe());
        }
        NodeCmd::Remove { name } => {
            c.remove_node(&name)?;
            println!("node {name} removed; its token no longer works");
        }
    }
    Ok(())
}

fn tokens(c: &Client, cmd: TokenCmd) -> Result<(), String> {
    match cmd {
        TokenCmd::List => {
            let all = c.tokens()?;
            let w = all.iter().map(|t| t.name.chars().count()).max().unwrap_or(0).clamp(4, 40);
            println!("{:>4}  {:<w$} {:<13} {:<14} {:<14} EXPIRES", "ID", "NAME", "TOKEN", "CREATED", "LAST USED");
            for t in all {
                let used = t.last_used_at.map(since).unwrap_or_else(|| "never".into());
                let expires = t.expires_at.map(|e| e.format("%Y-%m-%d").to_string()).unwrap_or_else(|| "never".into());
                let mark = if t.current { " (this one)" } else { "" };
                let name: String = t.name.chars().take(w).collect();
                println!("{:>4}  {:<w$} {:<13} {:<14} {:<14} {expires}{mark}", t.id, name, format!("{}…", t.prefix), since(t.created_at), used);
            }
        }
        TokenCmd::Create { name, expires } => {
            let t = c.create_token(&name, expires)?;
            println!("token {} ({}): {}", t.info.id, t.info.name, t.token);
            println!("it's shown only now. Use it as DOD_TOKEN (with DOD_API={}), e.g. in CI", c.describe());
        }
        TokenCmd::Revoke { id } => {
            c.revoke_token(id)?;
            println!("token {id} revoked");
        }
    }
    Ok(())
}

fn teams(c: &Client, cmd: TeamCmd) -> Result<(), String> {
    match cmd {
        TeamCmd::List => {
            for t in c.teams()? {
                println!("{:<24} {}", t.name, t.role);
            }
        }
        TeamCmd::Create { name } => {
            let t = c.create_team(&name)?;
            println!("created team {} (you're its owner). Add people with `dod team add {} <email>`", t.name, t.name);
        }
        TeamCmd::Members { team } => {
            for m in c.members(&team)? {
                println!("{:<32} {}", m.email, m.role);
            }
        }
        TeamCmd::Add { team, email, owner } => {
            let m = c.add_member(&team, &email, owner)?;
            println!("{} is in {team} as {}", m.email, m.role);
        }
        TeamCmd::Remove { team, email } => {
            c.remove_member(&team, &email)?;
            println!("{email} removed from {team}");
        }
    }
    Ok(())
}

fn users(c: &Client, cmd: UserCmd) -> Result<(), String> {
    match cmd {
        UserCmd::List => {
            for u in c.users()? {
                println!("{:<32} {:<6} added {}", u.email, if u.admin { "admin" } else { "" }, since(u.created_at));
            }
        }
        UserCmd::Add { email, admin } => {
            let u = c.create_user(&email, admin)?;
            println!("added {} (team {}){}", u.user.email, u.team, if u.user.admin { ", admin" } else { "" });
            println!("send them this link to set a password (good for 7 days):\n  {}", u.setup_url);
            println!("then they run: dod login --api {}", c.describe());
        }
        UserCmd::Invite { email } => {
            let url = c.invite(&email)?;
            println!("send {email} this link to set a password (good for 7 days):\n  {url}");
        }
    }
    Ok(())
}

fn since(t: chrono::DateTime<chrono::Utc>) -> String {
    let secs = (chrono::Utc::now() - t).num_seconds().max(0) as u64;
    format!("{} ago", dur(Duration::from_secs(secs)))
}

fn deploy(b: &Bucket, app: &str, aot: &Path, settings_file: Option<PathBuf>, built: &Built) -> Result<(), String> {
    let text = match &settings_file {
        Some(p) => std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?,
        None => String::new(),
    };
    let d = b.deploy_built(app, aot, &text, built).map_err(|e| match &settings_file {
        Some(p) if e.starts_with("settings:") => format!("{}: {}", p.display(), &e["settings: ".len()..]),
        _ => e,
    })?;
    let m = &d.manifest;
    let build = &m.build[..12];
    if d.uploaded {
        println!("uploaded build {build} ({})", mb(m.size));
    } else {
        println!("build {build} is already in the bucket");
    }
    match &settings_file {
        Some(p) => println!("settings from {}", p.display()),
        None => println!("default settings"),
    }
    match &d.previous {
        Some(p) if p.version == m.version => println!("{app}: version {} was already live", m.version),
        Some(p) => println!("{app}: version {} is live (was {})", m.version, p.version),
        None => println!("{app}: version {} is live (first deploy)", m.version),
    }
    // The nodes' address pattern, when it's in the same .env.
    if let Some(urls) = std::env::var("RUNTIME_PUBLIC_URL").ok().and_then(|v| store::url::AppUrls::parse(&v).ok()) {
        println!("  {}", urls.for_app(app).url);
    }
    Ok(())
}

fn apps(b: &Bucket) -> Result<(), String> {
    let names = b.apps()?;
    if names.is_empty() {
        println!("no apps in {}. Deploy one: run `dod deploy` in a Dart project folder", b.store.describe());
        return Ok(());
    }
    println!("{:<20} {:<13} {:>8}  DEPLOYED", "APP", "VERSION", "SIZE");
    for name in names {
        if let Some(m) = b.current(&name)? {
            println!("{:<20} {:<13} {:>8}  {}", name, m.version, mb(m.size), ago(&m));
        }
    }
    Ok(())
}

fn versions(b: &Bucket, app: &str) -> Result<(), String> {
    let all = b.versions(app)?;
    if all.is_empty() {
        return Err(format!("{app} was never deployed"));
    }
    let live = b.current(app)?.map(|m| m.version);
    println!("  {:<13} {:>8}  {:<14} {:<13} SETTINGS", "VERSION", "SIZE", "DEPLOYED", "BUILD");
    for m in &all {
        let mark = if live.as_deref() == Some(m.version.as_str()) { "*" } else { " " };
        let settings = summary(&m.settings);
        println!("{mark} {:<13} {:>8}  {:<14} {:<13} {settings}", m.version, mb(m.size), ago(m), &m.build[..12]);
    }
    if live.is_none() {
        println!("(removed: no version is live; `dod rollback {app}` makes the newest one live)");
    }
    Ok(())
}

fn ago(m: &Manifest) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("{} ago", dur(Duration::from_secs(now.saturating_sub(m.deployed_at))))
}

/// `memory, cpu, env: DATABASE_URL` — keys only, never values (env may hold secrets).
fn summary(settings: &str) -> String {
    let Ok(t) = settings.parse::<toml::Table>() else { return "-".into() };
    let mut parts: Vec<String> = t.keys().filter(|k| *k != "env").cloned().collect();
    if let Some(toml::Value::Table(env)) = t.get("env") {
        if !env.is_empty() {
            parts.push(format!("env: {}", env.keys().cloned().collect::<Vec<_>>().join(" ")));
        }
    }
    if parts.is_empty() {
        "defaults".into()
    } else {
        parts.join(", ")
    }
}

/// `14.2MB`
fn mb(bytes: u64) -> String {
    format!("{:.1}MB", bytes as f64 / 1024.0 / 1024.0)
}

/// `5s`, `3m07s`, `2h05m`, `3d04h`
fn dur(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m{:02}s", s / 60, s % 60),
        3600..=86399 => format!("{}h{:02}m", s / 3600, (s % 3600) / 60),
        _ => format!("{}d{:02}h", s / 86400, (s % 86400) / 3600),
    }
}
