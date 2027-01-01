# Runtime architecture

The runtime is one **node**: it receives HTTP requests, starts each app's process on demand, proxies requests to it over a Unix socket, and stops it when idle.

## Crates

The repo root is a Cargo workspace (`Cargo.toml`); the crates are in `crates/`:

```
runtime/             the node (below)
store/               the bucket format, shared by the node and the CLI (no async, no I/O deps)
  blob/mod.rs        BlobStore trait: get, put, put_file, fetch, children, delete
  blob/s3.rs         S3Store: s3://<bucket> (RustFS locally, MinIO, R2, AWS), SigV4 + blocking HTTP
  blob/fs.rs         FsStore: a directory as a bucket (atomic writes by rename), for tests
  bucket.rs          Bucket: deploy, versions, rollback, remove; Manifest; layout below
  settings.rs        Limits, the settings file (AppFile), parse_settings
  lib.rs             valid_name
cli/                 `dod`: deploy and manage apps, through the API or straight to the bucket
  remote.rs          the API client; login.rs keeps the token
api/                 the deploy service: accounts, teams, tokens, uploads, deploys, audit log
  auth/              AuthUser extractor (Bearer token -> user + scopes), tokens, scopes, passwords
  login/             browser login: sign-in, invite and consent pages; OAuth code + PKCE -> token
  users/ tokens/ teams/ apps/ secrets/ nodes/   per feature: handlers.rs (HTTP + OpenAPI), service.rs, repo.rs, model.rs
  secrets/crypto.rs  envelope encryption: master key -> per-app key -> values (AES-256-GCM)
  entity/, db/       SeaORM entities and migrations
  app.rs             the router, /openapi.json, /docs
```

Bucket layout:

```
builds/<sha256>.aot              a build, stored once by its hash
libs/<sha256>.tar                its native libraries, also by hash
apps/<name>/versions/<v>.json    a version: build hash + settings text (v = hash of both)
apps/<name>/current.json         the live version; replacing it is the deploy's switch
```

A manifest's `secrets` field is the app's secrets revision in the deploy service (0: none). The node's revision of an app is `<version>+env<n>`, so an env change restarts the app like a deploy. The node fetches the values (`catalog/secrets.rs`) when it starts the app. They are never in the bucket.

The CLI never talks to a node, and nodes never write to the bucket. Several nodes can serve the same bucket. With the deploy service, it is the only writer that users reach: it holds the bucket's keys, and `dod` holds only a token.

## Modules of the node

The node uses three crates of its own, beside the node itself:

- `crates/platform/`: what apps reach on their platform socket: kv stores and durable objects (with alarms and held WebSockets), owned by one node at a time and kept in the bucket. The node re-exports it as `runtime::platform`. `link/` is the encrypted connection between nodes, over which an app reaches data that another node owns: each node makes its own key, and the deploy service gives every node the list of the others (`node/peers.rs` follows it).
- `crates/pgpool/`: the Postgres pool (`runtime::pg`).
- `crates/nodelog/`: the log lines and number formatting all of them use (`runtime::telemetry::{log, format}`).

Each layer depends only on the layers above it.

```
runtime/src/
  main.rs            entry point: config, run the node, exit on error
  lib.rs             module overview
  config.rs          RUNTIME_* settings
  telemetry/         used by every layer (log and format come from nodelog)
    procstat.rs      CPU time and RSS of a process (one syscall)
  catalog/           Catalog trait: which apps exist, what to run, which version is live
    dir.rs           DirCatalog: apps/<name>.aot or apps/<name>/{bin,lib} + optional apps/<name>.toml (development)
    bucket.rs        BucketCatalog: apps from a bucket; index in memory, builds cached by hash,
                     builds with native libraries run from run/<build>-<libs>/{bin,lib}
  launcher/          Launcher trait: how a process is started and confined
    mod.rs           DartAot: clean env, private dir, rlimits; picks the sandbox
    macos.rs         sandbox-exec profile
    linux.rs         bubblewrap arguments, finding the app pid inside it
    seccomp.rs       the filter, and the confine step that installs it inside bubblewrap
    cgroup.rs        cgroup v2: memory.max, cpu.max, pids.max per process
  upstream.rs        Pool / Conn: kept-alive HTTP/1 connections to one process
  apps/
    gate.rs          Gate: requests in flight + "closed" bit in one atomic
    app.rs           App (copies, each with a gate and instance; counters), Instance (pid, pool)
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
  router/            which node gets a request, when nodes share them
    choose.rs        the rules, without clock or network: loads, what was sent since, pick
    mod.rs           Router: asks every node its load once a second; There: one request sent somewhere
    pass.rs          sends a request to another node, and its answer back (WebSockets too)
    serve.rs         the other side: answers `load`, takes passed requests and reserved places
  node/
    mod.rs           Node: config + registry + supervisor; run until a signal
    stats.rs         the periodic `stats` lines
    cron.rs          tells the platform each app's `[[cron]]` jobs, from its live settings
    objects.rs       delivers durable-object requests and cron runs to copy 0
```

