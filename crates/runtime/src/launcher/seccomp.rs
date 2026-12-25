//! A seccomp filter for apps (Linux), applied inside the sandbox.
//!
//! bubblewrap starts the node's own binary in a hidden mode
//! ([`CONFINE_ARG`]), which installs the filter and then execs the Dart
//! runtime. The filter can't tell that exec apart from one the app asks for
//! later by its path, so the runtime is exec'd from a file descriptor
//! instead: [`confine_main`] opens it at fd `N`, lowers the app's open-files
//! limit to `N`, and the filter allows `execveat` only on fd `N` with an
//! empty path. The kernel never hands out an fd at or above the limit, and
//! raising the hard limit needs CAP_SYS_RESOURCE in the first user namespace,
//! which an app never has: after the runtime starts (and fd `N`, opened
//! close-on-exec, is gone) nothing can exec again.
//!
//! What the filter refuses (EPERM):
//! - `execve`/`execveat` (other than that first one), unless `subprocess = true`;
//! - new namespaces (`unshare`, `setns`, `clone` with `CLONE_NEW*`), mounts and
//!   `chroot`: in a user namespace of its own, an app would be root there;
//! - kernel interfaces with a history of exploits that a server doesn't use:
//!   `bpf`, `io_uring_*`, `userfaultfd`, `perf_event_open`, keyrings, `ptrace`,
//!   file handles, modules, kexec, swap, reboot, clock and host name changes.
//!
//! `clone3` gets ENOSYS, so the C library falls back to `clone`, whose flags
//! the filter can read (`clone3` passes them in memory, which it can't).
//! A call from another architecture's ABI (x32 on x86_64) kills the process.

use std::ffi::{CString, OsString};
use std::os::unix::ffi::OsStrExt;

use super::APP_ENV;

/// The node runs as the confine step when this is its first argument.
pub const CONFINE_ARG: &str = "__dod-confine";
/// Passed after [`CONFINE_ARG`] to allow running other programs.
pub const SUBPROCESS_ARG: &str = "--subprocess";
/// Passed after [`CONFINE_ARG`] to install no filter (`RUNTIME_SECCOMP=false`).
pub const NO_FILTER_ARG: &str = "--no-filter";

/// The open-files limit an app gets when none is set (and the most
/// [`confine_main`] uses: the kernel sizes an fd table for the highest fd).
const MAX_FD: u64 = 65536;

const SECCOMP_RET_KILL_PROCESS: u32 = 0x8000_0000;
const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;
const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;

#[cfg(target_arch = "x86_64")]
const AUDIT_ARCH: u32 = 0xc000_003e; // AUDIT_ARCH_X86_64
#[cfg(target_arch = "aarch64")]
const AUDIT_ARCH: u32 = 0xc000_00b7; // AUDIT_ARCH_AARCH64

/// x32 syscalls on x86_64 carry this bit.
#[cfg(target_arch = "x86_64")]
const X32_SYSCALL_BIT: u32 = 0x4000_0000;

/// `clone` flags that make a new namespace.
const CLONE_NEW: u32 = (libc::CLONE_NEWNS
    | libc::CLONE_NEWCGROUP
    | libc::CLONE_NEWUTS
    | libc::CLONE_NEWIPC
    | libc::CLONE_NEWUSER
    | libc::CLONE_NEWPID
    | libc::CLONE_NEWNET) as u32;

