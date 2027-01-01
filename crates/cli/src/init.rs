//! `dod init`: a new project that deploys as it is, or the settings file for
//! one that is there.

use std::path::{Path, PathBuf};

use clap::ValueEnum;

#[derive(Clone, Copy, PartialEq, Eq, Debug, ValueEnum)]
pub enum Template {
    /// One handler, with the SDK's own server.
    Plain,
    /// A Shelf app with a router.
    Shelf,
    /// A folder of files: no server.
    Site,
}

const SETTINGS: &str = include_str!("../templates/app.toml");

/// What the templates call the app.
const NAME: &str = "my_app";

impl Template {
    /// Its files: their path, and their text with [`NAME`] in it.
    fn files(self) -> &'static [(&'static str, &'static str)] {
        macro_rules! files {
            ($dir:literal $($path:literal $file:literal)*) => { &[$(($path, include_str!(concat!("../templates/", $dir, "/", $file)))),*] };
        }
        match self {
            // `gitignore`, without its dot: it would work on the template itself.
            Template::Plain => files!("plain" "pubspec.yaml" "pubspec.yaml" "bin/server.dart" "bin/server.dart" "app.toml" "../app.toml" ".gitignore" "gitignore"),
            Template::Shelf => files!("shelf" "pubspec.yaml" "pubspec.yaml" "bin/server.dart" "bin/server.dart" "app.toml" "../app.toml" ".gitignore" "gitignore"),
            Template::Site => files!("site" "app.toml" "app.toml" "public/index.html" "public/index.html" "public/404.html" "public/404.html" "public/style.css" "public/style.css"),
        }
    }
}

pub fn run(dir: Option<PathBuf>, template: Option<Template>) -> Result<(), String> {
    let dir = dir.unwrap_or_else(|| ".".into());
    let here = dir == Path::new(".");
    if let Some(what) = existing(&dir) {
        // A template would be a second app in it.
        if template.is_some() {
            return Err(format!("{} has {what} already: run dod init without --template to add only an app.toml, or name a new folder", dir.display()));
        }
        write(&dir, &[("app.toml", SETTINGS.to_string())])?;
        println!("added {}: every setting in it is optional", dir.join("app.toml").display());
        println!("To make an existing server listen where Dart on Demand asks it to: https://github.com/ishafiul/dart_on_demand/blob/main/docs/apps.md");
        return Ok(());
    }
    let template = template.unwrap_or(Template::Plain);
    let name = package_name(&folder_name(&dir)?);
    // A new repository often has a .gitignore: that one is as good.
    let wanted = template.files().iter().filter(|(path, _)| *path != ".gitignore" || !dir.join(path).exists());
    let files: Vec<_> = wanted.map(|(path, text)| (*path, text.replace(NAME, &name))).collect();
    write(&dir, &files)?;
    println!("made {name} in {}:", if here { "this folder".into() } else { dir.display().to_string() });
    files.iter().for_each(|(path, _)| println!("  {path}"));
    println!("\nNext:");
    if !here {
        println!("  cd {}", dir.display());
    }
    if template != Template::Site {
        println!("  dart pub get && dart run bin/server.dart   # on http://localhost:8081");
    }
    println!("  dod deploy");
    Ok(())
}

/// What makes `dir` a project that is there already.
fn existing(dir: &Path) -> Option<&'static str> {
    ["pubspec.yaml", "index.html", "app.toml"].into_iter().find(|f| dir.join(f).exists())
}

fn folder_name(dir: &Path) -> Result<String, String> {
    let full = match dir.exists() {
        true => std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?,
        false => dir.to_path_buf(),
    };
    Ok(full.file_name().ok_or_else(|| format!("{}: has no name for the app. Name a folder: dod init my_app", dir.display()))?.to_string_lossy().into_owned())
}

