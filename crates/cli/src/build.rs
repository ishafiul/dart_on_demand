//! Compiles a Dart project into an AOT snapshot, the way `build.sh` does.
//!
//! `dart compile aot-snapshot` refuses packages with build hooks (rust_http
//! has one), so this runs the two steps it runs itself: `gen_kernel_aot`
//! (whole-program AOT kernel), then `gen_snapshot` (machine code, ELF). The
//! hook isn't needed: apps load rust_http's library from `RUST_HTTP_LIB`,
//! which the node sets.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use store::bucket::{host_target, sdk_version, Built};

pub struct Project {
    pub dir: PathBuf,
    /// `name` in pubspec.yaml.
    pub name: String,
    pub entry: PathBuf,
}

pub struct Output {
    pub aot: PathBuf,
    pub built: Built,
}

impl Project {
    /// The Dart package in `dir`; `entry` defaults to bin/server.dart,
    /// bin/main.dart or bin/<name>.dart. In a pub workspace root (a Serverpod
    /// project is one), the one member package that has such a file.
    pub fn open(dir: &Path, entry: Option<&Path>) -> Result<Project, String> {
        // Absolute, because the compiler runs inside the project folder and
        // would read a relative output path from there.
        let dir = &std::fs::canonicalize(dir)
            .map_err(|e| format!("{}: {e} (pass a Dart project folder: dod deploy <folder>)", dir.display()))?;
        let pubspec = dir.join("pubspec.yaml");
        let text = std::fs::read_to_string(&pubspec).map_err(|e| {
            format!("{}: {e} (run dod in a Dart project folder, or pass one: dod deploy <folder>)", pubspec.display())
        })?;
        let name = pubspec_name(&text).ok_or_else(|| format!("{}: no `name:`", pubspec.display()))?;
        if entry.is_none() && default_entry(dir, &name).is_none() && is_dart_frog(dir, &text) {
            return Project::dart_frog(dir);
        }
        let members = workspace_members(&text);
        if entry.is_none() && !members.is_empty() && default_entry(dir, &name).is_none() {
            let servers: Vec<&String> =
                members.iter().filter(|m| *m != "." && Project::open(&dir.join(m), None).is_ok()).collect();
            return match servers.as_slice() {
                [one] => Project::open(&dir.join(one), None),
                [] => Err(format!("{}: a workspace, and none of its packages has a bin/server.dart or bin/main.dart", dir.display())),
                many => Err(format!(
                    "{}: a workspace with several servers ({}): run dod in one of them, or pass it: dod deploy <folder>",
                    dir.display(),
                    many.iter().map(|m| m.as_str()).collect::<Vec<_>>().join(", ")
                )),
            };
        }
        let entry = match entry {
            Some(e) => {
                let p = if e.is_absolute() { e.to_path_buf() } else { dir.join(e) };
                p.is_file().then_some(p).ok_or_else(|| format!("{}: no such file", e.display()))?
            }
            None => default_entry(dir, &name).ok_or_else(|| {
                    format!(
                        "{}: no bin/server.dart, bin/main.dart or bin/{name}.dart (pass --entry <file>)",
                        dir.display()
                    )
                })?,
        };
        Ok(Project { dir: dir.to_path_buf(), name, entry })
    }

    /// A Dart Frog project: `dart_frog build` writes a plain Dart server to
    /// build/, which is what gets compiled. Its app.toml goes along.
    fn dart_frog(dir: &Path) -> Result<Project, String> {
        println!("Dart Frog project: running dart_frog build");
        step("dart_frog", Command::new(dart_frog_cli()).arg("build").current_dir(dir)).map_err(|e| {
            if e.contains("cannot run") {
                format!("{e} (install it: dart pub global activate dart_frog_cli)")
            } else {
                e
            }
        })?;
        let build = dir.join("build");
        let settings = dir.join("app.toml");
        if settings.is_file() {
            std::fs::copy(&settings, build.join("app.toml")).map_err(|e| format!("{}: {e}", settings.display()))?;
        }
        Project::open(&build, None)
    }