/// Refused outright.
const DENIED: &[libc::c_long] = &[
    // Namespaces, mounts, changing root.
    libc::SYS_unshare,
    libc::SYS_setns,
    libc::SYS_mount,
    libc::SYS_umount2,
    libc::SYS_pivot_root,
    libc::SYS_chroot,
    libc::SYS_open_tree,
    libc::SYS_move_mount,
    libc::SYS_fsopen,
    libc::SYS_fsconfig,
    libc::SYS_fsmount,
    libc::SYS_fspick,
    libc::SYS_mount_setattr,
    // Kernel attack surface.
    libc::SYS_bpf,
    libc::SYS_io_uring_setup,
    libc::SYS_io_uring_enter,
    libc::SYS_io_uring_register,
    libc::SYS_userfaultfd,
    libc::SYS_perf_event_open,
    libc::SYS_add_key,
    libc::SYS_request_key,
    libc::SYS_keyctl,
    libc::SYS_ptrace,
    libc::SYS_open_by_handle_at,
    libc::SYS_name_to_handle_at,
    libc::SYS_fanotify_init,
    // The machine's own business.
    libc::SYS_init_module,
    libc::SYS_finit_module,
    libc::SYS_delete_module,
    libc::SYS_kexec_load,
    libc::SYS_kexec_file_load,
    libc::SYS_reboot,
    libc::SYS_swapon,
    libc::SYS_swapoff,
    libc::SYS_acct,
    libc::SYS_quotactl,
    libc::SYS_syslog,
    libc::SYS_vhangup,
    libc::SYS_settimeofday,
    libc::SYS_clock_settime,
    libc::SYS_clock_adjtime,
    libc::SYS_adjtimex,
    libc::SYS_sethostname,
    libc::SYS_setdomainname,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_iopl,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_ioperm,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_modify_ldt,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_uselib,
];

// Offsets into `struct seccomp_data` (little-endian on both architectures).
const OFF_NR: u32 = 0;
const OFF_ARCH: u32 = 4;
const fn off_arg_lo(i: u32) -> u32 {
    16 + 8 * i
}
const fn off_arg_hi(i: u32) -> u32 {
    16 + 8 * i + 4
}

