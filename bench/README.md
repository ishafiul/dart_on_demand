# Benchmarks

`dod-bench` measures the node (the on-demand runtime) with real apps: how fast each framework is behind it, and how many apps one node runs at once.

```sh
cargo build --release --workspace           # the node, dod and dod-bench
./target/release/dod-bench build            # compile the fixtures to bench/build/
./target/release/dod-bench frameworks       # cold start, req/s, latency per framework
./target/release/dod-bench apps             # how many apps run at once
```

Each run starts its own node on port 18080, in a new temporary folder (so it reads no `.env`, bucket or deploy service), and writes `bench/results/<date>-<command>-<commit>/`:

```text
summary.md     tables
results.json   every number, plus the machine and settings
logs/          the node's log, without its successful request lines
```

## Frameworks

| Fixture | What runs |
| --- | --- |
| `rust_http` | A plain `runtime_sdk` handler, no framework ([fixtures/rust_http](fixtures/rust_http)) |
| `relic` | A Relic 2 `RelicApp` router ([fixtures/relic](fixtures/relic)) |
| `shelf` | A `shelf_router` router ([fixtures/shelf](fixtures/shelf)) |
| `serverpod` | Serverpod 4, [examples/serverpod_hello](../examples/serverpod_hello), on its own port (`listen = "port"`) |

All of them get their socket from the SDK's `bindApp`, so rust_http handles the HTTP for all three (Serverpod opens its own TCP port). Workloads:

- `plaintext`: `GET /plaintext` → `Hello, World!`
- `json`: `GET /json` → `{"message":"Hello, World!"}`

Serverpod's API server has no plain routes, so it uses its health check (`GET /`) for `plaintext` and its generated `GET /greeting/hello?name=World` endpoint for `json`.

`frameworks` first times cold starts (`--cold-starts`, each a new app that never ran), then runs each workload against one app (`--connections 64`, `--warmup 3`, `--duration 10`). The node may start extra copies of the busy app, as it does in production. Pass `--max-copies 1` to measure one process.

## How many apps

`apps` deploys N copies of one fixture and keeps every one under load at once: at least one connection per app, each sending its next request when the last one answers. It grows N (`--steps 10,50,100,250,500,750,1000`) and keeps running apps between steps. Each step first wakes its new apps, `--wake-concurrency 32` at a time, then measures. It stops at the first step where:

- an app never answers,
- over `--max-error-rate` (1%) of the new apps fail to wake, or of the requests fail, or
- p99 goes over `--max-p99-ms` (1000).

The idle timeout is 300 s here (`--idle-timeout`). Waking a big step takes a while, and with the node's default of 20 s, apps from earlier steps would stop in the meantime and the next step would measure cold starts.

This counts apps **running** at once. A sleeping app uses no memory or CPU, so a node can hold far more deployed apps than it runs.

## Options shared by both

| Option | Default | |
| --- | --- | --- |
| `--req-log` | `all` | The node's request log, as in production. `errors` or `off` saves CPU. |
| `--max-copies` | node default (half the cores) | Most copies of one busy app |
| `--apps-memory` | node default (75% of RAM) | Memory budget for all apps, e.g. `2GB` to act like a small server |
| `--load-threads` | cores / 4, at least 2 | The load generator's threads |
| `--out` | `bench/results/…` | Where results go |

## Reading the numbers

- The load generator runs on the same machine and competes with the node and the apps for CPU. On a 10-core Mac, the node plus the generator top out around 120,000 req/s, so rust_http and Relic both hit that ceiling. Adding generator threads doesn't help. Against the same app, `oha -c 64` reached about 96,000 req/s, so the generator isn't the bottleneck.
- Memory is RSS. Apps share the Dart runtime's pages, so the apps' total counts those pages once per app and is higher than what they really use. The node's memory budget also uses RSS.
- For numbers to publish, run on Linux, which is what servers run (macOS limits a socket's queue of waiting connections to 128 and each user to 2,666 processes), with the load generator on another machine.
