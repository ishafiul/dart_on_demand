//! `dod`: deploy and manage apps. Runtime nodes serving the bucket pick up
//! changes within a poll.
//!
//! Everything goes through the deploy service (`crates/api`), after
//! `dod login`: it holds the bucket's keys, checks who may do what, and keeps
//! each app in its owner's team ([`remote`]). It doesn't talk to a node, so
//! deploys work the same with one node or many, and while nodes are down. `dod deploy` in a Dart project folder builds it
//! ([`build`]) first; a folder of files or a Flutter app deploys as a static
//! site ([`site`]).

mod browser;
mod build;
mod data;
mod envfile;
mod guide;
mod init;
mod login;
mod logs;
mod mcp;
mod preview;
mod remote;
mod site;
mod source;
mod update;

use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::{Parser, Subcommand};

use store::bucket::Built;

use remote::Client;

#[derive(Parser)]
#[command(name = "dod", version = store::VERSION, about = "Deploy and manage apps for the runtime", long_about = None)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

/// For commands that list or show something.
#[derive(clap::Args)]
struct AsJson {
    /// Print JSON instead, as the service gives it, for scripts.
    #[arg(long)]
    json: bool,
}

/// What `--json` prints.
fn print_json(v: &serde_json::Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    data::printed(std::io::Write::write_all(&mut std::io::stdout(), (text + "\n").as_bytes()))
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
        /// Also ask to read your apps' output, and to read and change what
        /// they store: for `dod logs`, `dod kv`, `dod queue` and `dod cron run`.
        #[arg(long, conflicts_with_all = ["token", "paste"])]
        data: bool,
    },
    /// Sign out: revoke this machine's token and forget it.
    Logout,
    /// Who you are signed in as, and your teams.
    Whoami {
        #[command(flatten)]
        out: AsJson,
    },
    /// Make a new project, ready to deploy. In a folder with a project, it
    /// only adds an app.toml. Files that are there stay as they are.
    Init {
        /// The folder to make it in, which also names the app (default: this one).
        folder: Option<PathBuf>,
        /// What to start from (default: plain).
        #[arg(long, short, value_enum)]
        template: Option<init::Template>,
    },
    /// Build a Dart project, upload it and make it the app's live version.
    /// A Flutter app or a folder of files (no pubspec.yaml) deploys as a
    /// static site.
    Deploy {
        /// A Dart or Flutter project folder (default: this one), a folder of
        /// files, or an already built .aot file.
        path: Option<PathBuf>,
        /// App name in its team. A new app's address is the name and a
        /// random suffix: <name>-k3f9x2.your-domain. Default: `name` in
        /// pubspec.yaml, the folder's name, or the .aot file's name.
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
        /// The platform to build for, like linux-x64 or linux-arm64. Default:
        /// what the deploy service's nodes run, so a Mac can deploy to Linux.
        #[arg(long, value_name = "PLATFORM")]
        target: Option<String>,
        /// A single-page app: pages no file has get index.html, for its
        /// own router (`spa = true` in the settings; Flutter apps get it
        /// unless their settings say `spa = false`).
        #[arg(long)]
        spa: bool,
        /// Deploy it as a preview of the app: at an address of its own, which
        /// is deleted after a while. The app stays as it is. NAME is like
        /// pr-12; default: the git branch.
        #[arg(long, value_name = "NAME", num_args = 0..=1, default_missing_value = "", conflicts_with = "team")]
        preview: Option<String>,
        /// The preview uses the app's env and KV stores: what it changes there
        /// changes for the app. Otherwise it starts with empty stores, and
        /// only the variables of `dod env set --previews`.
        #[arg(long, requires = "preview")]
        share_data: bool,
        /// Days until the preview is deleted, from this deploy (1 to 90; default 7).
        #[arg(long, requires = "preview", value_name = "DAYS")]
        days: Option<u32>,
        /// Have the server start it first: it goes live only if it starts
        /// listening. Otherwise the version before stays live, and this says
        /// what it printed.
        #[arg(long)]
        check: bool,
        /// What this deploy is about, for `dod versions` and the console.
        #[arg(long, short)]
        message: Option<String>,
        /// Also write what was deployed (its address, version, ...) to FILE
        /// as JSON, for scripts and CI.
        #[arg(long, value_name = "FILE")]
        json: Option<PathBuf>,
    },
    /// An app's previews: versions to try at their own address (dod deploy --preview).
    #[command(subcommand)]
    Preview(preview::PreviewCmd),
    /// Build a Dart project into .dart_tool/dod/<name>/ (bin/<name>.aot, and lib/ with its native libraries) without uploading it.
    Build {
        /// A Dart project folder (default: this one).
        path: Option<PathBuf>,
        #[arg(long, value_name = "FILE")]
        entry: Option<PathBuf>,
        /// The platform to build for, like linux-x64 (default: this machine's).
        #[arg(long, value_name = "PLATFORM")]
        target: Option<String>,
    },
    /// List deployed apps and their live version.
    Apps {
        #[command(flatten)]
        out: AsJson,
    },
    /// List an app's versions, newest first (* = live), with who deployed
    /// them and from which commit.
    Versions {
        app: String,
        #[command(flatten)]
        out: AsJson,
    },
    /// Make an earlier version live: VERSION (a prefix is enough), or the one before.
    Rollback { app: String, version: Option<String> },
    /// Start an app's process again, with the version and env it has: for one
    /// that hangs or holds on to something old. Requests go on meanwhile.
    Restart {
        /// Default: the Dart project in this folder.
        app: Option<String>,
    },
    /// Take an app offline. Its versions and stored data stay, so a rollback
    /// brings it back.
    Remove { app: String },
    /// Delete everything an offline app stored: KV, durable objects, queues.
    Erase {
        app: String,
        /// Don't ask for the app's name first.
        #[arg(long)]
        yes: bool,
    },
    /// Delete an offline app for good: its versions, secrets, logs and what it
    /// stored. With a version, only that one.
    Delete {
        app: String,
        /// Only this version (or the start of it); not the live one.
        version: Option<String>,
        /// Don't ask for the app's name first.
        #[arg(long)]
        yes: bool,
    },
    /// Change what an app is called. Its address stays. Deploys of the
    /// project go to it only with `--name <new name>`.
    Rename { app: String, new_name: String },
    /// Move an app to another of your teams, with its address, versions,
    /// secrets and data.
    Move {
        app: String,
        /// The team that gets it.
        #[arg(long)]
        to: String,
        /// What it's called there, if the team has an app of its name.
        #[arg(long, value_name = "NAME")]
        name: Option<String>,
    },
    /// Who deployed, rolled back or removed an app, newest first.
    History {
        app: String,
        #[command(flatten)]
        out: AsJson,
    },
    /// What an app printed, and its starts, stops and crashes; with
    /// --requests, the requests it answered. Needs a login with --data.
    Logs(logs::LogsArgs),
    /// Domains of an app's own, like www.example.com.
    #[command(subcommand)]
    Domain(DomainCmd),
    /// An app's key-value stores. Needs a login with --data.
    #[command(subcommand)]
    Kv(KvCmd),
    /// An app's queues. Needs a login with --data.
    #[command(subcommand)]
    Queue(QueueCmd),
    /// An app's cron jobs: when they run, and how it went.
    #[command(subcommand)]
    Cron(CronCmd),
    /// An app's requests, errors, speed, CPU and memory lately.
    Stats {
        /// Default: the Dart project in this folder.
        app: Option<String>,
        /// 1h, 24h or 7d.
        #[arg(long, short, default_value = "24h", value_parser = ["1h", "24h", "7d"])]
        range: String,
        #[command(flatten)]
        out: AsJson,
    },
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
    /// Runtime nodes that may fetch app secrets (admins only).
    #[command(subcommand)]
    Node(NodeCmd),
    /// Update dod itself to the newest release.
    Update,
    /// Serve these commands as tools to an AI assistant (Model Context
    /// Protocol, over stdin and stdout). The assistant's app starts it.
    Mcp {
        /// Only the tools that change nothing.
        #[arg(long)]
        read_only: bool,
    },
}

