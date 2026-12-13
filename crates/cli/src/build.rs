//! Compiles a Dart project into an AOT snapshot plus the native libraries
//! its packages' build hooks make (rust_http, sqlite3, ...).
//!
//! `dart build cli` runs the build and link hooks for the target platform
//! (prebuilt libraries are downloaded, so a Mac can build for Linux) and
//! compiles the program with a map of where each library is: `../lib/<file>`
//! from the program. It writes an executable (the Dart runtime) and `lib/`;
//! the snapshot is inside the executable, or on a Linux machine building for
//! itself, `lib/libdartaot<program>.so`. Nodes run snapshots on their own
//! shared `dartaotruntime`, so the snapshot is taken out (see [`lay_out`])
//! and laid out the same way:
//!
//! ```text
//! .dart_tool/dod/<name>/bin/<name>.aot   the snapshot
//! .dart_tool/dod/<name>/lib/             its native libraries, if any
//! ```
//!
//! A node puts the libraries in `lib/` next to the snapshot's `bin/` too, so
//! each version loads the libraries it was built with.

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
    /// The folder of native libraries next to `bin/`; None if the hooks made
    /// none.
    pub libs: Option<PathBuf>,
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

    /// Builds for `target` (`linux-x64`; [`host_target`] for this machine)
    /// into `.dart_tool/dod/<name>/` (see the module docs) and returns it.
    pub fn build(&self, sdk: &Sdk, target: &str) -> Result<Output, String> {
        let (os, arch) = split_target(target)?;
        let host = host_target();
        if target != host && !(os == "linux" && ["x64", "arm64", "riscv64"].contains(&arch)) {
            return Err(format!(
                "can't build for {target} on this {host} machine: Dart cross-compiles to linux-x64, linux-arm64 and \
                 linux-riscv64 only. Build on a {target} machine, or pass --target"
            ));
        }
        let dod = self.dir.join(".dart_tool").join("dod");
        let out = dod.join(&self.name);
        let cli = dod.join(format!(".cli-{target}"));
        let entry = self.entry.strip_prefix(&self.dir).unwrap_or(&self.entry);
        println!("building {} ({}) with Dart {} for {target}", self.name, entry.display(), sdk.version);

        step("pub get", Command::new(sdk.bin("dart")).arg("pub").arg("get").current_dir(&self.dir))?;
        for d in [&out, &cli] {
            if d.exists() {
                std::fs::remove_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
        }
        // Runs the hooks (downloading prebuilt libraries for the target, or
        // building them), compiles, and runs the link hooks.
        step(
            "compile",
            Command::new(sdk.bin("dart"))
                .args(["build", "cli", "--target-os", os, "--target-arch", arch, "-t"])
                .arg(entry)
                .arg("-o")
                .arg(&cli)
                .current_dir(&self.dir),
        )
        .map_err(|e| {
            if e.contains("hook") {
                format!("{e}\n(a package's build hook failed for {target}: it may need a compiler for that platform. Build on a {target} machine, or use a package with prebuilt libraries)")
            } else {
                e
            }
        })?;
        let (aot, libs) = lay_out(&cli.join("bundle"), &out, &self.name)?;
        let _ = std::fs::remove_dir_all(&cli);
        Ok(Output { aot, built: Built { dart: sdk.version.clone(), target: target.to_string() }, libs })
    }
}

