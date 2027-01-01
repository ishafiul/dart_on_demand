//! The confine step on a real kernel: `runtime __dod-confine -- <program>`
//! runs the program, and the program can't run anything else (Linux only).
#![cfg(target_os = "linux")]

use std::process::{Command, Output};

fn confine(extra: &[&str], script: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_runtime"))
        .arg("__dod-confine")
        .args(extra)
        .args(["--", "/bin/sh", "-c", script])
        .output()
        .expect("run the confine step")
}

fn text(o: &Output) -> String {
    format!("status {:?}\nstdout {}\nstderr {}", o.status.code(), String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

#[test]
fn runs_the_program_but_nothing_after() {
    // Given the confine step without subprocess, when the shell runs another program
    let o = confine(&[], "echo started; /bin/true && echo ran; exit 0");
    // Then the shell itself started, and the program didn't
    let t = text(&o);
    assert!(t.contains("started"), "{t}");
    assert!(!t.contains("ran"), "{t}");
    assert!(t.to_lowercase().contains("permission denied") || t.to_lowercase().contains("not permitted"), "{t}");
}

#[test]
fn subprocess_may_run_programs() {
    // Given the confine step with --subprocess, when the shell runs another program
    let o = confine(&["--subprocess"], "/bin/true && echo ran");
    // Then it runs
    assert!(text(&o).contains("ran"), "{}", text(&o));
}

#[test]
fn no_new_namespaces() {
    // Given a confined shell, when it tries to make a user namespace
    let o = confine(&["--subprocess"], "unshare -U true && echo made");
    // Then it can't
    assert!(!text(&o).contains("made"), "{}", text(&o));
}

#[test]
fn the_runtime_fd_is_out_of_reach() {
    // Given the hard open-files limit outside, capped as the confine step caps it
    let outside = Command::new("/bin/sh").args(["-c", "ulimit -Hn"]).output().unwrap();
    let outside: u64 = String::from_utf8_lossy(&outside.stdout).trim().parse().unwrap_or(u64::MAX).min(65536);
    // When a confined shell reads its own
    let o = confine(&[], "ulimit -Hn");
    // Then it is one lower: the fd the runtime was exec'd from can't be opened again
    let inside: u64 = String::from_utf8_lossy(&o.stdout).trim().parse().unwrap_or_else(|_| panic!("{}", text(&o)));
    assert_eq!(inside, outside - 1, "{}", text(&o));
}

#[test]
fn the_app_gets_only_its_own_variables() {
    for extra in [&[][..], &["--no-filter"]] {
        // Given a variable meant for the app, and one of the confine step's own
        let o = Command::new(env!("CARGO_BIN_EXE_runtime"))
            .args(["__dod-confine", "--subprocess"])
            .args(extra)
            // Not `env`: on some systems it's one program under many names,
            // which can't tell its own when it's run from a file descriptor.
            .args(["--", "/bin/sh", "-c", r"tr '\0' '\n' < /proc/$$/environ"])
            .env_clear()
            .envs([("DOD_APP_ENV_LD_PRELOAD", "/none.so"), ("DOD_APP_ENV_A", "1=2"), ("NODE", "x"), ("PWD", "/")])
            .output()
            .expect("run the confine step");
        // Then the app has the first, under its own name, and not the second
        let out = String::from_utf8_lossy(&o.stdout);
        let mut vars: Vec<&str> = out.lines().collect();
        vars.sort();
        assert_eq!(vars, ["A=1=2", "LD_PRELOAD=/none.so", "PWD=/"], "{}", text(&o));
    }
}

#[tokio::test]
async fn the_sandbox_program_never_sees_the_apps_variables() {
    use runtime::launcher::{DartAot, LaunchCtx, Launcher, Sandbox};

    // Given a stand-in for bubblewrap that prints its own variables
    let dir = std::env::temp_dir().join(format!("launch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bwrap = dir.join("bwrap");
    // Written by another process: a program that another test starts meanwhile
    // would have this file open for writing, and it couldn't run ("Text file busy").
    let write = "printf '#!/bin/sh\\nexec /usr/bin/env\\n' > \"$1\" && chmod 755 \"$1\"";
    assert!(Command::new("sh").args(["-c", write, "sh"]).arg(&bwrap).status().unwrap().success());
    let launcher = DartAot {
        aot_runtime: "/bin/true".into(),
        rust_http_lib: None,
        sandbox: Sandbox::Bubblewrap { bwrap, node: env!("CARGO_BIN_EXE_runtime").into(), seccomp: true, sized: false },
        cgroups: None,
        notes: vec![],
        public_url: std::sync::Arc::new(std::sync::RwLock::new(store::url::AppUrls::parse("http://{app}.localhost").unwrap())),
    };
    // When an app starts with LD_PRELOAD in its settings
    let spec = runtime::catalog::AppSpec {
        name: "shop".into(),
        artifact: "/bin/true".into(),
        root: None,
        limits: Default::default(),
        env: [("LD_PRELOAD".to_string(), "/none.so".to_string())].into(),
        listen: store::settings::Listen::Socket,
        args: vec![],
        main_domain: None,
        version: None,
        idle_timeout: None,
        max_copies: None,
        max_in_flight: None,
        request_timeout: None,
        kv_of: None,
        kv: vec![],
        objects: vec![],
        queues: vec![],
        postgres: vec![],
    };
    let target = runtime::upstream::Target::Unix(dir.join("s.sock"));
    let started = launcher.spawn(&LaunchCtx { spec: &spec, dir: &dir, target: &target, copy: 0, extra: &Default::default() }).unwrap();
    let o = started.child.wait_with_output().await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    // Then every variable of the app is marked, so the loader ignores them
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("DOD_APP_ENV_LD_PRELOAD=/none.so"), "{}", text(&o));
    let own: Vec<&str> = out.lines().filter(|l| !l.starts_with("DOD_APP_ENV_") && !l.starts_with("PWD=") && !l.starts_with("_=")).collect();
    assert!(own.is_empty(), "{own:?}");
}
