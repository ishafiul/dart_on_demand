//! Console log. One format for every line:   HH:MM:SS  event  app     message
//!
//! Lines go through a lock-free queue to one writer thread, which writes them
//! in batches, so request handlers never wait for stdout or for each other.
//! When the queue is full (output slower than the log rate), lines are dropped
//! and counted, so a slow terminal can't grow memory without bound.
//! Colors only when stdout is a terminal (set NO_COLOR to disable).

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    Info,
    Start,
    Stop,
    Req,
    /// App stdout.
    Out,
    /// App stderr.
    Err,
    Crash,
    Stats,
    Warn,
    /// An app went over a limit.
    Limit,
}

impl Event {
    fn label(self) -> &'static str {
        match self {
            Event::Info => "info",
            Event::Start => "start",
            Event::Stop => "stop",
            Event::Req => "req",
            Event::Out => "out",
            Event::Err => "err",
            Event::Crash => "crash",
            Event::Stats => "stats",
            Event::Warn => "warn",
            Event::Limit => "limit",
        }
    }
    fn color(self) -> &'static str {
        match self {
            Event::Start => "32",                           // green
            Event::Stop => "33",                            // yellow
            Event::Crash | Event::Err | Event::Warn | Event::Limit => "31", // red
            Event::Stats => "36",                           // cyan
            Event::Out => "2",                              // dim
            Event::Info | Event::Req => "1",                // bold
        }
    }
}

pub fn color_on() -> bool {
    use std::io::IsTerminal;
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none())
}

pub fn paint(code: &str, s: &str) -> String {
    if color_on() {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

fn now_hms() -> String {
    // localtime_r is not free; the text only changes once a second.
    thread_local! { static LAST: std::cell::RefCell<(i64, String)> = const { std::cell::RefCell::new((-1, String::new())) }; }
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    LAST.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != t as i64 {
            let mut tm: libc::tm = unsafe { std::mem::zeroed() };
            unsafe { libc::localtime_r(&t, &mut tm) };
            *c = (t as i64, format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec));
        }
        c.1.clone()
    })
}

type Tap = fn(Event, &str, &str);
static TAP: OnceLock<Tap> = OnceLock::new();

/// `f` gets every line too: its event, the app (`-`: none) and the message.
/// Only the first call counts. It must be quick, and not log.
pub fn set_tap(f: Tap) {
    let _ = TAP.set(f);
}

/// Logs one line.
pub fn log(event: Event, app: &str, msg: impl AsRef<str>) {
    use std::fmt::Write;
    let (label, code, msg) = (event.label(), event.color(), msg.as_ref());
    if let Some(f) = TAP.get() {
        f(event, app, msg);
    }
    let mut line = String::with_capacity(56 + msg.len());
    let t = now_hms();
    if color_on() {
        let _ = write!(line, "\x1b[2m{t}\x1b[0m  \x1b[{code}m{label:<5}\x1b[0m  \x1b[1m{app:<8}\x1b[0m  {msg}");
    } else {
        let _ = write!(line, "{t}  {label:<5}  {app:<8}  {msg}");
    }
    emit(line);
}

/// Continuation line under a log entry (aligned with the message column).
pub fn cont(msg: impl AsRef<str>) {
    emit(format!("{:30}{}", "", msg.as_ref()));
}

/// An empty line.
pub fn blank() {
    emit(String::new());
}

/// Most bytes of lines waiting to be written; more are dropped and counted.
const MAX_BYTES: usize = 32 << 20;

struct Queue {
    q: crossbeam_queue::ArrayQueue<String>,
    /// Bytes of the lines in `q`.
    bytes: AtomicUsize,
    dropped: AtomicU64,
    /// Writer loop iterations; each one ends with everything it took flushed.
    cycles: AtomicU64,
    /// The writer is in a long sleep and must be woken for new lines.
    sleeping: AtomicBool,
    writer: OnceLock<std::thread::Thread>,
}

fn queue() -> &'static Queue {
    static Q: OnceLock<&'static Queue> = OnceLock::new();
    Q.get_or_init(|| {
        let q: &'static Queue = Box::leak(Box::new(Queue {
            q: crossbeam_queue::ArrayQueue::new(64 * 1024),
            bytes: AtomicUsize::new(0),
            dropped: AtomicU64::new(0),
            cycles: AtomicU64::new(0),
            sleeping: AtomicBool::new(false),
            writer: OnceLock::new(),
        }));
        let t = std::thread::Builder::new()
            .name("log-writer".into())
            .spawn(move || writer(q))
            .expect("spawn log writer");
        let _ = q.writer.set(t.thread().clone());
        q
    })
}

fn writer(q: &'static Queue) {
    use std::io::Write;
    // Stdout itself, not its lock: each flush locks it briefly, so anything
    // else printing (a panic message, the test harness) never waits forever.
    let mut w = std::io::BufWriter::with_capacity(64 * 1024, std::io::stdout());
    let mut empty_rounds = 0u32;
    loop {
        let mut n = 0;
        while let Some(line) = q.q.pop() {
            q.bytes.fetch_sub(line.len(), Ordering::Relaxed);
            let _ = w.write_all(line.as_bytes());
            let _ = w.write_all(b"\n");
            n += 1;
        }
        let dropped = q.dropped.swap(0, Ordering::Relaxed);
        if dropped > 0 {
            let _ = writeln!(
                w,
                "{}  {}  {:<8}  {dropped} log lines dropped: output too slow (try RUNTIME_REQ_LOG=errors)",
                now_hms(),
                paint(Event::Warn.color(), "warn "),
                "-"
            );
        }
        if n > 0 || dropped > 0 {
            let _ = w.flush();
            empty_rounds = 0;
        } else {
            empty_rounds += 1;
        }
        q.cycles.fetch_add(1, Ordering::SeqCst);
        if n > 0 {
            continue;
        }
        if empty_rounds < 50 {
            // Busy period: poll every 2ms instead of being woken per line.
            std::thread::park_timeout(Duration::from_millis(2));
        } else {
            // Quiet: sleep until a line arrives (emit wakes us).
            q.sleeping.store(true, Ordering::SeqCst);
            if q.q.is_empty() {
                std::thread::park_timeout(Duration::from_millis(500));
            }
            q.sleeping.store(false, Ordering::SeqCst);
        }
    }
}

fn emit(line: String) {
    let q = queue();
    let len = line.len();
    let full = q.bytes.fetch_add(len, Ordering::Relaxed) + len > MAX_BYTES;
    if full || q.q.push(line).is_err() {
        q.bytes.fetch_sub(len, Ordering::Relaxed);
        q.dropped.fetch_add(1, Ordering::Relaxed);
    }
    if q.sleeping.load(Ordering::Relaxed) && q.sleeping.swap(false, Ordering::SeqCst) {
        if let Some(t) = q.writer.get() {
            t.unpark();
        }
    }
}

/// Waits (up to 2s) until every line logged so far is written.
pub fn flush() {
    let q = queue();
    let deadline = Instant::now() + Duration::from_secs(2);
    let wake = || {
        if let Some(t) = q.writer.get() {
            t.unpark();
        }
    };
    wake();
    while !q.q.is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    // The writer may still hold lines it took; wait for its loop to end once more.
    let c = q.cycles.load(Ordering::SeqCst);
    while q.cycles.load(Ordering::SeqCst) <= c + 1 && Instant::now() < deadline {
        wake();
        std::thread::sleep(Duration::from_millis(1));
    }
}