/// Lays out `dart build cli`'s `bundle` in `out`: the snapshot as
/// `bin/<name>.aot`, and the native libraries in `lib/` (None if there are
/// none).
fn lay_out(bundle: &Path, out: &Path, name: &str) -> Result<(PathBuf, Option<PathBuf>), String> {
    let exe = only_file(&bundle.join("bin"))?;
    let bin = out.join("bin");
    std::fs::create_dir_all(&bin).map_err(|e| format!("{}: {e}", bin.display()))?;
    let aot = bin.join(format!("{name}.aot"));
    // A Linux machine building for itself leaves the snapshot beside the
    // libraries, as a library the program loads: `../lib/libdartaot<program>.so`.
    let stem = exe.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    let beside = format!("libdartaot{stem}.so");
    let from_lib = bundle.join("lib").join(&beside);
    if from_lib.is_file() {
        std::fs::copy(&from_lib, &aot).map_err(|e| format!("{}: {e}", from_lib.display()))?;
        store::bucket::check_snapshot(&aot)?;
    } else {
        extract_snapshot(&exe, &aot)?;
    }
    let entries = match std::fs::read_dir(bundle.join("lib")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((aot, None)),
        Err(e) => return Err(format!("{}: {e}", bundle.join("lib").display())),
    };
    let lib = out.join("lib");
    let mut any = false;
    for e in entries {
        let e = e.map_err(|e| format!("{}: {e}", bundle.display()))?;
        if e.file_name().to_str() == Some(beside.as_str()) {
            continue;
        }
        std::fs::create_dir_all(&lib).map_err(|e| format!("{}: {e}", lib.display()))?;
        std::fs::copy(e.path(), lib.join(e.file_name())).map_err(|err| format!("{}: {err}", e.path().display()))?;
        any = true;
    }
    Ok((aot, any.then_some(lib)))
}

/// The one file in `dir` (`dart build cli` writes one executable).
fn only_file(dir: &Path) -> Result<PathBuf, String> {
    let mut files = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file());
    match (files.next(), files.next()) {
        (Some(f), None) => Ok(f),
        _ => Err(format!("{}: expected one program from `dart build cli`", dir.display())),
    }
}

/// `dart build cli`'s executable is the Dart runtime with the app's snapshot
/// inside. Writes that snapshot to `out`:
///
/// - ELF (Linux): appended at the end, followed by its offset (u64) and the
///   magic `0xf6f6dcdc` (u64), little-endian.
/// - Mach-O (macOS): a dylib the `LC_NOTE` named `__dart_app_snap` points at.
pub fn extract_snapshot(exe: &Path, out: &Path) -> Result<(), String> {
    let b = std::fs::read(exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    let snapshot = snapshot_in(&b).ok_or_else(|| {
        format!("{}: no Dart snapshot found in it (unknown layout from this Dart version's `dart build cli`)", exe.display())
    })?;
    std::fs::write(out, snapshot).map_err(|e| format!("{}: {e}", out.display()))?;
    store::bucket::check_snapshot(out)
}

fn snapshot_in(b: &[u8]) -> Option<&[u8]> {
    let u32_at = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let u64_at = |i: usize| Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?));
    if b.starts_with(b"\x7fELF") {
        let end = b.len().checked_sub(16)?;
        if u64_at(end + 8)? != 0xf6f6_dcdc {
            return None;
        }
        let off = usize::try_from(u64_at(end)?).ok()?;
        return b.get(off..end).filter(|s| s.starts_with(b"\x7fELF"));
    }
    if u32_at(0)? == 0xfeed_facf {
        const LC_NOTE: u32 = 0x31;
        let ncmds = u32_at(16)?;
        let mut p = 32usize;
        for _ in 0..ncmds {
            let (cmd, size) = (u32_at(p)?, u32_at(p + 4)? as usize);
            if cmd == LC_NOTE && b.get(p + 8..p + 24)?.split(|&c| c == 0).next()? == b"__dart_app_snap" {
                let off = usize::try_from(u64_at(p + 24)?).ok()?;
                let len = usize::try_from(u64_at(p + 32)?).ok()?;
                return b.get(off..off.checked_add(len)?);
            }
            p = p.checked_add(size.max(8))?;
        }
    }
    None
}

