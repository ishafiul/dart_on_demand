//! `dod`: deploy and manage apps in a bucket. Runtime nodes that serve the
//! same bucket (`RUNTIME_BUCKET`) pick up changes within a poll.
//!
//! It only talks to the bucket, never to a node, so it works the same with
//! one node or many, and while nodes are down.
//!
//! `dod deploy` in a Dart project folder builds it ([`build`]) and uploads it.

mod build;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clap::{Parser, Subcommand};

use store::blob;
use store::bucket::{Bucket, Built, Manifest};

#[derive(Parser)]
#[command(name = "dod", version, about = "Deploy and manage apps for the runtime", long_about = None)]
struct Cli {
    /// Bucket of deployed apps: s3://<bucket>, a path or file:// (the runtime's RUNTIME_BUCKET).
    #[arg(long, global = true, env = "RUNTIME_BUCKET", value_name = "URL")]
    bucket: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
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
    if let Cmd::Build { path, entry } = &cmd {
        let project = build::Project::open(&path.clone().unwrap_or_else(|| ".".into()), entry.as_deref())?;
        let out = project.build(&build::Sdk::find(env_dir)?)?;
        let size = std::fs::metadata(&out.aot).map(|m| m.len()).unwrap_or(0);
        println!("built {} ({}, {})", out.aot.display(), mb(size), out.built.target);
        return Ok(());
    }
    let url = bucket.ok_or("no bucket: set RUNTIME_BUCKET in .env (see .env.example) or pass --bucket")?;
    let b = Bucket::new(blob::open(url)?);
    match cmd {
        Cmd::Build { .. } => unreachable!(),
        Cmd::Deploy { path, name, entry, settings, no_settings } => {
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
            deploy(&b, &app, &aot, settings, &built)
        }
        Cmd::Apps => apps(&b),
        Cmd::Versions { app } => versions(&b, &app),
        Cmd::Rollback { app, version } => {
            let (from, to) = b.rollback(&app, version.as_deref())?;
            let was = from.map(|m| format!(" (was {})", m.version)).unwrap_or_default();
            println!("{app}: version {} is live again{was}", to.version);
            Ok(())
        }
        Cmd::Remove { app } => {
            if b.remove(&app)? {
                println!("{app}: removed. Running nodes stop it within a poll; `dod rollback {app}` brings it back.");
                Ok(())
            } else {
                Err(format!("{app} is not deployed"))
            }
        }
    }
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
