//! Static sites: apps that are only files, which nodes serve without ever
//! starting a process.
//!
//! - **A folder** with no `pubspec.yaml`: plain HTML, or the output of a
//!   front-end build (`dist/`). The site is the folder itself, or the folder
//!   `assets` in its `app.toml` names.
//! - **A Flutter project**: `dod deploy` runs `flutter build web` and deploys
//!   `build/web` as a single-page app.

use std::path::{Path, PathBuf};
use std::process::Command;

/// What `dod deploy <folder>` finds there.
#[derive(Debug, PartialEq, Eq)]
pub enum Kind {
    /// A Dart package: built into a snapshot.
    Dart,
    /// A Flutter app: built for the web into static files.
    Flutter,
    /// No pubspec.yaml: the files are the site.
    Folder,
}

impl Kind {
    pub fn of(dir: &Path) -> Kind {
        match std::fs::read_to_string(dir.join("pubspec.yaml")) {
            Ok(text) if is_flutter(&text) => Kind::Flutter,
            Ok(_) => Kind::Dart,
            Err(_) => Kind::Folder,
        }
    }
}

/// A Flutter app: it depends on the Flutter SDK (`sdk: flutter`).
fn is_flutter(pubspec: &str) -> bool {
    pubspec.lines().any(|l| l.split('#').next().unwrap_or_default().trim() == "sdk: flutter")
}

/// A static site to deploy.
pub struct Site {
    /// The project folder: its name and `app.toml` come from here.
    pub project: PathBuf,
    /// The folder of files to serve; None: what `assets` in the settings
    /// names, else the project folder itself.
    pub files: Option<PathBuf>,
    /// The app name the project gives (pubspec.yaml's `name`).
    pub name: Option<String>,
    /// Served as a single-page app unless the settings say `spa = false`.
    pub spa: bool,
}

impl Site {
    /// A folder of files.
    pub fn folder(dir: &Path) -> Result<Site, String> {
        let project = std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        if !project.is_dir() {
            return Err(format!("{}: pass a folder, a Dart or Flutter project, or an .aot file", dir.display()));
        }
        Ok(Site { project, files: None, name: None, spa: false })
    }

    /// A Flutter app, built with `flutter build web`.
    pub fn flutter(dir: &Path) -> Result<Site, String> {
        let project = std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        if !project.join("web/index.html").is_file() {
            return Err(format!(
                "{}: a Flutter app without the web platform (no web/index.html). Add it: flutter create --platforms web .",
                project.display()
            ));
        }
        println!("Flutter project: running flutter build web");
        crate::build::step("flutter", Command::new(flutter_cli()).args(["build", "web", "--release"]).current_dir(&project))
            .map_err(|e| if e.contains("cannot run") { format!("{e} (install Flutter, or set FLUTTER_ROOT)") } else { e })?;
        let files = project.join("build/web");
        if !files.join("index.html").is_file() {
            return Err(format!("{}: flutter build web made no index.html", files.display()));
        }
        Ok(Site { name: crate::build::project_name(&project), project, files: Some(files), spa: true })
    }

    /// The folder to serve, and the paths in it to leave out: the settings
    /// file and `app.toml`, when the site is the project folder itself. `assets` is the
    /// settings' own folder, relative to `settings`.
    pub fn files(&self, settings: Option<&Path>, assets: Option<&str>) -> Result<(PathBuf, Vec<String>), String> {
        if let Some(files) = &self.files {
            if assets.is_some() {
                return Err(format!(
                    "assets: a Flutter app serves what flutter build web makes ({}); remove assets from the settings",
                    files.display()
                ));
            }
            return Ok((files.clone(), Vec::new()));
        }
        if let Some(a) = assets {
            let base = settings.and_then(Path::parent).unwrap_or(&self.project);
            return Ok((base.join(a), Vec::new()));
        }
        // `app.toml` also when other settings are used, or none: it can name
        // things visitors shouldn't know.
        let mut except = vec!["app.toml".to_string()];
        let used = settings
            .and_then(|s| std::fs::canonicalize(s).ok())
            .and_then(|s| s.strip_prefix(&self.project).ok().map(|r| r.to_string_lossy().replace('\\', "/")));
        except.extend(used.filter(|u| u != "app.toml"));
        Ok((self.project.clone(), except))
    }
}

/// Settings with `spa = true` added, unless they set `spa` themselves.
pub fn with_spa(settings: &str) -> Result<String, String> {
    let table: toml::Table = settings.parse().map_err(|e: toml::de::Error| e.message().to_string())?;
    Ok(match table.get("spa") {
        Some(_) => settings.to_string(),
        // First, so it isn't read as part of a table further down.
        None => format!("spa = true\n{settings}"),
    })
}

/// The flutter CLI: `$FLUTTER_ROOT/bin/flutter`, else the one on PATH.
fn flutter_cli() -> PathBuf {
    std::env::var_os("FLUTTER_ROOT")
        .map(|r| PathBuf::from(r).join("bin/flutter"))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("flutter"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_flutter_apps_from_dart_packages_and_folders() {
        let dir = std::env::temp_dir().join(format!("dod-site-kind-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Kind::of(&dir), Kind::Folder);
        std::fs::write(dir.join("pubspec.yaml"), "name: api\ndependencies:\n  shelf: ^1.4.0\n").unwrap();
        assert_eq!(Kind::of(&dir), Kind::Dart);
        std::fs::write(dir.join("pubspec.yaml"), "name: app\ndependencies:\n  flutter:\n    sdk: flutter # the SDK\n").unwrap();
        assert_eq!(Kind::of(&dir), Kind::Flutter);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_serves_itself_without_its_settings() {
        let dir = std::env::temp_dir().join(format!("dod-site-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("dist")).unwrap();
        std::fs::write(dir.join("app.toml"), "").unwrap();
        let site = Site::folder(&dir).unwrap();
        let settings = dir.join("app.toml");
        let (files, except) = site.files(Some(&settings), None).unwrap();
        assert_eq!((files, except), (site.project.clone(), vec!["app.toml".to_string()]));
        // Also when it isn't the settings in use
        assert_eq!(site.files(None, None).unwrap().1, vec!["app.toml"]);
        let other = dir.join("staging.toml");
        std::fs::write(&other, "").unwrap();
        assert_eq!(site.files(Some(&other), None).unwrap().1, vec!["app.toml", "staging.toml"]);
        let (files, except) = site.files(Some(&settings), Some("dist")).unwrap();
        assert_eq!((files, except.len()), (dir.join("dist"), 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spa_is_added_first_unless_set() {
        assert_eq!(with_spa("").unwrap(), "spa = true\n");
        assert_eq!(with_spa("[env]\nA = \"1\"\n").unwrap(), "spa = true\n[env]\nA = \"1\"\n");
        assert_eq!(with_spa("spa = false\n").unwrap(), "spa = false\n");
    }
}