    /// Builds into `.dart_tool/dod/<name>.aot` and returns it.
    pub fn build(&self, sdk: &Sdk) -> Result<Output, String> {
        let out_dir = self.dir.join(".dart_tool").join("dod");
        std::fs::create_dir_all(&out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
        let dill = out_dir.join(format!("{}.dill", self.name));
        let aot = out_dir.join(format!("{}.aot", self.name));
        let entry = self.entry.strip_prefix(&self.dir).unwrap_or(&self.entry);
        println!("building {} ({}) with Dart {}", self.name, entry.display(), sdk.version);

        step("pub get", Command::new(sdk.bin("dart")).arg("pub").arg("get").current_dir(&self.dir))?;
        let packages = package_config(&self.dir)?;
        step(
            "kernel",
            Command::new(sdk.bin("dartaotruntime"))
                .arg(sdk.dir.join("bin/snapshots/gen_kernel_aot.dart.snapshot"))
                .arg("--platform")
                .arg(sdk.dir.join("lib/_internal/vm_platform_product.dill"))
                .args(["--aot", "--tfa", "-Ddart.vm.product=true"])
                .arg("--packages")
                .arg(&packages)
                .arg("-o")
                .arg(&dill)
                .arg(entry)
                .current_dir(&self.dir),
        )?;
        // dartaotruntime loads a Mach-O dylib on macOS (Dart 3.14 refuses an
        // ELF there) and ELF everywhere else.
        let (kind, out) = if cfg!(target_os = "macos") { ("app-aot-macho-dylib", "--macho") } else { ("app-aot-elf", "--elf") };
        step(
            "snapshot",
            Command::new(sdk.dir.join("bin/utils/gen_snapshot"))
                .arg(format!("--snapshot_kind={kind}"))
                .arg(format!("{out}={}", aot.display()))
                .arg(&dill),
        )?;
        let _ = std::fs::remove_file(&dill);
        Ok(Output { aot, built: Built { dart: sdk.version.clone(), target: host_target() } })
    }
}

/// The package's resolved dependencies: its own `.dart_tool`, or in a pub
/// workspace (Serverpod projects are one) the workspace root's.
fn package_config(dir: &Path) -> Result<PathBuf, String> {
    dir.ancestors()
        .map(|d| d.join(".dart_tool/package_config.json"))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("{}: no .dart_tool/package_config.json after `dart pub get`", dir.display()))
}

/// Runs one build step quietly; on failure, shows its output.
fn step(label: &str, cmd: &mut Command) -> Result<(), String> {
    let t0 = Instant::now();
    let out = cmd.output().map_err(|e| format!("{label}: cannot run {:?}: {e}", cmd.get_program()))?;
    if !out.status.success() {
        let mut msg = String::from_utf8_lossy(&out.stdout).into_owned();
        msg.push_str(&String::from_utf8_lossy(&out.stderr));
        return Err(format!("{label} failed ({}):\n{}", out.status, msg.trim_end()));
    }
    println!("  {label:<9} {:.1}s", t0.elapsed().as_secs_f64());
    Ok(())
}

/// The package name in `dir`'s pubspec.yaml, if there is one.
pub fn project_name(dir: &Path) -> Option<String> {
    pubspec_name(&std::fs::read_to_string(dir.join("pubspec.yaml")).ok()?)
}

/// bin/server.dart, bin/main.dart or bin/<name>.dart, the first that exists.
fn default_entry(dir: &Path, name: &str) -> Option<PathBuf> {
    ["bin/server.dart".to_string(), "bin/main.dart".into(), format!("bin/{name}.dart")]
        .iter()
        .map(|c| dir.join(c))
        .find(|p| p.is_file())
}

/// The dart_frog CLI: on PATH, or where `dart pub global activate` puts it.
fn dart_frog_cli() -> PathBuf {
    let on_path = std::env::var_os("PATH")
        .and_then(|p| std::env::split_paths(&p).map(|d| d.join("dart_frog")).find(|p| p.is_file()));
    let pub_cache = std::env::var_os("PUB_CACHE")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".pub-cache")))
        .map(|c| c.join("bin/dart_frog"))
        .filter(|p| p.is_file());
    on_path.or(pub_cache).unwrap_or_else(|| PathBuf::from("dart_frog"))
}

/// A Dart Frog project: routes/ and a dart_frog dependency.
fn is_dart_frog(dir: &Path, pubspec: &str) -> bool {
    dir.join("routes").is_dir() && pubspec.lines().any(|l| l.trim_start().starts_with("dart_frog:"))
}

