//! CPU time and memory of one process, cheap enough to read per request:
//! one syscall on macOS, two small /proc reads on Linux (CPU in 10ms steps
//! there), no shared lock.
//! Each returns None if the process is gone (or the OS is unsupported).

#[derive(Clone, Copy, Debug)]
pub struct Usage {
    /// CPU time used so far (user + system), in µs.
    pub cpu_us: u64,
    /// Resident memory in bytes.
    pub rss: u64,
}

#[cfg(target_os = "macos")]
#[allow(deprecated)] // libc's mach_timebase_info points to the mach2 crate; this is the same call
pub fn sample(pid: u32) -> Option<Usage> {
    use std::sync::OnceLock;
    // ri_*_time is in Mach absolute time units (not ns on Apple Silicon).
    static TB: OnceLock<(u64, u64)> = OnceLock::new();
    let (numer, denom) = *TB.get_or_init(|| {
        let mut tb = libc::mach_timebase_info { numer: 0, denom: 0 };
        unsafe { libc::mach_timebase_info(&mut tb) };
        if tb.denom == 0 { (1, 1) } else { (tb.numer as u64, tb.denom as u64) }
    });
    let mut ri: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    let rc = unsafe {
        libc::proc_pid_rusage(pid as i32, libc::RUSAGE_INFO_V2, &mut ri as *mut _ as *mut libc::rusage_info_t)
    };
    if rc != 0 {
        return None;
    }
    let ticks = ri.ri_user_time + ri.ri_system_time;
    let ns = (ticks as u128 * numer as u128 / denom as u128) as u64;
    Some(Usage { cpu_us: ns / 1000, rss: ri.ri_resident_size })
}

#[cfg(target_os = "linux")]
pub fn sample(pid: u32) -> Option<Usage> {
    // stat: utime and stime of all threads, in clock ticks (schedstat would
    // be ns, but only for the main thread; Dart runs app code on others).
    // statm: sizes in pages, the 2nd is resident.
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut f = stat.rsplit_once(')')?.1.split_whitespace();
    let utime: u64 = f.nth(11)?.parse().ok()?;
    let stime: u64 = f.next()?.parse().ok()?;
    let tck = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64;
    let statm = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
    Some(Usage { cpu_us: (utime + stime) * 1_000_000 / tck, rss: pages * page })
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn sample(_pid: u32) -> Option<Usage> {
    None
}
