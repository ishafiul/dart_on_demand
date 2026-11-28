# Runtime architecture

The runtime is one **node**: it receives HTTP requests, starts each app's process on demand, proxies requests to it over a Unix socket, and stops it when idle.

## Modules

Each layer depends only on the layers above it.

```
src/
  main.rs            entry point: config, run the node, exit on error
  lib.rs             module overview
  config.rs          RUNTIME_* settings
  telemetry/         used by every layer
    log.rs           console log: lock-free queue, one writer thread
    format.rs        ms / MB / durations / rates for log lines
    procstat.rs      CPU time and RSS of a process (one syscall)
  catalog/           Catalog trait: which apps exist, what to run
    dir.rs           DirCatalog: apps/<name>.aot + optional apps/<name>.toml
    limits.rs        Limits (memory, cpu, files, processes, network, subprocess)
  launcher/          Launcher trait: how a process is started and confined
    mod.rs           DartAot: clean env, private dir, rlimits; picks the sandbox
    macos.rs         sandbox-exec profile
    linux.rs         bubblewrap arguments, finding the app pid inside it
    cgroup.rs        cgroup v2: memory.max, cpu.max, pids.max per process
  upstream.rs        Pool / Conn: kept-alive HTTP/1 connections to one process
  apps/
    gate.rs          Gate: requests in flight + "closed" bit in one atomic
    app.rs           App (spec, instance, gate, counters), Instance (pid, pool)
    registry.rs      Registry: name -> App, filled from the catalog
    supervisor.rs    Supervisor: start, stop, crash handling, idle reaper, shutdown
  proxy/
    mod.rs           bind listeners, accept loop
    resolve.rs       request -> app name (x-app header, Host subdomain)
    handler.rs       per request: resolve, enter, forward, respond
    forward.rs       send on a kept / spare / new connection
    conn.rs          ConnCtx: per client connection (cached app, kept app connection)
    body.rs          AppBody: streams the response, finishes the request when it ends
    reqlog.rs        the `req` log line
  node/
    mod.rs           Node: config + registry + supervisor; run until a signal
    stats.rs         the periodic `stats` lines
```

## A request

1. `proxy::serve` accepts a TCP connection and creates a `ConnCtx` for it.
2. `handler::handle` builds a `ReqLog`, and `resolve::app_name` gets the app name.
3. `ConnCtx::app` returns the app this client connection used last, or looks it up in the `Registry`, which asks the `Catalog` the first time.
4. **Enter**, in `handler::enter`:
   - **Fast path:** `App::try_enter` adds one to the gate and reads the instance through `ArcSwap`. It takes no lock and doesn't touch the file system.
   - **Slow path:** if the gate is closed or the connection failed, `Supervisor::ensure_running` takes the app's lock. It detects a crash, starts the process if needed (concurrent cold requests share one start), then enters.
5. `forward` sends the request on the client connection's kept app connection, else a spare one from the `Pool`, else a new one. If a connection was already closed and the request wasn't sent, the next one is tried. If connecting fails, the handler retries once through the slow path, which catches a process that just died.
6. The response head goes back to the client, and the body streams through `AppBody`. When the body ends, `AppBody::drop`:
   - keeps the app connection for this client connection's next request
   - writes the `req` line (with CPU and memory if the request ran alone)
   - marks the request done (`InFlight`)

## Rules that keep it correct

- **A process is never stopped while a request uses it.** The reaper stops an idle app with `Gate::close_if_idle`, a compare-and-swap from 0 to CLOSED. It fails while anything is in flight. A request that enters after that sees CLOSED and takes the slow path.
- **Process lifecycle changes go through `App::proc`,** an async mutex: start, crash handling, idle stop and shutdown. Requests to a running app never take it.
- **The instance is set whenever the gate is open.** `open()` stores the instance and then opens the gate. `close()` closes the gate and then clears the instance.
- **A connection is reused only after its response was read to the end.** Spare connections are dropped after 20 s, before `rust_http` closes them at 30 s.
- **Logging never blocks a request.** When the queue is full, lines are dropped and counted.
- **An app process starts with nothing it wasn't given.** Its environment is cleared (only `APP_*`, `HOME`, `TMPDIR`, `PATH`, `RUST_HTTP_LIB` and its `[env]`). It joins its cgroup before `exec`, and every start gets a fresh private folder `a<id>/`. Inside bubblewrap, the supervisor tracks the app's own pid, not the wrapper's, for signals and stats.

The gate has unit tests in `apps/gate.rs`, including a concurrent enter-vs-close test. Request parsing has tests in `proxy/resolve.rs`.

## Where planned features go

| Feature | Where | Shape |
|---|---|---|
| **Load shedding** | `apps/gate.rs`, `proxy/handler.rs` | `try_enter` refuses above a per-app in-flight limit, and the handler answers `503` with `Retry-After`. A short wait queue could sit in `enter`. |
| **Several instances per app** | `apps/app.rs`, `apps/supervisor.rs` | `App::instance` becomes a list, each instance with its own `Gate` and `Pool`. The handler picks the instance with the fewest in flight. The supervisor adds an instance when all are busy and removes extras when idle. |
| **Deploy API, versions, rollback** | `catalog.rs` (new impl), `apps/supervisor.rs` | A `Catalog` that stores uploaded builds and returns the current version in `AppSpec` (version, env, limits). On a new version, the supervisor starts it, opens it, and drains the old instance. That's the same as several instances, with one being replaced. |
| **Isolation and limits** | `launcher/` (done) | Clean environment, private folder, rlimits, and a memory watchdog everywhere. Linux adds bubblewrap and cgroup v2; macOS adds `sandbox-exec`. Next: a seccomp filter, a separate user per app, disk quotas, and a microVM `Launcher` for untrusted code. |
| **Several nodes** | `node/`, a separate router | Each node reports the numbers in `node/stats.rs` (in flight, req/s, CPU, memory per app) to a control plane. A router uses the same `resolve` rules and sends traffic to a node that runs the app, or asks one to start it. |
| **Metrics export** | `telemetry/` | Read the same counters (`App::counters`, gates, pools) and expose them, for example at `/metrics`. |
| **Custom domains** | `proxy/resolve.rs` | A host-to-app table checked before the subdomain rule. |
| **Other runtimes** (`dart compile exe`, JIT) | `launcher.rs`, `catalog.rs` | Another `Launcher`, and an `AppSpec` that names the artifact kind. |