#[derive(Subcommand)]
enum DomainCmd {
    /// List an app's own domains and the DNS records they need.
    List {
        /// Default: the Dart project in this folder.
        #[arg(long, short)]
        app: Option<String>,
        #[command(flatten)]
        out: AsJson,
    },
    /// Add a domain, like www.example.com. Prints the DNS records to make.
    Add {
        domain: String,
        #[arg(long, short)]
        app: Option<String>,
    },
    /// Look for its DNS records; with them, the app is served there.
    Check {
        domain: String,
        #[arg(long, short)]
        app: Option<String>,
    },
    /// Make a domain the main address: the app's others lead there. Without
    /// one, each address serves the app.
    Main {
        domain: Option<String>,
        #[arg(long, short)]
        app: Option<String>,
    },
    /// Take a domain from the app.
    Remove {
        domain: String,
        #[arg(long, short)]
        app: Option<String>,
    },
}

#[derive(Subcommand)]
enum KvCmd {
    /// List an app's stores, or the keys of one.
    List {
        store: Option<String>,
        /// Only keys that start with this.
        #[arg(long, short, requires = "store")]
        prefix: Option<String>,
        /// Default: the Dart project in this folder.
        #[arg(long, short)]
        app: Option<String>,
        /// Print JSON instead, for scripts: of a store's keys, one a line.
        #[arg(long)]
        json: bool,
    },
    /// Print a key's value, as it is.
    Get {
        store: String,
        key: String,
        #[arg(long, short)]
        app: Option<String>,
    },
    /// Set a key. Counts as a write of the app.
    Set {
        store: String,
        key: String,
        /// Default: what comes in on stdin.
        #[arg(allow_hyphen_values = true)]
        value: Option<String>,
        /// Take the value from this file.
        #[arg(long, short, conflicts_with = "value")]
        file: Option<std::path::PathBuf>,
        /// Delete it by itself after this many seconds.
        #[arg(long, value_name = "SECONDS")]
        ttl: Option<f64>,
        #[arg(long, short)]
        app: Option<String>,
    },
    /// Delete keys.
    Delete {
        store: String,
        #[arg(required = true)]
        keys: Vec<String>,
        #[arg(long, short)]
        app: Option<String>,
    },
    /// Print every key with its value, one JSON object per line.
    Export {
        store: String,
        /// Only keys that start with this.
        #[arg(long, short)]
        prefix: Option<String>,
        #[arg(long, short)]
        app: Option<String>,
    },
    /// Set every key of a file made by `export` (`-`: stdin). Other keys stay.
    Import {
        store: String,
        file: std::path::PathBuf,
        #[arg(long, short)]
        app: Option<String>,
    },
}

#[derive(Subcommand)]
enum QueueCmd {
    /// List an app's queues and what waits in them.
    List {
        /// Default: the Dart project in this folder.
        #[arg(long, short)]
        app: Option<String>,
        #[command(flatten)]
        out: AsJson,
    },
    /// Show the messages waiting in a queue, the first due first.
    Messages {
        queue: String,
        /// At most this many.
        #[arg(long, short = 'n', default_value_t = 50, value_name = "N")]
        lines: usize,
        #[arg(long, short)]
        app: Option<String>,
        /// Print JSON instead, one message a line, for scripts.
        #[arg(long)]
        json: bool,
    },
    /// Send a message, as the app would: JSON, like '{"to": "ada"}'.
    Send {
        queue: String,
        message: String,
        /// Handle it after this many seconds.
        #[arg(long, default_value_t = 0.0, value_name = "SECONDS")]
        delay: f64,
        #[arg(long, short)]
        app: Option<String>,
    },
    /// Try messages again now. Dead letters go back to the queue they come from.
    Retry(MessagesArg),
    /// Delete messages for good.
    Delete(MessagesArg),
    /// Hand the app no messages from a queue until it is resumed.
    Pause {
        queue: String,
        #[arg(long, short)]
        app: Option<String>,
    },
    /// Hand out a paused queue's messages again.
    Resume {
        queue: String,
        #[arg(long, short)]
        app: Option<String>,
    },
}

#[derive(clap::Args)]
struct MessagesArg {
    queue: String,
    /// Their ids, as `dod queue messages` shows them.
    #[arg(required_unless_present = "all")]
    ids: Vec<String>,
    /// All in the queue; to retry, all its dead letters.
    #[arg(long, conflicts_with = "ids")]
    all: bool,
    #[arg(long, short)]
    app: Option<String>,
}

#[derive(Subcommand)]
enum CronCmd {
    /// List an app's jobs: when each runs next, and how its last run went.
    List {
        /// Default: the Dart project in this folder.
        #[arg(long, short)]
        app: Option<String>,
        #[command(flatten)]
        out: AsJson,
    },
    /// Show a job's last 20 runs.
    Runs {
        job: String,
        #[arg(long, short)]
        app: Option<String>,
        #[command(flatten)]
        out: AsJson,
    },
    /// Start a job now, paused or not. Needs a login with --data.
    Run {
        job: String,
        #[arg(long, short)]
        app: Option<String>,
    },
    /// Stop a job from running until it is resumed. Needs a login with --data.
    Pause {
        job: String,
        #[arg(long, short)]
        app: Option<String>,
    },
    /// Put a paused job back on its schedule. Needs a login with --data.
    Resume {
        job: String,
        #[arg(long, short)]
        app: Option<String>,
    },
}