const LD_ABS: u16 = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
const JEQ: u16 = (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16;
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
const JGE: u16 = (libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K) as u16;
const JSET: u16 = (libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K) as u16;
const RET: u16 = (libc::BPF_RET | libc::BPF_K) as u16;

fn op(code: u16, k: u32, jt: u8, jf: u8) -> libc::sock_filter {
    libc::sock_filter { code, jt, jf, k }
}
fn ld(off: u32) -> libc::sock_filter {
    op(LD_ABS, off, 0, 0)
}
fn ret(k: u32) -> libc::sock_filter {
    op(RET, k, 0, 0)
}
fn errno(e: i32) -> u32 {
    SECCOMP_RET_ERRNO | (e as u32 & 0xffff)
}

/// The filter's program. `exec_fd` is the one fd `execveat` may run.
pub fn program(subprocess: bool, exec_fd: u32) -> Vec<libc::sock_filter> {
    let eperm = errno(libc::EPERM);
    let mut p = vec![
        ld(OFF_ARCH),
        op(JEQ, AUDIT_ARCH, 1, 0),
        ret(SECCOMP_RET_KILL_PROCESS),
        ld(OFF_NR),
    ];
    #[cfg(target_arch = "x86_64")]
    p.extend([op(JGE, X32_SYSCALL_BIT, 0, 1), ret(SECCOMP_RET_KILL_PROCESS)]);
    // Each check is "not this one: skip the return".
    for &nr in DENIED {
        p.extend([op(JEQ, nr as u32, 0, 1), ret(eperm)]);
    }
    p.extend([op(JEQ, libc::SYS_clone3 as u32, 0, 1), ret(errno(libc::ENOSYS))]);
    // clone: refused with a namespace flag (the flags are argument 0 on both
    // architectures).
    p.extend([
        op(JEQ, libc::SYS_clone as u32, 0, 4),
        ld(off_arg_lo(0)),
        op(JSET, CLONE_NEW, 0, 1),
        ret(eperm),
        ret(SECCOMP_RET_ALLOW),
    ]);
    if !subprocess {
        p.extend([op(JEQ, libc::SYS_execve as u32, 0, 1), ret(eperm)]);
        // execveat(exec_fd, "", argv, envp, AT_EMPTY_PATH) only.
        p.extend([
            op(JEQ, libc::SYS_execveat as u32, 0, 8),
            ld(off_arg_lo(0)),
            op(JEQ, exec_fd, 0, 5),
            ld(off_arg_hi(0)),
            op(JEQ, 0, 0, 3),
            ld(off_arg_lo(4)),
            op(JEQ, libc::AT_EMPTY_PATH as u32, 0, 1),
            ret(SECCOMP_RET_ALLOW),
            ret(eperm),
        ]);
    }
    p.push(ret(SECCOMP_RET_ALLOW));
    p
}

/// The confine step: `<node> __dod-confine [--no-filter] [--subprocess] -- <program> <args...>`.
/// Installs the filter and execs `program` with the app's variables (those
/// that start with [`APP_ENV`], without it); never returns.
pub fn confine_main(args: Vec<OsString>) -> ! {
    match confine(args) {
        Ok(never) => match never {},
        Err(e) => {
            eprintln!("dod sandbox: {e}");
            std::process::exit(126);
        }
    }
}

enum Never {}

fn confine(args: Vec<OsString>) -> Result<Never, String> {
    let mut it = args.into_iter();
    let (mut subprocess, mut filter) = (false, true);
    loop {
        match it.next() {
            Some(a) if a == SUBPROCESS_ARG => subprocess = true,
            Some(a) if a == NO_FILTER_ARG => filter = false,
            Some(a) if a == "--" => break,
            a => return Err(format!("unexpected argument {a:?}")),
        }
    }
    let argv: Vec<CString> = it
        .map(|a| CString::new(a.as_bytes()).map_err(|_| "an argument holds a NUL byte".to_string()))
        .collect::<Result<_, _>>()?;
    let Some(path) = argv.first() else { return Err("no program to run".into()) };
    let vars: Vec<CString> = std::env::vars_os()
        .filter_map(|(k, v)| {
            // PWD is bubblewrap's, for the directory it starts the app in.
            let name = if k == "PWD" { k.as_bytes() } else { k.as_bytes().strip_prefix(APP_ENV.as_bytes())? };
            CString::new([name, b"=", v.as_bytes()].concat()).ok()
        })
        .collect();
    let pointers = |v: &[CString]| -> Vec<*const libc::c_char> { v.iter().map(|a| a.as_ptr()).chain([std::ptr::null()]).collect() };
    let (args, env) = (pointers(&argv), pointers(&vars));
    let os = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());

    // SAFETY: plain system calls on values that outlive them; this process is
    // single-threaded (no runtime started yet) and execs or exits below.
    unsafe {
        if !filter {
            libc::execve(path.as_ptr(), args.as_ptr(), env.as_ptr());
            return Err(os(&format!("exec {path:?}")));
        }
        let fd = libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC);
        if fd < 0 {
            return Err(os(&format!("open {path:?}")));
        }
        // Put it at the highest fd the limit allows, then make that the
        // limit, so no fd the app opens later can be it.
        let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) != 0 {
            return Err(os("getrlimit"));
        }
        let high = lim.rlim_max.min(MAX_FD);
        if high < 64 {
            return Err(format!("open_files is {high}; apps need at least 64"));
        }
        let exec_fd = (high - 1) as libc::c_int;
        if libc::dup3(fd, exec_fd, libc::O_CLOEXEC) < 0 {
            return Err(os("dup3"));
        }
        libc::close(fd);
        let n = exec_fd as libc::rlim_t;
        let lim = libc::rlimit { rlim_cur: lim.rlim_cur.min(n), rlim_max: n };
        if libc::setrlimit(libc::RLIMIT_NOFILE, &lim) != 0 {
            return Err(os("setrlimit"));
        }

        let filter = program(subprocess, exec_fd as u32);
        let prog = libc::sock_fprog { len: filter.len() as u16, filter: filter.as_ptr() as *mut _ };
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            return Err(os("no_new_privs"));
        }
        if libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &prog as *const libc::sock_fprog) != 0 {
            return Err(os("seccomp"));
        }

        libc::syscall(libc::SYS_execveat, exec_fd, c"".as_ptr(), args.as_ptr(), env.as_ptr(), libc::AT_EMPTY_PATH);
        Err(os(&format!("exec {path:?}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the program as the kernel would on one call, for the checks
    /// below (only the opcodes `program` uses).
    fn run(p: &[libc::sock_filter], nr: i64, args: [u64; 6]) -> u32 {
        let mut data = [0u8; 64];
        data[0..4].copy_from_slice(&(nr as u32).to_le_bytes());
        data[4..8].copy_from_slice(&AUDIT_ARCH.to_le_bytes());
        for (i, a) in args.iter().enumerate() {
            data[16 + 8 * i..24 + 8 * i].copy_from_slice(&a.to_le_bytes());
        }
        let (mut pc, mut acc) = (0usize, 0u32);
        loop {
            let i = p[pc];
            match i.code {
                LD_ABS => acc = u32::from_le_bytes(data[i.k as usize..i.k as usize + 4].try_into().unwrap()),
                RET => return i.k,
                JEQ | JGE | JSET => {
                    let hit = match i.code {
                        JEQ => acc == i.k,
                        JGE => acc >= i.k,
                        _ => acc & i.k != 0,
                    };
                    pc += if hit { i.jt } else { i.jf } as usize;
                }
                c => panic!("opcode {c:#x}"),
            }
            pc += 1;
        }
    }

    const FD: u32 = 4095;
    const EPERM: u32 = SECCOMP_RET_ERRNO | libc::EPERM as u32;

    #[test]
    fn exec_only_from_the_runtime_fd() {
        let p = program(false, FD);
        let empty = libc::AT_EMPTY_PATH as u64;
        assert_eq!(run(&p, libc::SYS_execveat, [FD as u64, 0, 0, 0, empty, 0]), SECCOMP_RET_ALLOW);
        assert_eq!(run(&p, libc::SYS_execveat, [3, 0, 0, 0, empty, 0]), EPERM);
        assert_eq!(run(&p, libc::SYS_execveat, [FD as u64 | 1 << 32, 0, 0, 0, empty, 0]), EPERM);
        assert_eq!(run(&p, libc::SYS_execveat, [FD as u64, 0, 0, 0, 0, 0]), EPERM);
        assert_eq!(run(&p, libc::SYS_execve, [0; 6]), EPERM);
        let sub = program(true, FD);
        assert_eq!(run(&sub, libc::SYS_execve, [0; 6]), SECCOMP_RET_ALLOW);
        assert_eq!(run(&sub, libc::SYS_execveat, [3, 0, 0, 0, 0, 0]), SECCOMP_RET_ALLOW);
    }

    #[test]
    fn threads_yes_namespaces_no() {
        let p = program(false, FD);
        let thread = (libc::CLONE_VM | libc::CLONE_FS | libc::CLONE_FILES | libc::CLONE_SIGHAND | libc::CLONE_THREAD) as u64;
        assert_eq!(run(&p, libc::SYS_clone, [thread, 0, 0, 0, 0, 0]), SECCOMP_RET_ALLOW);
        assert_eq!(run(&p, libc::SYS_clone, [libc::SIGCHLD as u64, 0, 0, 0, 0, 0]), SECCOMP_RET_ALLOW);
        assert_eq!(run(&p, libc::SYS_clone, [libc::CLONE_NEWUSER as u64, 0, 0, 0, 0, 0]), EPERM);
        assert_eq!(run(&p, libc::SYS_clone3, [0; 6]), SECCOMP_RET_ERRNO | libc::ENOSYS as u32);
        assert_eq!(run(&p, libc::SYS_unshare, [0; 6]), EPERM);
    }

    #[test]
    fn ordinary_calls_pass() {
        let p = program(false, FD);
        for nr in [libc::SYS_read, libc::SYS_write, libc::SYS_mmap, libc::SYS_openat, libc::SYS_futex, libc::SYS_socket] {
            assert_eq!(run(&p, nr, [0; 6]), SECCOMP_RET_ALLOW, "syscall {nr}");
        }
        for nr in [libc::SYS_bpf, libc::SYS_io_uring_setup, libc::SYS_mount, libc::SYS_ptrace, libc::SYS_keyctl] {
            assert_eq!(run(&p, nr, [0; 6]), EPERM, "syscall {nr}");
        }
    }
}
