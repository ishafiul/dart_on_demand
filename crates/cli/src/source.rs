//! Where a version comes from: the commit a project is at, and what
//! `dod deploy --message` says about it. Kept with the version, for
//! `dod versions` and the console.

use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
pub struct Source {
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub uncommitted: bool,
    #[serde(default)]
    pub note: Option<String>,
    /// Who deployed it; only in answers.
    #[serde(default, skip_serializing)]
    pub by: Option<String>,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

impl Source {
    /// Of the project in `dir`. `DOD_COMMIT` and `DOD_MESSAGE` say it in CI,
    /// where the checkout can be a merge that is no commit of the branch.
    pub fn of(dir: &Path, message: Option<String>) -> Source {
        let dir = if dir.is_dir() { dir } else { dir.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")) };
        let note = message.or_else(|| var("DOD_MESSAGE"));
        Source { note, ..Source::in_git(dir, var("DOD_COMMIT")) }
    }

    fn in_git(dir: &Path, given: Option<String>) -> Source {
        if let Some(commit) = given {
            let is_hash = commit.len() >= 7 && commit.bytes().all(|b| b.is_ascii_hexdigit());
            let title = is_hash.then(|| git(dir, &["log", "-1", "--format=%s", &commit])).flatten();
            return Source { commit: Some(commit), title, ..Source::default() };
        }
        // Nothing outside a git repository, or without git.
        let Some(head) = git(dir, &["log", "-1", "--format=%H%n%s"]) else { return Source::default() };
        let (commit, title) = head.split_once('\n').unwrap_or((&head, ""));
        // What a build leaves isn't a change, also when nothing ignores it.
        let changes = git(dir, &["status", "--porcelain", "--", ".", ":(exclude,glob)**/.dart_tool/**"]);
        Source {
            commit: Some(commit.to_string()),
            title: Some(title.to_string()),
            uncommitted: changes.is_some_and(|c| !c.is_empty()),
            ..Source::default()
        }
    }

    /// `0123456 Fix the cart (uncommitted changes): before the sale`; None if
    /// it says nothing.
    pub fn line(&self) -> Option<String> {
        let mut s = String::new();
        if let Some(commit) = &self.commit {
            s.push_str(commit.get(..7).unwrap_or(commit));
            if let Some(title) = self.title.as_ref().filter(|t| !t.is_empty()) {
                s.push_str(&format!(" {title}"));
            }
            if self.uncommitted {
                s.push_str(" (uncommitted changes)");
            }
        }
        if let Some(note) = self.note.as_ref().filter(|n| !n.is_empty()) {
            s.push_str(if s.is_empty() { "" } else { ": " });
            s.push_str(note);
        }
        (!s.is_empty()).then(|| crate::data::shown(&s))
    }
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_in_git_says_its_commit_and_whether_it_has_changes() {
        let dir = std::env::temp_dir().join(format!("dod-source-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("app/.dart_tool")).unwrap();
        let run = |args: &[&str]| {
            let who = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
            assert!(Command::new("git").arg("-C").arg(&dir).args(who).args(args).output().unwrap().status.success(), "{args:?}");
        };
        // Given no repository, then nothing is said.
        let app = dir.join("app");
        // (a temporary folder is in none)
        assert_eq!(Source::in_git(&app, None), Source::default());

        run(&["init", "-q"]);
        std::fs::write(app.join("main.dart"), "1").unwrap();
        run(&["add", "app/main.dart"]);
        run(&["commit", "-q", "--no-verify", "-m", "Fix the cart\n\nmore"]);
        std::fs::write(app.join(".dart_tool/x"), "").unwrap();
        std::fs::write(dir.join("elsewhere"), "").unwrap();
        let s = Source::in_git(&app, None);
        let commit = s.commit.clone().unwrap();
        assert_eq!((commit.len(), s.title.as_deref(), s.uncommitted), (40, Some("Fix the cart"), false));
        assert_eq!(s.line().unwrap(), format!("{} Fix the cart", &commit[..7]));

        std::fs::write(app.join("main.dart"), "2").unwrap();
        assert!(Source::in_git(&app, None).uncommitted);
        // Said by CI: that commit, whatever is checked out.
        let s = Source::in_git(&app, Some(commit.clone()));
        assert_eq!((s.commit, s.title.as_deref(), s.uncommitted), (Some(commit), Some("Fix the cart"), false));
        assert_eq!(Source::in_git(&app, Some("--output=x".into())).title, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_line_says_what_is_known() {
        let note = Some("before the\u{1b} sale".to_string());
        assert_eq!(Source { note: note.clone(), ..Source::default() }.line().unwrap(), "before the\u{fffd} sale");
        let all = Source { commit: Some("0123456789".into()), title: Some("Fix".into()), uncommitted: true, note, by: None };
        assert_eq!(all.line().unwrap(), "0123456 Fix (uncommitted changes): before the\u{fffd} sale");
        assert_eq!(Source::default().line(), None);
    }
}