#[derive(Subcommand)]
enum EnvCmd {
    /// List an app's variables: names, never values.
    List {
        /// Default: the Dart project in this folder.
        #[arg(long, short)]
        app: Option<String>,
        /// The variables the app's previews get, instead of the app's own.
        #[arg(long)]
        previews: bool,
        #[command(flatten)]
        out: AsJson,
    },
    /// Set variables: KEY=VALUE, or just KEY to type the value without echo
    /// (keeps secrets out of your shell history).
    Set {
        #[arg(required_unless_present = "file", value_name = "KEY[=VALUE]")]
        vars: Vec<String>,
        /// Set all in this .env file (`-`: stdin). Those given beside it win.
        #[arg(long, value_name = "FILE")]
        file: Option<PathBuf>,
        /// Take the value of the one KEY from this file, as it is: a key or a
        /// certificate.
        #[arg(long, value_name = "FILE", conflicts_with = "file", requires = "vars")]
        from_file: Option<PathBuf>,
        #[arg(long, short)]
        app: Option<String>,
        /// The team that gets the app, if it's new.
        #[arg(long, short)]
        team: Option<String>,
        /// The variables the app's previews get, instead of the app's own.
        #[arg(long, conflicts_with = "team")]
        previews: bool,
    },
    /// Remove variables.
    Unset {
        #[arg(required = true, value_name = "KEY")]
        keys: Vec<String>,
        #[arg(long, short)]
        app: Option<String>,
        /// The variables the app's previews get, instead of the app's own.
        #[arg(long)]
        previews: bool,
    },
}

#[derive(Subcommand)]
enum NodeCmd {
    /// List nodes.
    List {
        #[command(flatten)]
        out: AsJson,
    },
    /// Add a node; prints the token for its RUNTIME_NODE_TOKEN.
    Add {
        name: String,
        /// Join over plain HTTP, on a server without HTTPS: the bucket's keys
        /// and app secrets travel unencrypted, so only on a private network.
        #[arg(long)]
        allow_http: bool,
    },
    /// Pause a node: it stops its apps and answers 503 until resumed.
    Pause { name: String },
    /// Resume a paused node.
    Resume { name: String },
    /// Remove a node; its token stops working.
    Remove { name: String },
}

#[derive(Subcommand)]
enum TokenCmd {
    /// List your tokens.
    List {
        #[command(flatten)]
        out: AsJson,
    },
    /// Create a token; it's shown once.
    Create {
        name: String,
        #[command(flatten)]
        new: remote::NewToken,
    },
    /// Revoke a token by its id (see `dod token list`).
    Revoke { id: i64 },
}

#[derive(Subcommand)]
enum TeamCmd {
    /// List your teams, and those that added you.
    List {
        #[command(flatten)]
        out: AsJson,
    },
    /// Create a team; you become its owner.
    Create { name: String },
    /// Rename a team. Its apps keep their addresses.
    Rename { team: String, new_name: String },
    /// Delete a team that has no apps.
    Delete {
        team: String,
        /// Don't ask for the team's name first.
        #[arg(long)]
        yes: bool,
    },
    /// List a team's members.
    Members {
        team: String,
        #[command(flatten)]
        out: AsJson,
    },
    /// Add someone with an account to a team, or change their role.
    Add {
        team: String,
        email: String,
        /// As an owner, who can manage members.
        #[arg(long)]
        owner: bool,
    },
    /// Join a team that added you (`dod team list` shows them).
    Accept { team: String },
    /// Don't join a team that added you.
    Decline { team: String },
    /// Remove someone from a team (or yourself, to leave it).
    Remove { team: String, email: String },
}

/// The deploy service, as the signed-in user.
fn client() -> Result<Client, String> {
    let l = login::load()?.ok_or("not signed in: run `dod login` (deploys need an account)")?;
    Ok(Client::new(&l.api, &l.token))
}

fn main() {
    let args = Cli::parse();
    // Where the SDKs are, from .env in this directory or a parent. Its
    // folder is also where the repo's Dart SDK is (.cache/dart-sdk). Not for
    // `mcp`: the commands it runs would get it instead of their project's.
    let env_dir = if matches!(args.cmd, Cmd::Mcp { .. }) { None } else { login::read_env_file() };
    let quiet = matches!(args.cmd, Cmd::Mcp { .. } | Cmd::Update);
    let done = run(args.cmd, env_dir.as_deref());
    if let Err(e) = &done {
        eprintln!("dod: {e}");
    }
    if !quiet {
        update::notice();
    }
    if done.is_err() {
        std::process::exit(1);
    }
}

