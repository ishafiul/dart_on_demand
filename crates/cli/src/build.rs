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
    /// bin/main.dart or bin/<name>.dart.
    pub fn open(dir: &Path, entry: Option<&Path>) -> Result<Project, String> {
        let pubspec = dir.join("pubspec.yaml");
        let text = std::fs::read_to_string(&pubspec).map_err(|e| {
            format!("{}: {e} (run dod in a Dart project folder, or pass one: dod deploy <folder>)", pubspec.display())
        })?;
        let name = pubspec_name(&text).ok_or_else(|| format!("{}: no `name:`", pubspec.display()))?;
        let entry = match entry {
            Some(e) => {
                let p = if e.is_absolute() { e.to_path_buf() } else { dir.join(e) };
                p.is_file().then_some(p).ok_or_else(|| format!("{}: no such file", e.display()))?
            }
            None => ["bin/server.dart".to_string(), "bin/main.dart".into(), format!("bin/{name}.dart")]
                .iter()
                .map(|c| dir.join(c))
                .find(|p| p.is_file())
                .ok_or_else(|| {
                    format!(
                        "{}: no bin/server.dart, bin/main.dart or bin/{name}.dart (pass --entry <file>)",
                        dir.display()
                    )
                })?,
        };
        Ok(Project { dir: dir.to_path_buf(), name, entry })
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
        step(
            "kernel",
            Command::new(sdk.bin("dartaotruntime"))
                .arg(sdk.dir.join("bin/snapshots/gen_kernel_aot.dart.snapshot"))
                .arg("--platform")
                .arg(sdk.dir.join("lib/_internal/vm_platform_product.dill"))
                .args(["--aot", "--tfa", "-Ddart.vm.product=true"])
                .args(["--packages", ".dart_tool/package_config.json"])
                .arg("-o")
                .arg(&dill)
                .arg(entry)
                .current_dir(&self.dir),
        )?;
        step(
            "snapshot",
            Command::new(sdk.dir.join("bin/utils/gen_snapshot"))
                .arg("--snapshot_kind=app-aot-elf")
                .arg(format!("--elf={}", aot.display()))
                .arg(&dill),
        )?;
        let _ = std::fs::remove_file(&dill);
        Ok(Output { aot, built: Built { dart: sdk.version.clone(), target: host_target() } })
    }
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
    use super::pubspec_name;

    #[test]
    fn reads_the_name() {
        assert_eq!(pubspec_name("name: shelf_hello\ndescription: x\n").as_deref(), Some("shelf_hello"));
        assert_eq!(pubspec_name("# c\nname: 'app' # comment\n").as_deref(), Some("app"));
        assert_eq!(pubspec_name("  name: nested\n"), None);
    }
}
