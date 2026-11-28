# Dart AOT runtime (minimal)

Runs Dart `.aot` snapshots on demand: starts on first request, stops when idle, and logs stats to the console.

## Build and run

```sh
./build.sh          # builds runtime/ and compiles examples/* -> apps/<name>.aot
./run.sh            # listens on localhost:8080 (127.0.0.1 and ::1)
```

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

```sh
dart compile aot-snapshot bin/server.dart -o ../../apps/myapp.aot
```

## Settings (env vars)

| Var | Default |
|---|---|
| `RUNTIME_PORT` | `8080` (on 127.0.0.1 and ::1) |
| `RUNTIME_LISTEN` | one exact address instead, e.g. `0.0.0.0:8080` |
| `RUNTIME_APPS` | `./apps` |
| `RUNTIME_AOT_BIN` | found by `run.sh` next to `dart` |
| `RUNTIME_IDLE_TIMEOUT` | 60 s |
| `RUNTIME_STARTUP_TIMEOUT` | 10 s |
| `RUNTIME_REQUEST_TIMEOUT` | 30 s |
| `RUNTIME_STOP_GRACE` | 5 s (SIGTERM, then SIGKILL) |
| `RUNTIME_STATS_INTERVAL` | 5 s |

## Log format

Every line is `time  event  app  message`. Events: `info`, `start`, `stop`, `req`, `out`/`err` (app stdout/stderr), `crash`, `stats`.

```
07:15:45  start  hello     pid 97158, ready in 66ms
07:15:45  req    hello     200  GET /a  66ms  cpu <1ms  mem 14.2MB (+0.1MB)  (cold start)
07:20:20  req    busy      200  GET /?ms=500&mb=20  507ms  cpu 504ms (99%)  mem 83.8MB (+19.4MB)
07:15:45  req    nope      404  GET /  0.1ms  (no such .aot)
07:15:47  crash  hello     pid 97158 exited unexpectedly (signal: 9 (SIGKILL))
07:15:48  stats  -         2 apps running | total cpu 100.5% (10.1% of 10 cores) mem 38.6MB | runtime cpu 0.0% mem 9.4MB
                              busy      pid 97248   up     2s  cpu  100.5%  mem   15.0MB  reqs 21     serving 1
                              hello     pid 97395   up     1s  cpu    0.0%  mem   14.2MB  reqs 3      idle, stops in 3s  crashes 1
07:15:52  stop   hello     pid 97395, idle 5s, ran 5s, stopped in 3.5ms
```

A `req` line is written when the response body has been fully sent. It shows wall time, the CPU time the app process used during the request (and % of one core), and the app's memory after the request (with the change). When requests to the same app overlap, their CPU and memory can't be separated, so the line is marked `[overlapped other requests]`.

Stats print only while an app is running, plus one line when the last one stops. CPU % is per core (100% = one full core). "total" = the runtime + all app processes. Colors are used in a terminal; set `NO_COLOR=1` to turn them off.