fn run(cmd: Cmd, env_dir: Option<&Path>) -> Result<(), String> {
    match cmd {
        Cmd::Build { path, entry, target } => {
            let project = build::Project::open(&path.unwrap_or_else(|| ".".into()), entry.as_deref())?;
            let target = target.unwrap_or_else(store::bucket::host_target);
            let out = project.build(&build::Sdk::find(env_dir)?, &target)?;
            let size = std::fs::metadata(&out.aot).map(|m| m.len()).unwrap_or(0);
            println!("built {} ({}, {})", out.aot.display(), mb(size), out.built.target);
            if let Some(lib) = &out.libs {
                println!("native libraries in {}", lib.display());
            }
            Ok(())
        }
        Cmd::Login { api, token, paste, data } => sign_in(api, token, paste, data),
        Cmd::Logout => {
            // The saved login, whatever DOD_API and DOD_TOKEN say.
            let saved = login::saved();
            let mut with = Vec::new();
            let revoked = match saved.token.is_empty() || saved.api.is_empty() {
                false => {
                    let c = Client::new(&saved.api, &saved.token);
                    with = made_with(&c, None);
                    c.revoke_current()
                }
                true => Ok(()),
            };
            let had = login::forget()?;
            match (had, revoked) {
                (false, _) => println!("you weren't signed in"),
                (true, Ok(())) => println!("signed out; this machine's token is revoked{}", also(&with)),
                (true, Err(e)) => println!("signed out here, but the token may still work: {e}"),
            }
            Ok(())
        }
        Cmd::Deploy { path, name, entry, settings, no_settings, team, target, spa, preview, share_data, days, check, message, json } => {
            let c = client()?; // before building: without an account there's nothing to deploy to
            let path = path.unwrap_or_else(|| ".".into());
            let source = source::Source::of(&path, message); // as it is before the build changes anything
            let preview = preview.map(|p| preview::Wanted::new(&p, &path, share_data, days)).transpose()?;
            let is_aot = path.extension().is_some_and(|e| e == "aot");
            let kind = if is_aot { site::Kind::Dart } else { site::Kind::of(&path) };
            if kind != site::Kind::Dart && (entry.is_some() || target.is_some()) {
                return Err("--entry and --target are for building a Dart project, not a static site".into());
            }
            if check && kind == site::Kind::Dart && !c.platform()?.is_some_and(|p| p.deploy_checks) {
                return Err("the deploy service can't check a version before it deploys it yet: update it, or leave out --check".into());
            }
            let (app, build, libs, default_settings, site) = match kind {
                _ if is_aot => {
                    if entry.is_some() {
                        return Err("--entry is for building a project, not for an .aot file".into());
                    }
                    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
                    let app = name.unwrap_or(stem);
                    // `dod build`'s layout: <dir>/bin/<name>.aot and <dir>/lib/.
                    let libs = path.parent().and_then(Path::parent).map(|d| d.join("lib")).filter(|l| l.is_dir());
                    (app, Some((path.clone(), Built::default())), libs, path.with_extension("toml"), None)
                }
                site::Kind::Dart => {
                    let project = build::Project::open(&path, entry.as_deref())?;
                    let app = name.unwrap_or_else(|| project.name.clone());
                    if preview.is_some() {
                        app_to_preview(&c, &app)?; // before a build that's for nothing
                    }
                    let sdk = build::Sdk::find(env_dir)?;
                    let target = build_target(&c, &sdk, target)?;
                    let out = project.build(&sdk, &target)?;
                    (app, Some((out.aot, out.built)), out.libs, project.dir.join("app.toml"), None)
                }
                site::Kind::Flutter | site::Kind::Folder => {
                    let s = if kind == site::Kind::Flutter { site::Site::flutter(&path)? } else { site::Site::folder(&path)? };
                    let folder = s.project.file_name().and_then(|n| n.to_str()).map(str::to_string);
                    let app = name.or(s.name.clone()).or(folder).ok_or("pass the app's name: --name <name>")?;
                    let settings = s.project.join("app.toml");
                    (app, None, None, settings, Some(s))
                }
            };
            let settings = match (settings, no_settings) {
                (_, true) => None,
                (Some(p), _) => Some(p),
                (None, _) => Some(default_settings).filter(|p| p.is_file()),
            };
            let build = build.as_ref().map(|(aot, built)| (aot.as_path(), built));
            let options = Options { settings, team, spa, preview, json, check, source };
            deploy_api(&c, &app, build, libs.as_deref(), site.as_ref(), options)
        }
        Cmd::Preview(cmd) => preview::run(&client()?, cmd),
        Cmd::Init { folder, template } => init::run(folder, template),
        Cmd::Update => update::run(),
        Cmd::Apps { out } => apps_api(&client()?, &out),
        Cmd::Versions { app, out } => versions_api(&client()?, &app, &out),
        Cmd::Restart { app } => {
            let app = app_name(app)?;
            match client()?.restart(&app)?.running {
                true => println!("{app}: restarting. Its nodes start a new process within seconds, and stop the old one when its requests are done."),
                false => println!("{app}: its next request gets a new process. It sleeps now, or has only just started."),
            }
            Ok(())
        }
        Cmd::Rollback { app, version } => {
            let r = client()?.rollback(&app, version.as_deref())?;
            let was = r.previous.map(|v| format!(" (was {v})")).unwrap_or_default();
            println!("{app}: version {} is live again{was}", r.version);
            Ok(())
        }
        Cmd::Remove { app } => {
            client()?.remove(&app)?;
            println!("{app}: offline. Nodes stop it within seconds; `dod rollback {app}` brings it back, with its data.");
            println!("To delete what it stored: dod erase {app}. To delete the app for good: dod delete {app}");
            Ok(())
        }
        Cmd::Erase { app, yes } => {
            if !yes {
                ask_name(&app, &format!("everything {app} stored (KV, durable objects, queues)"))?;
            }
            client()?.erase(&app)?;
            println!("{app}: its stored data is deleted. Its versions stay.");
            Ok(())
        }
        Cmd::Delete { app, version: Some(v), .. } => {
            client()?.delete_version(&app, &v)?;
            println!("{app}: version {v} is deleted.");
            Ok(())
        }
        Cmd::Delete { app, version: None, yes } => {
            if !yes {
                ask_name(&app, &format!("{app}: its versions, secrets, logs and everything it stored"))?;
            }
            client()?.delete_app(&app)?;
            println!("{app} is deleted.");
            Ok(())
        }
        Cmd::Rename { app, new_name } => {
            let a = client()?.change_app(&app, Some(&new_name), None)?;
            println!("{} is now {} in team {}. Its address stays.", a.name, a.label, a.team);
            println!("To deploy the project to it: dod deploy --name {} (its old name would make a new app)", a.label);
            Ok(())
        }
        Cmd::Move { app, to, name } => {
            let a = client()?.change_app(&app, name.as_deref(), Some(&to))?;
            println!("{} is now {} in team {}, with its address, versions, secrets and data.", a.name, a.label, a.team);
            Ok(())
        }
        Cmd::History { app, out } => history(&client()?, &app, &out),
        Cmd::Logs(mut args) => {
            let app = app_name(args.app.take())?;
            logs::run(&client()?, &app, args)
        }
        Cmd::Whoami { out } => {
            let c = client()?;
            if out.json {
                let mut me: serde_json::Value = c.me()?;
                me["api"] = c.describe().into();
                return print_json(&me);
            }
            let me: remote::Me = c.me()?;
            println!("{}{} on {}", me.email, if me.admin { " (admin)" } else { "" }, c.describe());
            let teams: Vec<_> = me.teams.iter().map(|t| format!("{} ({})", t.name, t.role)).collect();
            println!("teams: {}", if teams.is_empty() { "none".into() } else { teams.join(", ") });
            println!("permissions: {}", if me.scopes.is_empty() { "your account only".into() } else { me.scopes.join(", ") });
            Ok(())
        }
        Cmd::Domain(cmd) => domain(&client()?, cmd),
        Cmd::Kv(cmd) => data::kv(&client()?, cmd),
        Cmd::Queue(cmd) => data::queue(&client()?, cmd),
        Cmd::Cron(cmd) => data::cron(&client()?, cmd),
        Cmd::Stats { app, range, out } => stats(&client()?, &app_name(app)?, &range, &out),
        Cmd::Env(cmd) => env(&client()?, cmd),
        Cmd::Node(cmd) => nodes(&client()?, cmd),
        Cmd::Token(cmd) => tokens(&client()?, cmd),
        Cmd::Team(cmd) => teams(&client()?, cmd),
        Cmd::Mcp { read_only } => mcp::serve(read_only),
    }
}

fn sign_in(api: Option<String>, token: Option<String>, paste: bool, data: bool) -> Result<(), String> {
    let saved = login::saved();
    let api = api.or((!saved.api.is_empty()).then_some(saved.api)).unwrap_or_else(|| "http://127.0.0.1:8100".into());
    let api = api.trim_end_matches('/').to_string();
    let token = match (token, paste) {
        (Some(t), _) => t,
        (None, true) => rpassword::prompt_password(format!("token for {api}: ")).map_err(|e| format!("reading the token: {e}"))?,
        (None, false) => browser::login(&api, data)?,
    };
    let token = token.trim().to_string();
    if token.is_empty() {
        return Err("no token given".into());
    }
    // Check it before saving, and show what it can do.
    let c = Client::new(&api, &token);
    let me: remote::Me = c.me()?;
    let path = login::save(&login::Login { api: api.clone(), token })?;
    println!("\nSuccessfully logged in as {}{} on {api}", me.email, if me.admin { " (admin)" } else { "" });
    let scopes = if me.scopes.is_empty() { "your account only".into() } else { me.scopes.join(", ") };
    println!("Permissions: {scopes}");
    println!("Token saved in {}", path.display());
    Ok(())
}