/// Runs one build step quietly; on failure, shows its output.
pub(crate) fn step(label: &str, cmd: &mut Command) -> Result<(), String> {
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
            let ok = dir.join("bin/dart").is_file() && dir.join("bin/utils/gen_snapshot").is_file();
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

/// `linux-x64` -> (`linux`, `x64`).
fn split_target(target: &str) -> Result<(&str, &str), String> {
    target
        .split_once('-')
        .filter(|(os, arch)| !os.is_empty() && !arch.is_empty())
        .ok_or_else(|| format!("{target:?} isn't a platform like linux-x64 or linux-arm64"))
}

fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::{lay_out, pubspec_name, snapshot_in, split_target, workspace_members, Project};

    fn files(root: &std::path::Path, list: &[(&str, &[u8])]) {
        for (path, body) in list {
            let p = root.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
    }

    #[test]
    fn lays_out_a_snapshot_left_beside_the_libraries() {
        // `dart build cli` on Linux for Linux: lib/libdartaot<program>.so.
        let root = std::env::temp_dir().join(format!("dod-layout-native-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        files(&root, &[
            ("bundle/bin/server", b"\x7fELF the runtime, no snapshot inside"),
            ("bundle/lib/libdartaotserver.so", b"\x7fELF the snapshot"),
            ("bundle/lib/libsqlite3.so", b"\x7fELF sqlite"),
        ]);
        let (aot, lib) = lay_out(&root.join("bundle"), &root.join("out"), "shop").unwrap();
        assert_eq!(aot, root.join("out/bin/shop.aot"));
        assert_eq!(std::fs::read(&aot).unwrap(), b"\x7fELF the snapshot");
        let lib = lib.expect("sqlite is a library");
        let names: Vec<_> = std::fs::read_dir(&lib).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["libsqlite3.so"], "the snapshot isn't a library");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn lays_out_a_snapshot_inside_the_program() {
        // Cross builds: the snapshot is appended to the program; no lib/.
        let root = std::env::temp_dir().join(format!("dod-layout-cross-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut exe = b"\x7fELF runtime".to_vec();
        exe.extend_from_slice(b"\x7fELF snap");
        exe.extend_from_slice(&12u64.to_le_bytes());
        exe.extend_from_slice(&0xf6f6_dcdcu64.to_le_bytes());
        files(&root, &[("bundle/bin/server", &exe)]);
        let (aot, lib) = lay_out(&root.join("bundle"), &root.join("out"), "shop").unwrap();
        assert_eq!(std::fs::read(aot).unwrap(), b"\x7fELF snap");
        assert!(lib.is_none() && !root.join("out/lib").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn splits_the_target() {
        assert_eq!(split_target("linux-x64"), Ok(("linux", "x64")));
        assert!(split_target("linux").is_err());
    }

    #[test]
    fn finds_the_snapshot_in_an_elf_program() {
        let runtime = b"\x7fELF the runtime ".to_vec();
        let snapshot = b"\x7fELF the snapshot".to_vec();
        let mut exe = runtime.clone();
        exe.extend_from_slice(&snapshot);
        exe.extend_from_slice(&(runtime.len() as u64).to_le_bytes());
        exe.extend_from_slice(&0xf6f6_dcdcu64.to_le_bytes());
        assert_eq!(snapshot_in(&exe), Some(&snapshot[..]));
        let plain = [runtime.as_slice(), &[0u8; 16]].concat();
        assert_eq!(snapshot_in(&plain), None, "no trailer, no snapshot");
    }

    #[test]
    fn finds_the_snapshot_in_a_macho_program() {
        // Header (32 bytes) with one load command: an LC_NOTE (40 bytes).
        let mut exe = Vec::new();
        for v in [0xfeed_facfu32, 0, 0, 0, 1, 40, 0, 0] {
            exe.extend_from_slice(&v.to_le_bytes());
        }
        let snapshot = b"\xcf\xfa\xed\xfe the snapshot";
        exe.extend_from_slice(&0x31u32.to_le_bytes());
        exe.extend_from_slice(&40u32.to_le_bytes());
        exe.extend_from_slice(b"__dart_app_snap\0");
        exe.extend_from_slice(&80u64.to_le_bytes());
        exe.extend_from_slice(&(snapshot.len() as u64).to_le_bytes());
        exe.resize(80, 0);
        exe.extend_from_slice(snapshot);
        assert_eq!(snapshot_in(&exe), Some(&snapshot[..]));
        exe[40..48].copy_from_slice(b"__other\0");
        assert_eq!(snapshot_in(&exe), None);
    }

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
