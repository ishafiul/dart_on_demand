# Isolation and limits

Each app runs confined. Defaults come from the `RUNTIME_*` [settings](settings.md), and `apps/<name>.toml` overrides them per app. The file is read at each start, so edits apply on the next cold start:

```toml
memory = "256MB"     # or "none"
cpu = 0.5            # cores
open_files = 1024
processes = 32
network = true       # outbound connections (Postgres, APIs)
subprocess = false   # running other programs
idle_timeout = 120   # seconds without requests before it stops, 5 to 600
                     # (default RUNTIME_IDLE_TIMEOUT); for apps with a costly warm-up

[env]                # the app's own environment
DATABASE_URL = "postgres://..."

[[kv]]               # a key-value store (see Storing data)
binding = "CACHE"
```

Sections (`[env]`, `[[kv]]`) go after the plain keys: in TOML, a key written after a section header belongs to that section, so `idle_timeout` below `[[kv]]` is read as a field of the store and refused.

On every platform:
- **Clean environment.** The app gets only `APP_SOCKET` (or `PORT`), `DOD_PLATFORM_SOCKET`, `DOD_OBJECT_SOCKET`, `APP_NAME`, `APP_URL`, `APP_HOST`, `APP_PUBLIC_PORT`, `APP_SCHEME`, `HOME`, `TMPDIR`, `PATH`, `RUST_HTTP_LIB` and its own `[env]`, never the runtime's environment.
- **Private directory.** Its working directory, `HOME` and `TMPDIR` are a fresh private folder, removed when the process stops.
- **Limits** on open files (`RLIMIT_NOFILE`), and no core dumps.
- **Memory limit.** An app over its memory limit is killed and restarts on the next request (`limit` in the log).
- **Shared memory budget.** When all apps together go over `RUNTIME_APPS_MEMORY`, or a cold start would take them over it, idle apps stop early, the least recently used first: `stop  hello  pid 79546, idle 3s, stopped early to make room for shop: apps would use 46.6MB of their 35.0MB memory`. An app idle for less than a second, or with requests in flight, is never stopped this way. A start isn't refused when nothing can stop; it is logged as a warning.

The sandbox adds:

| | macOS (`sandbox-exec`) | Linux (bubblewrap + cgroup v2) |
|---|---|---|
| Your files, other apps' files | blocked (can't read home folders or temp dirs) | not mounted; filesystem read-only |
| Other apps' sockets | blocked | not visible |
| Writing | only its own directory | only its own directory and `/tmp` |
| Running programs | blocked unless `subprocess = true` | no programs mounted unless `subprocess = true`; `processes` limit |
| `network = false` | outbound connections blocked | own network namespace |
| Memory | watchdog every 500 ms | kernel limit (`memory.max`, no swap) |
| CPU | not limited | `cpu.max` |

On Linux, the runtime needs bubblewrap (`apt install bubblewrap`) and a cgroup it may manage. Running it under systemd with `Delegate=yes`, or in its own container cgroup, is enough. Without either, the banner says what's missing, and memory falls back to the watchdog.

Not yet: a seccomp filter (on Linux, a program the app writes into its own directory could still run), a separate user per app, and disk and bandwidth quotas. `examples/probe` is a test app that tries each blocked action.