/// What to build for: `--target`, else what the deploy service's nodes run
/// (checking they run this SDK's Dart version), else this machine.
fn build_target(c: &Client, sdk: &build::Sdk, given: Option<String>) -> Result<String, String> {
    if let Some(t) = given {
        return Ok(t);
    }
    let host = store::bucket::host_target();
    let builds = match c.platform()? {
        Some(p) => p.builds,
        None => {
            println!("note: {} doesn't say what its nodes run (an older version); building for this {host} machine", c.describe());
            return Ok(host);
        }
    };
    match builds.as_slice() {
        [] => {
            println!("note: no node has reported to {} yet; building for this {host} machine (or pass --target)", c.describe());
            Ok(host)
        }
        [b] => {
            if !b.dart.is_empty() && b.dart != sdk.version {
                return Err(format!(
                    "the server runs Dart {}, but this Dart SDK is {} ({}): a build only runs on the Dart version it was \
                     made with. Use Dart {} (DART_SDK=/path/to/dart-sdk)",
                    b.dart,
                    sdk.version,
                    sdk.dir.display(),
                    b.dart
                ));
            }
            Ok(b.target.clone())
        }
        many => {
            let all: Vec<String> =
                many.iter().map(|b| format!("{} with Dart {} ({})", b.target, b.dart, b.nodes.join(", "))).collect();
            Err(format!("the nodes run different platforms: {}. Pick one with --target", all.join("; ")))
        }
    }
}

/// What `dod deploy` was asked for, beside the files.
struct Options {
    settings: Option<PathBuf>,
    team: Option<String>,
    spa: bool,
    preview: Option<preview::Wanted>,
    /// Also say what was deployed in this file.
    json: Option<PathBuf>,
    check: bool,
    source: source::Source,
}

/// Deploys `build` (a snapshot and what it was built with), or with None,
/// the static site `site`.
fn deploy_api(
    c: &Client,
    app: &str,
    build: Option<(&Path, &Built)>,
    libs_dir: Option<&Path>,
    site: Option<&site::Site>,
    options: Options,
) -> Result<(), String> {
    let Options { settings: settings_file, team, spa, preview, json, check, source } = options;
    if !store::valid_name(app) {
        return Err(format!("{app:?} can't be an app name: use letters, digits, - and _ (pass --name <name>)"));
    }
    let in_settings = |e: String| match &settings_file {
        Some(p) => format!("{}: {e}", p.display()),
        None => e,
    };
    let mut text = match &settings_file {
        Some(p) => std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?,
        None => String::new(),
    };
    if spa || site.is_some_and(|s| s.spa) {
        text = site::with_spa(&text).map_err(in_settings)?;
    }
    let parsed = store::settings::parse_settings(&text, &store::settings::Limits::default()).map_err(in_settings)?;
    if spa && !parsed.spa {
        return Err(in_settings("it says spa = false, and --spa says true".into()));
    }
    let build = match build {
        Some((aot, built)) => {
            store::bucket::check_snapshot(aot)?;
            let (sha, size) = store::bucket::sha256_file(aot)?;
            Some((aot, built, sha, size))
        }
        None => None,
    };
    // Its static files: the site's, or `assets` in the settings, a folder next to them.
    let bundle = match site {
        Some(s) => {
            let (dir, except) = s.files(settings_file.as_deref(), parsed.assets.as_deref())?;
            there(&dir)?;
            let except: Vec<&str> = except.iter().map(String::as_str).collect();
            let b = Bundle::pack(&dir, &store::assets::ASSETS, &except).map_err(|e| format!("static files: {e}"))?;
            if b.packed.files == 0 {
                return Err(format!("{}: no files to serve", dir.display()));
            }
            Some(b)
        }
        None => match (&settings_file, &parsed.assets) {
            (Some(p), Some(a)) => Some(p.parent().unwrap_or(Path::new(".")).join(a)),
            _ => None,
        }
        .map(|dir| {
            there(&dir)?;
            Bundle::pack(&dir, &store::assets::ASSETS, &[]).map_err(|e| format!("assets: {e}"))
        })
        .transpose()?,
    };
    let libs = libs_dir.map(|dir| Bundle::pack(dir, &store::assets::LIBS, &[])).transpose().map_err(|e| format!("native libraries: {e}"))?;
    // With --team, the service finds the app in that team or makes it there.
    let team = match team {
        _ if preview.is_some() => app_to_preview(c, app)?,
        Some(t) => t,
        None => match c.app(app)? {
            Some(a) => a.team,
            None => {
                let me: remote::Me = c.me()?;
                match me.teams.as_slice() {
                    [only] => only.name.clone(),
                    [] => return Err("you're not in any team".into()),
                    many => {
                        let names: Vec<_> = many.iter().map(|t| t.name.as_str()).collect();
                        return Err(format!(
                            "{app} is new and you're in several teams ({}): pick one with --team",
                            names.join(", ")
                        ));
                    }
                }
            }
        },
    };
    match &build {
        Some((aot, built, sha, size)) => {
            if c.upload(&team, aot, sha, &built.dart, &built.target)? {
                println!("uploaded build {} ({})", &sha[..12], mb(*size));
            } else {
                println!("build {} is already uploaded", &sha[..12]);
            }
        }
        None => println!("static site: no build, nodes serve its files"),
    }
    if let Some(b) = &bundle {
        let what = b.describe();
        if c.upload_assets(&team, &b.path, &b.sha)? {
            println!("uploaded static files {} ({what})", &b.sha[..12]);
        } else {
            println!("static files {} are already uploaded ({what})", &b.sha[..12]);
        }
    }
    if let Some(b) = &libs {
        let what = b.describe();
        if c.upload_libs(&team, &b.path, &b.sha)? {
            println!("uploaded native libraries {} ({what})", &b.sha[..12]);
        } else {
            println!("native libraries {} are already uploaded ({what})", &b.sha[..12]);
        }
    }
    match &settings_file {
        Some(p) => println!("settings from {}", p.display()),
        None => println!("default settings"),
    }
    let sha = build.as_ref().map_or("", |b| b.2.as_str());
    let (assets, libs) = (bundle.as_ref().map(|b| b.sha.as_str()), libs.as_ref().map(|b| b.sha.as_str()));
    let in_file = |e: String| match &settings_file {
        Some(p) if e.starts_with("settings:") => format!("{}: {}", p.display(), &e["settings: ".len()..]),
        _ => e,
    };
    match (check, build.is_some()) {
        (true, true) => println!("checking that it starts"),
        (true, false) => println!("nothing to check: a static site has no process"),
        _ => {}
    }
    let what = remote::Deploy { build: sha, settings: &text, assets, libs, check: check && build.is_some(), source: &source };
    let d = match &preview {
        Some(p) => c.deploy_preview(app, p, &what),
        None => c.deploy(app, &team, &what),
    }
    .map_err(in_file)?;
    match (&preview, &d.previous) {
        (Some(p), _) => println!("{app}: version {} is live as the preview {} (team {}, id {})", d.version, p.name, d.team, d.app),
        (_, Some(p)) if *p == d.version => println!("{app}: version {} was already live (team {})", d.version, d.team),
        (_, Some(p)) => println!("{app}: version {} is live (was {p}, team {})", d.version, d.team),
        (_, None) if d.created => println!("{app}: version {} is live (first deploy, team {}, id {})", d.version, d.team, d.app),
        (_, None) => println!("{app}: version {} is live (team {})", d.version, d.team),
    }
    if let Some(url) = &d.url {
        println!("  {url}");
    }
    if let Some(from) = source.line() {
        println!("  from {from}");
    }
    if let Some(t) = d.expires_at {
        println!("  deleted {}, unless it's deployed again", preview::left(t));
    }
    if !d.missing_env.is_empty() {
        println!("  without the app's {}: set values for previews with `dod env set --previews`, or pass --share-data", d.missing_env.join(", "));
    }
    if let Some(p) = &json {
        let text = serde_json::to_string_pretty(&d).map_err(|e| e.to_string())?;
        std::fs::write(p, text + "\n").map_err(|e| format!("it's deployed, but {} can't be written: {e}", p.display()))?;
    }
    Ok(())
}