## A request

1. `proxy::serve` accepts a TCP connection and creates a `ConnCtx` for it.
2. `handler::handle` builds a `ReqLog`, and `resolve::app_name` gets the app name.
3. `ConnCtx::app` returns the app this client connection used last, or looks it up in the `Registry`, which asks the `Catalog` the first time.
4. **Enter**, in `handler::enter`:
   - **Fast path:** `App::try_enter` picks the open copy with the fewest requests in flight (the lowest on a tie; with one copy it checks one gate), adds one to its gate and reads its instance through `ArcSwap`. If that copy closed in between, it looks once more before the slow path. It takes no lock and doesn't touch the file system.
   - **Slow path:** if no gate is open or the connection failed, `Supervisor::ensure_running` takes the app's lock. It detects crashes, starts copy 0 if needed (concurrent cold requests share one start), then enters copy 0.
5. `forward` sends the request on the client connection's kept app connection, else a spare one from the `Pool`, else a new one. If a connection was already closed and the request wasn't sent, the next one is tried. If connecting fails, the handler retries once through the slow path, which catches a process that just died.
6. The response head goes back to the client, and the body streams through `AppBody`. When the body ends, `AppBody::drop`:
   - keeps the app connection for this client connection's next request
   - writes the `req` line (with CPU and memory if the request ran alone)
   - marks the request done (`InFlight`)

## Rules that keep it correct

- **A process is never stopped while a request uses it.** The reaper stops an idle app with `Gate::close_if_idle`, a compare-and-swap from 0 to CLOSED. It fails while anything is in flight. A request that enters after that sees CLOSED and takes the slow path.
- **Process lifecycle changes go through `App::proc`,** an async mutex: start, crash handling, idle stop and shutdown. Requests to a running app never take it.
- **Each process has its own gate** (`Instance::gate`), so requests are counted where they run. `App::open` opens the gate and then puts the instance in its copy's slot; a process that is replaced closes after that, so a request that finds it closed looks once more and finds the new one.
- **A connection is reused only after its response was read to the end.** Spare connections are dropped after 20 s, before `rust_http` closes them at 30 s.
- **Logging never blocks a request.** When the queue is full, lines are dropped and counted.
- **Requests never touch the bucket.** `BucketCatalog` answers `exists` and `revision` from memory, refreshed by its own thread every `RUNTIME_DEPLOY_POLL`. Only a cold start reads `current.json` (so it gets a deploy before the next poll) and maybe downloads a build, in `spawn_blocking`.
- **Copies come and go without cutting a request.** Every 500 ms the reaper measures the CPU each app's open copies used (`apps/scale.rs`). Each copy counts up to one core (less with a `cpu` limit), since Dart's garbage collector threads can push a busy copy past one. When they used at least 75% of that for two ticks in a row while serving requests, it starts copies up to `max_copies`: enough for each to be about 60% busy, or half as many again when all are at 95% or more (the real demand is then unknown). When one copy fewer would be at most 60% busy for 10 s, it closes the highest copy's gate, and stops it once its requests (and WebSockets) are done. Idle copies stop from the highest down, so copy 0 stops last.
- **A flood gets 503, not a queue.** `handler::shed` refuses a request when the copy it entered (the least busy) already has `max_in_flight` requests, not counting its open WebSockets (`App::socket`), and answers `503` with `Retry-After: 1`.
- **Rate limits are counted before the app is entered.** `handler::limited` asks the app's `Rate` (`apps/rate.rs`) with the live version's `[rate_limit]`: one number per count (when the allowance is full again), an atomic for the app and a locked map for its visitors, at most 100,000 and swept at most once a second. Without the section it costs a comparison.
- **Copies share the machine.** The reaper adds none past `RUNTIME_EXTRA_COPIES` (all apps together), none while the machine's CPU is 90% in use, and none for an app serving its own WebSockets unless its settings set `max_copies` (`Supervisor::may_grow`).
- **Postgres connections outlive the app.** `pgpool` keeps one pool per app and `[[postgres]]` binding (never shared between apps), and serves it on a Unix socket in each copy's folder (and a loopback port with a per-app password). A session holds one server connection; the relay follows message frames both ways (`proto::Framer`) to know when every query has its ReadyForQuery, and only then resets the connection (`ROLLBACK`, `DISCARD ALL`) for reuse; otherwise it closes it. Hosts are resolved and checked once (`pg::addr`), and TLS checks certificates unless the URL says `sslmode=require` or `disable`.
- **Durable objects run in copy 0 only,** so each object still lives in one process. Object requests enter copy 0 (`App::try_enter_copy(0)`), and `ensure_running` always starts copy 0. Each copy has its own private folder, cgroup and connection pool.
- **A cron job is a reserved cell** (`cron.<id>`, one per job) whose alarm is its next run, so ownership, takeover and fencing are the ones durable objects have. Every node arms each live version's jobs, which changes nothing when the alarm is right (`platform::cron`).
- **A cron run outlives a deploy.** Runs are counted on the `Instance`, not at the gate: they keep a copy from stopping when idle, and in `Supervisor::finishing` they get as long as their job's timeout, where requests get `RUNTIME_REQUEST_TIMEOUT`, or their app's `request_timeout` when that is longer.
- **Sharing costs nothing while it's off.** Requests read one atomic (`Router::on`), which only the main server's node ever sets, from the deploy service's list of nodes.
- **Visitors' rules apply where they come in.** Static files, redirects, rate limits and bandwidth are done by the node that got the request (`handler::before_the_app`); the one that runs the app counts and logs it.
- **A request is never sent twice once an app may have seen it.** A node that can't take one says so before its app gets it (`x-dod-refused`), and then the next is tried. A connection that breaks after the head went out is a 502. Bodies up to 64 KB are kept for another try; for larger ones a place is reserved first (`x-dod-front: place`), and the body goes out once.
- **Loads are a second old, so the router adds its own.** `Node::fill` replaces what the last load counted of this node's requests with what they are now.
- **The time limit is for the app, not the upload.** `handler::in_time` counts from when the request came, or from when the last part of its body went on to the app (`body::Upload` notes that), so a slow upload isn't cut while it moves. One request may upload for an hour at most.
- **Only the node sets `x-dod-*` headers.** `handler::handle` drops them from requests that come in. Between nodes they carry the app's name and the visitor's address, and count only on the encrypted link (`router::serve::front`).
- **A version change makes no request wait.** When the catalog's version differs from the running one, `Supervisor::replace` starts the new version under the app's lock, with as many copies as are open, while the old one still answers. Then it swaps the slots and closes the old gates. The old processes move to `Supervisor::finishing` until their requests and cron runs end. Each process has a folder of its own (`a<id>n<n>/`), so two versions never share one. If the new version doesn't start, the old one stays and it's tried again later (`Procs::failed`). A removed app is drained under the lock instead.
- **An object runs in one process, also during a deploy.** `App::claim` notes which process works on which object; a request for an object another process still works on waits (`node/objects.rs`).
- **Each app is looked after on its own.** `Supervisor::reap` runs one future per app and tick, so an app that takes long to drain, stop or start holds up no other.
- **An app process starts with nothing it wasn't given.** Its environment is cleared (only `APP_*`, `HOME`, `TMPDIR`, `PATH`, `RUST_HTTP_LIB` and its `[env]`). It joins its cgroup before `exec`, and every start gets a fresh private folder `a<id>n<n>/`. Inside bubblewrap, the supervisor tracks the app's own pid, not the wrapper's, for signals and stats.