/// `folder` as a name Dart takes for a package: `My-API 2` as `my_api_2`.
fn package_name(folder: &str) -> String {
    let mut name = String::new();
    for c in folder.chars() {
        match c.to_ascii_lowercase() {
            c if c.is_ascii_lowercase() || c.is_ascii_digit() => name.push(c),
            _ if !name.is_empty() && !name.ends_with('_') => name.push('_'),
            _ => {}
        }
    }
    let name = name.trim_end_matches('_');
    // Words of the language, and packages the app uses itself.
    const TAKEN: [&str; 37] = [
        "assert", "break", "case", "catch", "class", "const", "continue", "default", "do", "else", "enum", "extends", "false", "final",
        "finally", "for", "if", "in", "is", "new", "null", "rethrow", "return", "super", "switch", "this", "throw", "true", "try", "var",
        "void", "while", "with", "runtime_sdk", "shelf", "shelf_router", "dod_platform",
    ];
    match name {
        "" => NAME.into(),
        n if TAKEN.contains(&n) => format!("{n}_app"),
        n if n.starts_with(|c: char| c.is_ascii_digit()) => format!("app_{n}"),
        n => n.into(),
    }
}

/// Writes all of `files` into `dir`, or none if one of them is there.
fn write(dir: &Path, files: &[(&str, String)]) -> Result<(), String> {
    if let Some((path, _)) = files.iter().find(|(p, _)| dir.join(p).symlink_metadata().is_ok()) {
        return Err(format!("{} is there already, so nothing was written", dir.join(path).display()));
    }
    for (path, text) in files {
        let path = dir.join(path);
        let fail = |e: std::io::Error| format!("{}: {e}", path.display());
        std::fs::create_dir_all(path.parent().expect("in a folder")).map_err(fail)?;
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(fail)?;
        std::io::Write::write_all(&mut file, text.as_bytes()).map_err(fail)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dod-init-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_new_project_is_one_dod_deploys() {
        let dir = folder("new");
        for (t, kind) in [(Template::Plain, crate::site::Kind::Dart), (Template::Shelf, crate::site::Kind::Dart), (Template::Site, crate::site::Kind::Folder)] {
            let app = dir.join(format!("My-{t:?} 1"));
            run(Some(app.clone()), Some(t)).unwrap();
            assert_eq!(crate::site::Kind::of(&app), kind);
            let settings = std::fs::read_to_string(app.join("app.toml")).unwrap();
            let settings = store::settings::parse_settings(&settings, &store::settings::Limits::default()).unwrap();
            let name = format!("my_{}_1", format!("{t:?}").to_lowercase());
            match kind {
                crate::site::Kind::Dart => assert_eq!(crate::build::Project::open(&app, None).unwrap().name, name),
                _ => {
                    assert!(app.join(settings.assets.unwrap()).join("index.html").is_file());
                    assert!(std::fs::read_to_string(app.join("public/index.html")).unwrap().contains(&format!("<title>{name}</title>")));
                }
            }
            // Once more: nothing of it is touched.
            assert!(run(Some(app.clone()), Some(t)).unwrap_err().contains("already"));
            assert!(run(Some(app), None).unwrap_err().contains("nothing was written"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_project_that_is_there_only_gets_settings() {
        let dir = folder("there");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("pubspec.yaml"), "name: shop\n").unwrap();
        run(Some(dir.clone()), None).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        assert_eq!(std::fs::read_to_string(dir.join("pubspec.yaml")).unwrap(), "name: shop\n");
        // A file that a template has: none of it is written.
        std::fs::remove_file(dir.join("pubspec.yaml")).unwrap();
        std::fs::remove_file(dir.join("app.toml")).unwrap();
        std::fs::write(dir.join(".gitignore"), "x").unwrap();
        std::fs::create_dir(dir.join("bin")).unwrap();
        std::fs::write(dir.join("bin/server.dart"), "x").unwrap();
        assert!(run(Some(dir.clone()), None).unwrap_err().contains("server.dart"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        // A new repository's .gitignore stays.
        std::fs::remove_dir_all(dir.join("bin")).unwrap();
        run(Some(dir.clone()), None).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(".gitignore")).unwrap(), "x");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_setting_in_the_file_is_one_a_deploy_takes() {
        // Uncommented: from `# memory = …` to the end.
        let on: Vec<&str> = SETTINGS.lines().skip_while(|l| !l.is_empty()).map(|l| l.strip_prefix("# ").unwrap_or(l)).collect();
        let s = store::settings::parse_settings(&on.join("\n"), &store::settings::Limits::default()).unwrap();
        assert!(s.assets.is_some());
    }

    #[test]
    fn folders_become_package_names() {
        for (folder, name) in [("My-API 2", "my_api_2"), ("2048", "app_2048"), ("shelf", "shelf_app"), ("class", "class_app"), ("--", "my_app"), ("Æ", "my_app")] {
            assert_eq!(package_name(folder), name);
        }
    }
}