/// The team of the app a preview is made of.
fn app_to_preview(c: &Client, app: &str) -> Result<String, String> {
    let found = c.app(app)?.ok_or_else(|| format!("you have no app named {app}: deploy it once before you make previews of it"))?;
    Ok(found.team)
}

/// An app's static files or native libraries, packed into a temporary
/// bundle that goes when this does.
struct Bundle {
    path: PathBuf,
    sha: String,
    packed: store::assets::Packed,
}

impl Bundle {
    fn pack(dir: &Path, caps: &store::assets::Caps, except: &[&str]) -> Result<Bundle, String> {
        let kind = if caps.what == store::assets::LIBS.what { "libs" } else { "assets" };
        let path = std::env::temp_dir().join(format!("dod-{kind}-{}.tar", std::process::id()));
        let packed = store::assets::pack_except(dir, &path, caps, except);
        // From here on Drop removes the file, also when packing failed.
        let mut b = Bundle { path, sha: String::new(), packed: store::assets::Packed { files: 0, bytes: 0 } };
        b.packed = packed?;
        b.sha = store::bucket::sha256_file(&b.path)?.0;
        Ok(b)
    }
}

impl Bundle {
    fn describe(&self) -> String {
        format!("{} file{}, {}", self.packed.files, if self.packed.files == 1 { "" } else { "s" }, mb(self.packed.bytes))
    }
}