The gate has unit tests in `apps/gate.rs`, including a concurrent enter-vs-close test, and the copy decisions in `apps/scale.rs`. Request parsing has tests in `proxy/resolve.rs`.

## Where planned features go

| Feature | Where | Shape |
|---|---|---|
| **A wait queue before shedding** | `proxy/handler.rs` | Today a request over `max_in_flight` gets 503 at once. A short queue in `enter` could hold it a few ms for a slot first. |
| **Deploys, versions, rollback** | `store/`, `cli/`, `api/`, `catalog/bucket.rs`, `apps/supervisor.rs` (done: RustFS/S3 and directory stores; the deploy service with accounts, teams, tokens, encrypted app secrets and an audit log) | Next: compare-and-swap on `current.json` for concurrent deploys, and cache cleanup. |
| **Isolation and limits** | `launcher/` (done) | Clean environment, private folder, rlimits, and a memory watchdog everywhere. Linux adds bubblewrap, cgroup v2 and a seccomp filter (`launcher/seccomp.rs`); macOS adds `sandbox-exec`. Next: a separate user per app, disk quotas, and a microVM `Launcher` for untrusted code. |
| **Several nodes** | `node/`, `platform/src/link/`, `router/` | Done: nodes connect to each other, share data, and the main server's node shares requests between them. Next: the same router on every node, with Caddy and the certificates there too, so any of them takes visitors when the main server is down; then DNS that sends visitors to the closest one. |
| **Metrics export** | `telemetry/` | Read the same counters (`App::counters`, gates, pools) and expose them, for example at `/metrics`. |
| **Custom domains** | `proxy/resolve.rs` | A host-to-app table checked before the subdomain rule. |
| **Other runtimes** (`dart compile exe`, JIT) | `launcher.rs`, `catalog.rs` | Another `Launcher`, and an `AppSpec` that names the artifact kind. |
