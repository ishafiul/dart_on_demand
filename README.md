# Dart AOT runtime (minimal)

Runs Dart `.aot` snapshots on demand: starts on first request, stops when idle, and logs stats to the console.

## Build and run

Rust comes from [asdf](https://asdf-vm.com): `.tool-versions` pins it (`asdf install` once). Dart doesn't need asdf: `build.sh` downloads the SDK the apps need into `.cache/`.

```sh
./build.sh          # builds the node and the dod CLI (target/release/), compiles examples/* -> apps/<name>.aot
./run.sh            # listens on localhost:8080 (127.0.0.1 and ::1), serves apps/
```

Apps serve HTTP with [`rust_http`](https://pub.dev/packages/rust_http), which needs Dart 3.14+.
`build.sh` puts what it needs in `.cache/` (gitignored) the first time:

- **Dart SDK** (`DART_SDK`, default `.cache/dart-sdk`): downloaded if missing. Its
  `dartaotruntime` runs the snapshots, so compiler and runtime always match.
- **rust_http native library** (`RUST_HTTP_LIB`, default `.cache/lib/librust_http.dylib` or `.so`):
  the prebuilt file from the GitHub release named in rust_http's manifest, checked against its SHA-256.
  `run.sh` exports it, and every app the runtime starts inherits it.

Set `DART_SDK` or `RUST_HTTP_LIB` yourself to use your own copies.

## Picking an app

`apps/<name>.aot` is selected by either:

```sh
curl hello.localhost:8080/some/path                 # Host subdomain
curl -H 'x-app: hello' 127.0.0.1:8080/path    # header (takes priority)
```

An unknown name returns 404 with the list of available apps. You can drop a new `.aot` into `apps/` while the runtime runs.

Test CPU and memory with the `busy` app: `curl 'busy.localhost:8080/?ms=3000&mb=50'` (burns CPU for 3 s, holds 50 MB).

## Your own app

```dart
import 'package:runtime_sdk/runtime_sdk.dart';
Future<void> main() => serveApp((req) => Response.ok('hello'));
```

### Shelf

`bindApp()` returns the app's server: a `dart:io` `HttpServer` on the socket the runtime expects, or on `PORT` when run alone. It stops cleanly on SIGTERM. Shelf apps keep their handlers and middleware; only the line that starts the server changes:

```dart
import 'package:runtime_sdk/runtime_sdk.dart' show bindApp;
import 'package:shelf/shelf_io.dart' as shelf_io;

Future<void> main() async {
  final handler = const Pipeline().addMiddleware(myMiddleware()).addHandler(router.call);
  shelf_io.serveRequests(await bindApp(), handler); // was: shelf_io.serve(handler, 'localhost', 8080)
}
```

See `examples/shelf_hello` (`shelf_router`, JSON, POST, streaming). It needs `rust_http` with [ishafiul/dart_orpc#131](https://github.com/ishafiul/dart_orpc/pull/131). Until a release includes the fix, the example pins it with a git `dependency_overrides` (otherwise every Shelf response with a known length hangs). The SDK doesn't depend on Shelf. Any framework that can serve a `Stream<HttpRequest>` works the same way.

Put it in `examples/myapp/` and run `./build.sh`. Plain `dart compile aot-snapshot` refuses
packages with build hooks (rust_http has one), so `build.sh` runs the two steps it would run
(`gen_kernel_aot`, then `gen_snapshot`). The app loads the library from `RUST_HTTP_LIB` instead.

## Deploying with `dod`

Serving `apps/` is for development. To deploy, point the node at a **bucket** and upload builds with `dod`, a separate CLI that only talks to the bucket. Locally the bucket is [RustFS](https://github.com/rustfs/rustfs), an S3-compatible object store, in a container:

```sh
cp .env.example .env                  # once: bucket, S3 endpoint, credentials (set a real secret)
docker compose up -d                  # RustFS: S3 API on 127.0.0.1:9000, console on 127.0.0.1:9001
./run.sh                              # a node serving the bucket (reads .env)

cargo install --path crates/cli       # puts dod on PATH (with asdf, then: asdf reshim rust)

cd examples/shelf_hello && dod deploy # build this Dart project, upload it, make it live
dod deploy examples/hello --name greet
dod deploy --settings prod.toml       # limits/env; default: app.toml in the project
dod deploy apps/hello.aot             # an already built snapshot (name: hello)
dod build                             # build only: .dart_tool/dod/<name>.aot
dod apps                              # live version of each app
dod versions hello                    # every version, * = live
dod rollback hello [VERSION]          # the previous version, or a given one (a prefix is enough)
dod remove hello                      # take it offline; versions stay for rollback
```

`.env` holds this machine's settings and credentials: `RUNTIME_BUCKET=s3://apps`, `S3_ENDPOINT`, `AWS_REGION`, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`. `dod`, the runtime and `docker compose` all read it (compose gives the same key pair to RustFS as its admin login, which is also the console login). Variables set in the shell win. Apps never see any of it: their environment is cleared. The same settings work for Cloudflare R2, MinIO or AWS S3 by changing `S3_ENDPOINT` and the keys. `RUNTIME_BUCKET` can also be a directory (or `file://...`), for tests or offline use.

`dod deploy` in a project folder compiles it the way `build.sh` does (`pub get`, AOT kernel, `gen_snapshot`; about 1–2 s for the examples) into `.dart_tool/dod/<name>.aot`. The app name is `name` in `pubspec.yaml`, the entry point `bin/server.dart` (or `bin/main.dart`, `bin/<name>.dart`, `--entry`). It compiles with `DART_SDK`, else the repo's `.cache/dart-sdk`, else the `dart` on PATH. A snapshot only runs on the Dart version and platform it was built with, so each version records both, and a node refuses one that doesn't match (`built for macos-arm64, this node is linux-x64`) instead of crashing. Builds are reproducible: unchanged code gives the same build, and nothing is uploaded.

What happens:

- A deploy stores the build once by its SHA-256 (`builds/<sha>.aot`), writes the version (build + settings) to `apps/<name>/versions/<v>.json`, then replaces `apps/<name>/current.json`. That last write is the switch. Deploying the same build again uploads nothing.
- The node keeps every app's live version in memory and checks the bucket every `RUNTIME_DEPLOY_POLL` (1 s); requests never touch the bucket. A new app is served within a poll, without a restart.
- When a running app's version changes, the node stops sending it new requests, lets the ones in flight finish, stops it, and starts the new version (in the test below: 3 ms to drain and stop, 22–29 ms to start). Requests that arrive meanwhile wait for the new process instead of failing. A removed app is stopped the same way.
- On a cold start the node downloads the build into `RUNTIME_CACHE` (by hash) and checks its SHA-256; a build changed in the bucket is refused. After that, starts use the local copy. Measured with RustFS: first request 75 ms with the download, 41 ms from the cache.
- If the bucket server is down, running apps keep serving their last known version and the node logs one warning, then one line when it's back. A node can also start before the bucket exists (it's created on the first `dod deploy`).
- `dod deploy` refuses a file that isn't an AOT snapshot, bad app names, and invalid settings (unknown keys, reserved env vars), before uploading anything. `dod versions` shows settings keys but never env values.

Tested on this Mac with the sandbox on, against the RustFS container: deploying a new version while 64 connections kept requesting the app gave 409,125 responses, all 200, at 102k req/s.

Not done yet: app secrets kept apart from versions (`[env]` in settings is stored with each version today), compare-and-swap for two deploys of one app at the same moment, cleaning old builds from the cache, and moving a busy app without a short pause (that needs several instances per app).

## Settings (env vars)

| Var | Default |
|---|---|
| `RUNTIME_PORT` | `8080` (on 127.0.0.1 and ::1) |
| `RUNTIME_LISTEN` | one exact address instead, e.g. `0.0.0.0:8080` |
| `RUNTIME_APPS` | `./apps` (when no bucket is set) |
| `RUNTIME_BUCKET` | none; `s3://<bucket>` (with `S3_ENDPOINT` and `AWS_*` keys), a directory or `file://`: serve apps deployed with `dod` instead of `apps/` |
| `RUNTIME_CACHE` | `./.cache/builds`: local copies of builds from the bucket |
| `RUNTIME_DEPLOY_POLL` | 1 s: how often the bucket is checked for deploys |
| `RUNTIME_AOT_BIN` | `$DART_SDK/bin/dartaotruntime` (set by `run.sh`) |
| `RUNTIME_IDLE_TIMEOUT` | 60 s |
| `RUNTIME_STARTUP_TIMEOUT` | 10 s |
| `RUNTIME_REQUEST_TIMEOUT` | 30 s |
| `RUNTIME_STOP_GRACE` | 5 s (SIGTERM, then SIGKILL) |
| `RUNTIME_STATS_INTERVAL` | 5 s |
| `RUNTIME_REQ_LOG` | `all`; or `errors` (status >= 400 only), `off` |
| `RUNTIME_POOL_MAX_IDLE` | 256 spare kept-alive connections per app process |
| `RUNTIME_SANDBOX` | `auto` (best available); `required` (refuse to start without one); `none` |
| `RUNTIME_MEMORY` | `512MB` per app; `none` |
| `RUNTIME_CPU` | none; e.g. `0.5` cores (Linux cgroups) |
| `RUNTIME_OPEN_FILES` | 4096 |
| `RUNTIME_PROCESSES` | 512 processes + threads (Linux cgroups) |
| `RUNTIME_NETWORK` | `true`: apps may connect out |
| `RUNTIME_SUBPROCESS` | `false`: apps may not run other programs |
| `RUNTIME_CGROUP` | Linux: the cgroup v2 directory to manage; default: the runtime's own |

## Isolation and limits

Each app runs confined. Defaults come from the `RUNTIME_*` settings above, and `apps/<name>.toml` overrides them per app. The file is read at each start, so edits apply on the next cold start:

```toml
memory = "256MB"     # or "none"
cpu = 0.5            # cores
open_files = 1024
processes = 32
network = true       # outbound connections (Postgres, APIs)
subprocess = false   # running other programs

[env]                # the app's own environment
DATABASE_URL = "postgres://..."
```

On every platform:
- **Clean environment.** The app gets only `APP_SOCKET`, `APP_NAME`, `HOME`, `TMPDIR`, `PATH`, `RUST_HTTP_LIB` and its own `[env]`, never the runtime's environment.
- **Private directory.** Its working directory, `HOME` and `TMPDIR` are a fresh private folder, removed when the process stops.
- **Limits** on open files (`RLIMIT_NOFILE`), and no core dumps.
- **Memory limit.** An app over its memory limit is killed and restarts on the next request (`limit` in the log).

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

## Log format

Every line is `time  event  app  message`. Events: `info`, `start`, `stop`, `req`, `out`/`err` (app stdout/stderr), `crash`, `stats`.

```
07:15:45  start  hello     pid 97158, ready in 66ms
07:15:45  req    hello     200  GET /a  66ms  cpu <1ms  mem 14.2MB (+0.1MB)  (cold start)
07:20:20  req    busy      200  GET /?ms=500&mb=20  507ms  cpu 504ms (99%)  mem 83.8MB (+19.4MB)
07:15:45  req    nope      404  GET /  0.1ms  (no such .aot)
07:15:47  crash  hello     pid 97158 exited unexpectedly (signal: 9 (SIGKILL))
07:15:47  req    busy      200  GET /?ms=200  1200ms  cpu/mem n/a (overlapped other requests)
07:15:48  stats  -         2 apps running | 7.3 req/s | total cpu 100.5% (10.1% of 10 cores) mem 38.6MB | runtime cpu 0.0% mem 9.4MB
                              busy      pid 97248   up     2s  cpu  100.5%  mem   15.0MB  reqs 21       (4.2/s)  conns 6    serving 1
                              hello     pid 97395   up     1s  cpu    0.0%  mem   14.2MB  reqs 3        (0.6/s)  conns 1    idle, stops in 3s  crashes 1
07:15:52  stop   hello     pid 97395, idle 5s, ran 5s, stopped in 3.5ms
```

A `req` line is written when the response body has been fully sent. It shows wall time, the CPU time the app process used during the request (and % of one core), and the app's memory after the request (with the change). CPU and memory are measured only for a request that ran alone in its process; when requests overlap they can't be separated, so the line says `cpu/mem n/a (overlapped other requests)` (and skips the measuring, which keeps busy apps fast).

Log lines are written by a background thread in batches. If the output can't keep up (a slow terminal under heavy load), lines are dropped and a `warn` line says how many; use `RUNTIME_REQ_LOG=errors` or `off` then.

Stats print only while an app is running, plus one line when the last one stops. CPU % is per core (100% = one full core). "total" = the runtime + all app processes. `req/s` is since the previous stats line; `conns` is the open connections to that process (in use and spare).

## Code

The repo root is a Cargo workspace with three crates; binaries go to `target/release/`:

- `crates/runtime/`: the node, split into config, telemetry, catalog, launcher, upstream, apps, proxy and node.
- `crates/store/`: the bucket format, shared by the node and the CLI: the blob store, the layout (builds, versions, live version) and the app settings format.
- `crates/cli/`: `dod`, the CLI. It depends only on `store`, not on the node.

 [crates/runtime/ARCHITECTURE.md](crates/runtime/ARCHITECTURE.md) shows how a request flows, the rules that keep it correct, and where planned features (load shedding, several instances, deploys, isolation, several nodes) plug in. Run the unit tests with `cargo test --workspace`.

## Performance

How a request goes through the runtime:

- **No locks on the hot path.** The app's state is one atomic: requests in flight plus a "closed" bit. A request enters with one atomic add; the reaper stops an idle app with a compare-and-swap that fails while any request is in flight. The running process is read lock-free (`arc-swap`). Starting, crash handling and stopping go through a per-app lock.
- **Connections stay open.** Each client connection keeps its last connection to the app and reuses it for its next request, so steady traffic never touches a shared pool. Spare connections go to a per-process pool (dropped after 20 s idle, before the app closes them at 30 s). A connection is reused only after its response was read to the end.
- **Each client connection caches its app**, so the apps map isn't locked per request.
- **Logging is off the request path.** Lines go into a lock-free queue; one thread writes them in batches. If output can't keep up, lines are dropped and counted, not buffered without limit.
- **Request CPU and memory** are measured only for requests that ran alone, with one OS call (`proc_pid_rusage` on macOS, `/proc/<pid>/schedstat` and `statm` on Linux).
- mimalloc, LTO, `TCP_NODELAY`.

`hello`, 256 concurrent connections, 10-core Mac, load generator (`oha`) on the same machine, every request logged:

| | first version | now |
|---|---|---|
| rust_http app | 19,100 req/s, p99 5.7 ms | 142,000 req/s, p99 4.2 ms |
| rust_http app, 64 connections | 19,100 req/s, p99 5.7 ms | 136,700 req/s, p99 0.9 ms |
| dart:io app | 17,500 req/s | 84,300 req/s |
| runtime CPU per request | ~100 µs | ~20 µs |

For comparison, `oha` straight to the rust_http app over TCP (no runtime) does 161,000 req/s, so on this machine the runtime costs about 10%, and the rest of the limit is TCP loopback and the load generator. A dart:io app is faster behind the runtime (84k) than serving TCP itself (72k), because the runtime talks to it over a Unix socket.
