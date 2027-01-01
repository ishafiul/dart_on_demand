# Performance

How a request goes through the runtime:

- **No locks on the hot path.** The app's state is one atomic: requests in flight plus a "closed" bit. A request enters with one atomic add; the reaper stops an idle app with a compare-and-swap that fails while any request is in flight. The running process is read lock-free (`arc-swap`). Starting, crash handling and stopping go through a per-app lock.
- **Connections stay open.** Each client connection keeps its last connection to the app and reuses it for its next request, so steady traffic never touches a shared pool. Spare connections go to a per-process pool (dropped after 20 s idle, before the app closes them at 30 s). A connection is reused only after its response was read to the end.
- **Each client connection caches its app**, so the apps map isn't locked per request.
- **Logging is off the request path.** Lines go into a lock-free queue; one thread writes them in batches. If output can't keep up, lines are dropped and counted, not buffered without limit.
- **Request CPU and memory** are measured only for requests that ran alone, with one OS call (`proc_pid_rusage` on macOS, `/proc/<pid>/stat` and `statm` on Linux), and at most 100 a second per app, so heavy traffic doesn't pay for it: with every request logged, `hello` went from 131,000 to about 137,000 req/s.
- **The node's memory** follows open connections: about 14 MB idle, 35–65 MB with 256 connections to one copy, back to about 21 MB 30 s after the traffic stops (spare connections close after 20 s).
- mimalloc, LTO, `TCP_NODELAY`.

`hello`, 256 concurrent connections, 10-core Mac, load generator (`oha`) on the same machine, every request logged:

| | first version | now |
|---|---|---|
| rust_http app | 19,100 req/s, p99 5.7 ms | 142,000 req/s, p99 4.2 ms |
| rust_http app, 64 connections | 19,100 req/s, p99 5.7 ms | 136,700 req/s, p99 0.9 ms |
| dart:io app | 17,500 req/s | 84,300 req/s |
| runtime CPU per request | ~100 µs | ~20 µs |

For comparison, `oha` straight to the rust_http app over TCP (no runtime) does 161,000 req/s, so on this machine the runtime costs about 10%, and the rest of the limit is TCP loopback and the load generator. A dart:io app is faster behind the runtime (84k) than serving TCP itself (72k), because the runtime talks to it over a Unix socket.

## Requests shared between machines

With [requests shared between machines](install.md#sharing-requests), a request for an app on another machine goes from the main server over a connection that stays open (TLS 1.3). One request at a time, both nodes on one 10-core Mac (`tool/fleet_test`):

| | median | p99 |
|---|---|---|
| straight to the app's node | 0.08 ms | 0.12 ms |
| through the main server's node | 0.11 ms | 0.15 ms |

So the router itself adds about 0.03 ms. Between real machines, add the time one round trip takes between them: under 1 ms in one data centre, tens of ms between countries.

With sharing off, or on a server with one machine, nothing changes: `hello` over 64 connections did about 100,000 req/s (p99 1.0 ms) both before and after the router was added.

## More copies of a busy app

The `busy` example burns 5 ms of CPU per request, so one copy can serve at most about 200 requests a second. `oha -c 32` on a 10-core Mac (`max_copies` 5 by default there):

| | req/s | p99 |
|---|---|---|
| first 1.5 s (one copy, then more start) | 216 | |
| next 15 s (5 copies after about 5 s) | 917 | 80 ms |
| after that (5 copies) | 996 | 40 ms |

At 150 requests a second afterwards, it went back down to 2 copies, one every 10 s, and to none 20 s after the traffic stopped. A durable-object counter took 30,000 increments from 5 copies at once and read exactly 30,000.
