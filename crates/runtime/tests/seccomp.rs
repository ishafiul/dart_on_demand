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
