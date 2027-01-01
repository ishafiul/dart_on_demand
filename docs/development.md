# Develop locally

Rust comes from [asdf](https://asdf-vm.com): `.tool-versions` pins it (`asdf install` once). Dart doesn't need asdf: `build.sh` downloads the SDK the apps need into `.cache/`.

**Everything at once:** `./dev.sh` runs the deploy service, a node and the console together, with no `.env` needed. Apps are stored in `.data/bucket`. The first time, it builds what's missing and prints a link to create your admin account in the browser.

```sh
./dev.sh            # console on http://localhost:3000, API on :8100, apps on http://<app>.localhost:8080
./target/release/dod login && ./target/release/dod deploy examples/hello
```

Delete `.data` to start over. Settings in `.env` or the shell still win, for example `RUNTIME_BUCKET=s3://apps` with the RustFS container in `compose.yaml`.

**Just the node**, serving the examples straight from `apps/`:

```sh
./build.sh          # builds the node and the dod CLI (target/release/), then each examples/<name> with `dod build`:
                    # apps/<name>.aot, or apps/<name>/ (bin/<name>.aot + lib/) when it has native libraries
./run.sh            # listens on localhost:8080 (127.0.0.1 and ::1), serves apps/
```

Apps serve HTTP with [`rust_http`](https://pub.dev/packages/rust_http), which needs Dart 3.14+.
`build.sh` puts what it needs in `.cache/` (gitignored) the first time:

- **Dart SDK** (`DART_SDK`, default `.cache/dart-sdk`): downloaded if missing. Its
  `dartaotruntime` runs the snapshots, so compiler and runtime always match.
- **rust_http native library** (`RUST_HTTP_LIB`, default `.cache/lib/librust_http.dylib` or `.so`):
  the prebuilt file from the GitHub release named in rust_http's manifest, checked against its SHA-256.
  `run.sh` exports it to the apps. Apps built with `dod build` load their own copy from `lib/`
  instead (see [Native libraries](apps.md#native-libraries)); this one is only the fallback for
  snapshots without one.

Set `DART_SDK` or `RUST_HTTP_LIB` yourself to use your own copies.

## Picking an app

`apps/<name>.aot` (or `apps/<name>/bin/<name>.aot`) is selected by either:

```sh
curl hello.localhost:8080/some/path                 # Host subdomain
curl -H 'x-app: hello' 127.0.0.1:8080/path    # header (takes priority)
```

The header only counts on a node for local use, whose apps are at `*.localhost` (or with `RUNTIME_X_APP=on`): on a server, apps are chosen by address alone.

An unknown name returns 404 with the list of available apps (on a server, without the list). You can drop a new `.aot` into `apps/` while the runtime runs.

Test CPU and memory with the `busy` app: `curl 'busy.localhost:8080/?ms=3000&mb=50'` (burns CPU for 3 s, holds 50 MB).

## Code

The repo root is a Cargo workspace; binaries go to `target/release/`:

- `crates/runtime/`: the node, split into config, telemetry, catalog, launcher, upstream, apps, proxy and node.
- `crates/platform/`: kv stores and durable objects, which apps reach on their platform socket.
- `crates/pgpool/`: the Postgres connection pool.
- `crates/nodelog/`: the node's log lines, shared by the three above.
- `crates/store/`: the bucket format, shared by the node and the CLI: the blob store, the layout (builds, versions, live version) and the app settings format.
- `crates/cli/`: `dod`, the CLI. It depends only on `store`, not on the node.
- `crates/bench/`: `dod-bench`, the benchmarks: per framework and how many apps run at once. See [bench/README.md](../bench/README.md).
- `crates/api/`: the deploy service: axum, SeaORM (SQLite), OpenAPI from utoipa. Each feature (`users`, `tokens`, `teams`, `apps`) has handlers (HTTP), a service (rules and permissions) and a repo (queries). Its tests run the whole router against an in-memory database and a directory bucket.
- `web/`: the landing page and the control panel. It uses TanStack Start, a shadcn/ui design system, and an API client that Orval generates from `crates/api`'s OpenAPI document. See [web/README.md](../web/README.md).

 [crates/runtime/ARCHITECTURE.md](../crates/runtime/ARCHITECTURE.md) shows how a request flows, the rules that keep it correct, and where planned features (load shedding, several instances, deploys, isolation, several nodes) plug in. Run the unit tests with `cargo test --workspace`. The Postgres pool's tests need a database: see the top of `crates/pgpool/tests/pg_pool.rs`.

## CI and releases

Every pull request runs [`ci.yml`](../.github/workflows/ci.yml): clippy (warnings fail it), the Rust tests, the Postgres pool's against a real database, a Linux `dod build` of two examples and of what `dod init` makes, which are then started, and the web apps' type checks.

A tag makes a release ([`release.yml`](../.github/workflows/release.yml)):

```sh
git tag v0.4.0 && git push origin v0.4.0
```

Creating the release on GitHub with a new tag works too: the tag starts the same build, and its files are added to your release when they're ready, a few minutes later. Until then the release has no files, and the installer can't download it.

It builds the server bundle for linux-x64 and linux-arm64 (on Ubuntu 22.04, so it runs on older glibc too) and `dod` for macOS and Linux, then publishes them with `SHA256SUMS` and build attestations. The programs report the tag (`dod --version`). A tag with a `-` (`v0.4.0-rc.1`) is a prerelease, which the installer's default skips: try one with `install.sh --version v0.4.0-rc.1`. Only tags run it. To try a change to the workflow first, use "Run workflow" on its Actions page: it builds the same files from a branch without publishing them.