/// The folders listed under `workspace:` in a pubspec.
fn workspace_members(text: &str) -> Vec<String> {
    let mut lines = text.lines().skip_while(|l| !l.starts_with("workspace:")).skip(1);
    let mut v = Vec::new();
    while let Some(item) = lines.next().and_then(|l| l.trim_start().strip_prefix("- ")) {
        let item = item.split('#').next().unwrap_or_default().trim().trim_matches(|c| c == '"' || c == '\'');
        if !item.is_empty() {
            v.push(item.to_string());
        }
    }
    v
}

/// `name: my_app` from pubspec.yaml (top-level key only).
fn pubspec_name(text: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let v = l.strip_prefix("name:")?;
        let v = v.split('#').next()?.trim().trim_matches(|c| c == '"' || c == '\'');
        (!v.is_empty()).then(|| v.to_string())
    })
}

/// A Dart SDK that can compile AOT snapshots.
pub struct Sdk {
    pub dir: PathBuf,
    pub version: String,
}

impl Sdk {
    fn bin(&self, name: &str) -> PathBuf {
        self.dir.join("bin").join(name)
    }

    /// `DART_SDK`, else the repo's `.cache/dart-sdk` (downloaded by build.sh;
    /// found next to the loaded `.env`, or above this executable when it is
    /// `<repo>/target/release/dod`), else the `dart` on PATH.
    pub fn find(env_dir: Option<&Path>) -> Result<Sdk, String> {
        let mut tried = Vec::new();
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(d) = std::env::var("DART_SDK") {
            let p = PathBuf::from(&d);
            if p.is_relative() {
                candidates.extend(env_dir.map(|e| e.join(&p)));
            }
            candidates.push(p);
        }
        if let Some(e) = env_dir {
            candidates.push(e.join(".cache/dart-sdk"));
        }
        if let Some(repo) = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.parent()?.parent()?.to_path_buf())) {
            candidates.push(repo.join(".cache/dart-sdk"));
        }
        if let Some(dart) = on_path("dart") {
            // <sdk>/bin/dart; a version manager's shim won't resolve to one.
            if let Some(sdk) = std::fs::canonicalize(&dart).ok().and_then(|p| Some(p.parent()?.parent()?.to_path_buf())) {
                candidates.push(sdk);
            }
        }
        candidates.dedup();
        for dir in candidates {
            let ok = dir.join("bin/snapshots/gen_kernel_aot.dart.snapshot").is_file()
                && dir.join("bin/utils/gen_snapshot").is_file();
            match (ok, sdk_version(&dir)) {
                (true, Some(version)) => return Ok(Sdk { dir, version }),
                _ => tried.push(dir.display().to_string()),
            }
        }
        Err(format!(
            "no Dart SDK found (tried: {}). Set DART_SDK=/path/to/dart-sdk in .env, or run ./build.sh to download one",
            if tried.is_empty() { "nothing".into() } else { tried.join(", ") }
        ))
    }
}

fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::{pubspec_name, workspace_members, Project};

    #[test]
    fn reads_the_name() {
        assert_eq!(pubspec_name("name: shelf_hello\ndescription: x\n").as_deref(), Some("shelf_hello"));
        assert_eq!(pubspec_name("# c\nname: 'app' # comment\n").as_deref(), Some("app"));
        assert_eq!(pubspec_name("  name: nested\n"), None);
    }

    #[test]
    fn reads_workspace_members() {
        let text = "name: _\nworkspace:\n  - shop_client\n  - 'shop_server' # the server\n\ndependencies:\n";
        assert_eq!(workspace_members(text), ["shop_client", "shop_server"]);
        assert!(workspace_members("name: x\n").is_empty());
    }

    #[test]
    fn finds_the_server_in_a_workspace() {
        let root = std::env::temp_dir().join(format!("dod-ws-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (path, body) in [
            ("pubspec.yaml", "name: _\nworkspace:\n  - shop_client\n  - shop_server\n"),
            ("shop_client/pubspec.yaml", "name: shop_client\n"),
            ("shop_server/pubspec.yaml", "name: shop_server\n"),
            ("shop_server/bin/main.dart", "void main() {}\n"),
        ] {
            let p = root.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        let p = Project::open(&root, None).unwrap();
        assert_eq!(p.name, "shop_server");
        std::fs::create_dir_all(root.join("shop_client/bin")).unwrap();
        std::fs::write(root.join("shop_client/bin/main.dart"), "void main() {}\n").unwrap();
        let err = Project::open(&root, None).err().unwrap();
        assert!(err.contains("several servers (shop_client, shop_server)"), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