impl Drop for Bundle {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn apps_api(c: &Client, out: &AsJson) -> Result<(), String> {
    if out.json {
        return print_json(&c.apps()?);
    }
    let all: Vec<remote::App> = c.apps()?;
    if all.is_empty() {
        println!("no apps yet. Deploy one: run `dod deploy` in a Dart project folder");
        return Ok(());
    }
    let (previews, all): (Vec<_>, Vec<_>) = all.into_iter().partition(|a| a.preview.is_some());
    println!("{:<20} {:<27} {:<16} {:<13} {:>8}  DEPLOYED", "APP", "ID", "TEAM", "VERSION", "SIZE");
    for a in all {
        let label = if a.label.is_empty() { &a.name } else { &a.label };
        match &a.live {
            Some(v) => println!("{label:<20} {:<27} {:<16} {:<13} {:>8}  {}", a.name, a.team, v.version, mb(v.size), since(v.deployed_at)),
            None => println!("{label:<20} {:<27} {:<16} {:<13} {:>8}  -", a.name, a.team, "(removed)", "-"),
        }
    }
    if !previews.is_empty() {
        println!("and {} preview{}: dod preview list --app <app>", previews.len(), if previews.len() == 1 { "" } else { "s" });
    }
    Ok(())
}

/// Asks for the app's name before deleting `what`; an error if it's another.
fn ask_name(app: &str, what: &str) -> Result<(), String> {
    print!("This deletes {what}, for good.\nType {app} to go on: ");
    let mut typed = String::new();
    std::io::Write::flush(&mut std::io::stdout()).and_then(|_| std::io::stdin().read_line(&mut typed)).map_err(|e| e.to_string())?;
    match typed.trim() == app {
        true => Ok(()),
        false => Err("nothing was deleted: that isn't its name (in a script, use --yes)".into()),
    }
}

fn versions_api(c: &Client, app: &str, out: &AsJson) -> Result<(), String> {
    if out.json {
        return print_json(&c.versions(app)?);
    }
    let all: Vec<remote::Version> = c.versions(app)?;
    if all.is_empty() {
        return Err(format!("{app} was never deployed"));
    }
    println!("  {:<13} {:>8}  {:<14} {:<24} {:<13} SETTINGS", "VERSION", "SIZE", "DEPLOYED", "BY", "BUILD");
    for v in &all {
        let mut parts = v.settings.limits.clone();
        if !v.settings.env.is_empty() {
            parts.push(format!("env: {}", v.settings.env.join(" ")));
        }
        let settings = if parts.is_empty() { "defaults".into() } else { parts.join(", ") };
        let mark = if v.live { "*" } else { " " };
        let (by, build) = (v.source.by.as_deref().unwrap_or("-"), v.build.get(..12).unwrap_or("static site"));
        println!("{mark} {:<13} {:>8}  {:<14} {by:<24} {build:<13} {settings}", v.version, mb(v.size), since(v.deployed_at));
        if let Some(from) = v.source.line() {
            println!("    {from}");
        }
    }
    if !all.iter().any(|v| v.live) {
        println!("(removed: no version is live; `dod rollback {app}` makes the newest one live)");
    }
    Ok(())
}

fn history(c: &Client, app: &str, out: &AsJson) -> Result<(), String> {
    if out.json {
        return print_json(&c.events(app)?);
    }
    let events: Vec<remote::Event> = c.events(app)?;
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

fn domain(c: &Client, cmd: DomainCmd) -> Result<(), String> {
    let show = |d: &remote::AppDomain| {
        let state = match (d.checked, d.main) {
            (true, true) => "main address",
            (true, false) => "serves the app",
            (false, _) => "not checked yet",
        };
        println!("{:<40} {state}", d.domain);
        if !d.checked {
            for r in &d.records {
                println!("  {:<6} {:<40} {}", r.kind, r.name, r.value);
            }
        }
    };
    match cmd {
        DomainCmd::List { app, out } => {
            let app = app_name(app)?;
            if out.json {
                return print_json(&c.domains(&app)?);
            }
            let all: Vec<remote::AppDomain> = c.domains(&app)?;
            if all.is_empty() {
                println!("{app} has no domains of its own: dod domain add www.example.com");
            }
            all.iter().for_each(show);
        }
        DomainCmd::Add { domain, app } => {
            let d = c.add_domain(&app_name(app)?, &domain)?;
            show(&d);
            if !d.checked {
                println!("Make these DNS records, then: dod domain check {}", d.domain);
            }
        }
        DomainCmd::Check { domain, app } => {
            let app = app_name(app)?;
            let d = c.check_domain(&app, &domain)?;
            println!("{app} is served at {}", d.url);
        }
        DomainCmd::Main { domain, app } => {
            let app = app_name(app)?;
            c.main_domain(&app, domain.as_deref())?;
            match domain {
                Some(d) => println!("{app}: its other addresses lead to {d} now"),
                None => println!("{app}: no main address; each address serves it"),
            }
        }
        DomainCmd::Remove { domain, app } => {
            let app = app_name(app)?;
            c.remove_domain(&app, &domain)?;
            println!("{app} isn't served at {domain} any more");
        }
    }
    Ok(())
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
        EnvCmd::List { app, previews, out } => {
            let app = app_name(app)?;
            match (out.json, previews) {
                (true, true) => print_json(&c.preview_env(&app)?)?,
                (true, false) => print_json(&c.env(&app)?)?,
                (false, true) => print(&format!("{app} (its previews)"), &c.preview_env::<Vec<_>>(&app)?),
                (false, false) => print(&app, &c.env::<Vec<_>>(&app)?),
            }
        }
        EnvCmd::Set { vars, file, from_file, app, team, previews } => {
            let app = app_name(app)?;
            let set = wanted_env(&app, vars, file.as_deref(), from_file.as_deref())?;
            let names: Vec<_> = set.keys().cloned().collect();
            if previews {
                c.change_preview_env(&app, &set, &[])?;
                println!("set {} for previews of {app}: they get it with their next deploy", names.join(", "));
                return Ok(());
            }
            let r = c.change_env(&app, &set, &[], team.as_deref())?;
            println!("set {}{}", names.join(", "), team_of(c, &app, team.as_deref()));
            report(&app, &r, true);
        }
        EnvCmd::Unset { keys, app, previews } => {
            let app = app_name(app)?;
            let r = match previews {
                true => c.change_preview_env(&app, &Default::default(), &keys)?,
                false => c.change_env(&app, &Default::default(), &keys, None)?,
            };
            let removed: Vec<_> = keys.iter().filter(|k| !r.not_set.contains(k)).cloned().collect();
            if !removed.is_empty() {
                println!("removed {}", removed.join(", "));
            }
            match previews {
                true => {
                    r.not_set.iter().for_each(|k| println!("{k} isn't set for previews"));
                    println!("previews of {app} change with their next deploy");
                }
                false => report(&app, &r, !removed.is_empty()),
            }
        }
    }
    Ok(())
}

/// What `dod env set` sets. Only their names are ever printed.
fn wanted_env(
    app: &str,
    vars: Vec<String>,
    file: Option<&Path>,
    from_file: Option<&Path>,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    let read = |f: &Path| -> Result<String, String> {
        let mut text = String::new();
        data::read_input(Some(f))?.read_to_string(&mut text).map_err(|e| match e.kind() {
            std::io::ErrorKind::InvalidData => format!("{}: it isn't text (UTF-8), and a variable has to be", f.display()),
            _ => format!("{}: {e}", f.display()),
        })?;
        Ok(text)
    };
    if let Some(f) = from_file {
        return match vars.as_slice() {
            [name] if !name.contains('=') => Ok([(name.clone(), read(f)?)].into()),
            _ => Err("--from-file has the value of one variable: dod env set TLS_KEY --from-file key.pem".into()),
        };
    }
    let mut set = std::collections::BTreeMap::new();
    if let Some(f) = file {
        set.extend(envfile::parse(&read(f)?).map_err(|e| format!("{}: {e}", f.display()))?);
        if set.is_empty() {
            return Err(format!("{}: no variables in it", f.display()));
        }
    }
    for v in vars {
        let (k, val) = match v.split_once('=') {
            Some((k, val)) => (k.to_string(), val.to_string()),
            None => {
                let val = rpassword::prompt_password(format!("{v} for {app}: ")).map_err(|e| format!("reading {v}: {e}"))?;
                (v, val)
            }
        };
        set.insert(k, val);
    }
    Ok(set)
}

/// ` in shop of team acme`: which of your teams' apps it was. Empty if that
/// can't be told; the change is made by then.
fn team_of(c: &Client, app: &str, given: Option<&str>) -> String {
    let team = given.map(str::to_string).or_else(|| c.app(app).ok().flatten().map(|a| a.team));
    team.map(|t| format!(" in {app} of team {t}")).unwrap_or_default()
}

fn nodes(c: &Client, cmd: NodeCmd) -> Result<(), String> {
    match cmd {
        NodeCmd::List { out } => {
            if out.json {
                return print_json(&c.nodes()?);
            }
            println!("{:<24} {:<14} LAST SEEN", "NODE", "ADDED");
            for n in c.nodes::<Vec<remote::Node>>()? {
                let seen = n.last_seen_at.map(since).unwrap_or_else(|| "never".into());
                let paused = if n.paused { "  (paused)" } else { "" };
                println!("{:<24} {:<14} {seen}{paused}", n.name, since(n.created_at));
            }
        }
        NodeCmd::Add { name, allow_http } => {
            let n = c.create_node(&name, allow_http)?;
            println!("added node {}", n.name);
            println!("token: {}", n.token);
            match &n.join_command {
                Some(cmd) => println!("it's shown only now. On the new machine, as root:\n  {cmd}"),
                None => println!("it's shown only now. On the node: RUNTIME_API={} RUNTIME_NODE_TOKEN=<token>", c.describe()),
            }
        }
        NodeCmd::Pause { name } => {
            c.pause_node(&name, true)?;
            println!("{name} pauses within seconds: it stops its apps and answers 503 until `dod node resume {name}`");
        }
        NodeCmd::Resume { name } => {
            c.pause_node(&name, false)?;
            println!("{name} resumes within seconds: apps start on their next request");
        }
        NodeCmd::Remove { name } => {
            c.remove_node(&name)?;
            println!("node {name} removed: its token no longer works, and the key for app secrets was replaced");
            println!("The machine still has the bucket's S3 keys. If it isn't yours any more, change them:");
            println!("on the main server, sudo dod-server bucket keys");
        }
    }
    Ok(())
}

/// The names of the tokens that end with token `id` (None: the one in use):
/// those made with it, and with them.
fn made_with(c: &Client, id: Option<i64>) -> Vec<String> {
    let all: Vec<remote::Token> = c.tokens().unwrap_or_default();
    let mut ids: Vec<i64> = id.or_else(|| all.iter().find(|t| t.current).map(|t| t.id)).into_iter().collect();
    let mut names = Vec::new();
    let mut at = 0;
    while let Some(parent) = ids.get(at).copied() {
        for t in all.iter().filter(|t| t.parent_id == Some(parent)) {
            if !ids.contains(&t.id) {
                ids.push(t.id);
                names.push(t.name.clone());
            }
        }
        at += 1;
    }
    names
}

/// `, only for the app shop-k3f9x2`; empty for a token that reaches all.
fn reach(t: &remote::Token) -> String {
    match (&t.app, &t.team) {
        (Some(app), _) => format!(", only for the app {app}"),
        (None, Some(team)) => format!(", only for the team {team}"),
        _ => String::new(),
    }
}

fn also(names: &[String]) -> String {
    match names {
        [] => String::new(),
        names => format!(", and so are the tokens made with it: {}", names.join(", ")),
    }
}

fn tokens(c: &Client, cmd: TokenCmd) -> Result<(), String> {
    match cmd {
        TokenCmd::List { out } => {
            if out.json {
                return print_json(&c.tokens()?);
            }
            let all: Vec<remote::Token> = c.tokens()?;
            let w = all.iter().map(|t| t.name.chars().count()).max().unwrap_or(0).clamp(4, 40);
            println!("{:>4}  {:<w$} {:<13} {:<14} {:<14} EXPIRES", "ID", "NAME", "TOKEN", "CREATED", "LAST USED");
            for t in all {
                let used = t.last_used_at.map(since).unwrap_or_else(|| "never".into());
                let expires = t.expires_at.map(|e| e.format("%Y-%m-%d").to_string()).unwrap_or_else(|| "never".into());
                let mark = if t.current { " (this one)" } else { "" };
                let mark = format!("{}{mark}", reach(&t));
                let name: String = t.name.chars().take(w).collect();
                println!("{:>4}  {:<w$} {:<13} {:<14} {:<14} {expires}{mark}", t.id, name, format!("{}…", t.prefix), since(t.created_at), used);
            }
        }
        TokenCmd::Create { name, new } => {
            let t = c.create_token(&name, &new)?;
            if t.info.team.is_none() && (new.team.is_some() || new.app.is_some()) {
                c.revoke_token(t.info.id)?;
                return Err("this deploy service is too old for tokens for one team or app: update it".into());
            }
            println!("token {} ({}): {}", t.info.id, t.info.name, t.token);
            println!("it may: {}{}", t.info.scopes.join(", "), reach(&t.info));
            println!("it's shown only now. Use it as DOD_TOKEN (with DOD_API={}), e.g. in CI", c.describe());
            println!("It ends with the token that made it: `dod logout` here revokes it too. For one that stays, use Tokens in the console.");
        }
        TokenCmd::Revoke { id } => {
            let with = made_with(c, Some(id));
            c.revoke_token(id)?;
            println!("token {id} revoked{}", also(&with));
        }
    }
    Ok(())
}

fn teams(c: &Client, cmd: TeamCmd) -> Result<(), String> {
    match cmd {
        TeamCmd::List { out } => {
            if out.json {
                let (teams, invitations): (serde_json::Value, serde_json::Value) = (c.teams()?, c.invitations()?);
                return print_json(&serde_json::json!({ "teams": teams, "invitations": invitations }));
            }
            for t in c.teams::<Vec<remote::Team>>()? {
                println!("{:<24} {}", t.name, t.role);
            }
            for i in c.invitations::<Vec<remote::Invitation>>().unwrap_or_default() {
                println!("{:<24} {}, not joined yet: {} added you. `dod team accept {}` to join", i.team, i.role, i.owners.join(", "), i.team);
            }
        }
        TeamCmd::Create { name } => {
            let t = c.create_team(&name)?;
            println!("created team {} (you're its owner). Add people with `dod team add {} <email>`", t.name, t.name);
        }
        TeamCmd::Rename { team, new_name } => {
            let t = c.rename_team(&team, &new_name)?;
            println!("{team} is now {}", t.name);
        }
        TeamCmd::Delete { team, yes } => {
            if !yes {
                ask_name(&team, &format!("the team {team}, and the API tokens for it"))?;
            }
            c.delete_team(&team)?;
            println!("the team {team} is deleted.");
        }
        TeamCmd::Members { team, out } => {
            if out.json {
                return print_json(&c.members(&team)?);
            }
            for m in c.members::<Vec<remote::Member>>(&team)? {
                println!("{:<32} {}{}", m.email, m.role, if m.pending { " (hasn't accepted yet)" } else { "" });
            }
        }
        TeamCmd::Add { team, email, owner } => {
            let m = c.add_member(&team, &email, owner)?;
            match m.pending {
                false => println!("{} is in {team} as {}", m.email, m.role),
                true => println!("{} is added to {team} as {}, once they accept: in the console under Teams, or `dod team accept {team}`", m.email, m.role),
            }
        }
        TeamCmd::Accept { team } => {
            let t = c.accept_team(&team)?;
            println!("you're in {} as {}", t.name, t.role);
        }
        TeamCmd::Decline { team } => {
            c.decline_team(&team)?;
            println!("you didn't join {team}");
        }
        TeamCmd::Remove { team, email } => {
            c.remove_member(&team, &email)?;
            println!("{email} removed from {team}");
        }
    }
    Ok(())
}

fn stats(c: &Client, app: &str, range: &str, out: &AsJson) -> Result<(), String> {
    if out.json {
        return print_json(&c.stats(app, range)?);
    }
    let s: remote::Stats = c.stats(app, range)?;
    let t = &s.totals;
    println!("{app}, last {range}");
    println!("requests     {}  ({} ok, {} redirects, {} client errors, {} server errors)", t.requests, t.s2xx, t.s3xx, t.s4xx, t.s5xx);
    println!("cold starts  {}", t.cold_starts);
    let ms = |v: Option<f64>| v.map_or("-".into(), |v| format!("{v:.0}ms"));
    println!("latency      50% within {}, 95% within {}, 99% within {}", ms(t.p50_ms), ms(t.p95_ms), ms(t.p99_ms));
    if let (Some(cpu), Some(peak)) = (t.cpu_percent, t.cpu_peak_percent) {
        println!("CPU          {cpu:.1}% of a core while it ran, {peak:.1}% at most");
    }
    if let (Some(mem), Some(peak)) = (t.mem_bytes, t.mem_peak_bytes) {
        println!("memory       {} while it ran, {} at most", mb(mem), mb(peak));
    }
    if !s.paths.is_empty() {
        println!("busiest paths");
        for p in s.paths.iter().take(10) {
            println!("  {:>8}  {}", p.requests, data::shown(&p.path));
        }
    }
    Ok(())
}

/// That the folder with an app's static files is there. Often a build makes
/// it, and git doesn't have it.
fn there(files: &Path) -> Result<(), String> {
    if files.is_dir() {
        return Ok(());
    }
    Err(format!(
        "assets: {}: no such folder. If a build makes it, run that first. Deploying from GitHub? Set the app's build command in the console: Settings, GitHub",
        files.display()
    ))
}

fn since(t: chrono::DateTime<chrono::Utc>) -> String {
    let secs = (chrono::Utc::now() - t).num_seconds().max(0) as u64;
    format!("{} ago", dur(Duration::from_secs(secs)))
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
