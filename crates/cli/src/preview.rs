//! `dod deploy --preview` and `dod preview`: versions of an app to try at an
//! address of their own.

use std::path::Path;
use std::process::Command;

use clap::Subcommand;

use crate::remote::{Client, Preview};
use crate::{app_name, dur, print_json, AsJson};

/// The longest name the service takes.
const LONGEST: usize = 30;

#[derive(Subcommand)]
pub enum PreviewCmd {
    /// List an app's previews: address, data, and when they're deleted.
    List {
        /// Default: the Dart project in this folder.
        #[arg(long, short)]
        app: Option<String>,
        #[command(flatten)]
        out: AsJson,
    },
    /// Make what a preview runs the app's live version, without building it
    /// again. The app keeps its own env and data, and the preview stays.
    Promote {
        preview: String,
        #[arg(long, short)]
        app: Option<String>,
    },
    /// Delete a preview now, with everything it stored.
    Delete {
        preview: String,
        #[arg(long, short)]
        app: Option<String>,
    },
}

/// What `dod deploy --preview` was asked for.
pub struct Wanted {
    pub name: String,
    pub share_data: bool,
    pub days: Option<u32>,
}

impl Wanted {
    /// `given` is the name after `--preview`; empty: the git branch of `dir`.
    pub fn new(given: &str, dir: &Path, share_data: bool, days: Option<u32>) -> Result<Wanted, String> {
        if given.contains(['/', '.']) {
            return Err(format!("{given:?} can't be a preview's name. For a folder, put it first: dod deploy {given} --preview"));
        }
        let name = match given {
            "" => slug(&branch(dir)?).ok_or("the git branch has no letters or digits for a name: pass --preview <name>")?,
            n => n.to_string(),
        };
        Ok(Wanted { name, share_data, days })
    }
}

fn branch(dir: &Path) -> Result<String, String> {
    let dir = if dir.is_dir() { dir } else { dir.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")) };
    let out = Command::new("git").arg("-C").arg(dir).args(["symbolic-ref", "--short", "-q", "HEAD"]).output();
    match out {
        Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).trim().to_string()),
        _ => Err("there's no git branch here to name the preview after: pass --preview <name>".into()),
    }
}

/// `feat/New cart` as `feat-new-cart`. A long one is cut and gets a hash, so
/// two that start the same stay apart.
fn slug(branch: &str) -> Option<String> {
    let mut s = String::new();
    for c in branch.chars() {
        match c.to_ascii_lowercase() {
            c if c.is_ascii_lowercase() || c.is_ascii_digit() => s.push(c),
            _ if !s.is_empty() && !s.ends_with('-') => s.push('-'),
            _ => {}
        }
    }
    let s = s.trim_end_matches('-');
    if s.len() > LONGEST {
        use sha2::Digest;
        let hash = sha2::Sha256::digest(branch.as_bytes());
        let cut = s[..LONGEST - 7].trim_end_matches('-');
        return Some(format!("{cut}-{:02x}{:02x}{:02x}", hash[0], hash[1], hash[2]));
    }
    Some(s.to_string()).filter(|s| !s.is_empty())
}

/// `in 6d23h`
pub fn left(t: chrono::DateTime<chrono::Utc>) -> String {
    match (t - chrono::Utc::now()).to_std() {
        Ok(d) => format!("in {}", dur(d)),
        Err(_) => "soon".into(),
    }
}

pub fn run(c: &Client, cmd: PreviewCmd) -> Result<(), String> {
    match cmd {
        PreviewCmd::List { app, out } => {
            let app = app_name(app)?;
            if out.json {
                return print_json(&c.previews(&app)?);
            }
            let all: Vec<Preview> = c.previews(&app)?;
            if all.is_empty() {
                println!("{app} has no previews. Make one in its folder: dod deploy --preview");
                return Ok(());
            }
            println!("{:<30} {:<13} {:<7} {:<12} ADDRESS", "PREVIEW", "VERSION", "DATA", "DELETED");
            for p in all {
                let version = p.live.as_ref().map_or("(offline)", |v| v.version.as_str());
                let data = if p.shared_data { "shared" } else { "own" };
                let until = p.expires_at.map(left).unwrap_or_else(|| "-".into());
                println!("{:<30} {version:<13} {data:<7} {until:<12} {}", p.preview, p.url.as_deref().unwrap_or(&p.app));
                if let Some(from) = p.live.as_ref().and_then(|v| v.source.line()) {
                    println!("    {from}");
                }
            }
        }
        PreviewCmd::Promote { preview, app } => {
            let app = app_name(app)?;
            let d = c.promote_preview(&app, &preview)?;
            match &d.previous {
                Some(p) if *p == d.version => println!("{app}: version {} was already live", d.version),
                Some(p) => println!("{app}: version {} from {preview} is live (was {p})", d.version),
                None => println!("{app}: version {} from {preview} is live", d.version),
            }
            if let Some(url) = &d.url {
                println!("  {url}");
            }
        }
        PreviewCmd::Delete { preview, app } => {
            let app = app_name(app)?;
            c.delete_preview(&app, &preview)?;
            println!("{app}: the preview {preview} is deleted, with what it stored");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_becomes_a_name() {
        assert_eq!(slug("feat/New_cart!").as_deref(), Some("feat-new-cart"));
        assert_eq!(slug("--x--").as_deref(), Some("x"));
        assert_eq!(slug("æøå"), None);
        // Long ones stay apart, and within what the service takes.
        let (a, b) = (slug(&format!("{}a", "long-".repeat(9))).unwrap(), slug(&format!("{}b", "long-".repeat(9))).unwrap());
        assert!(a != b && a.len() <= LONGEST && a.starts_with("long-long-"), "{a} {b}");
        assert!(!a.contains("--"));
    }

    #[test]
    fn a_folder_after_preview_is_told_apart() {
        assert!(Wanted::new("./site", Path::new("."), false, None).err().unwrap().contains("dod deploy ./site --preview"));
        assert_eq!(Wanted::new("pr-12", Path::new("."), false, None).unwrap().name, "pr-12");
    }
}
