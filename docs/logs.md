# Log format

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

## The request log

Besides these lines, the node sends every request to the deploy service, which keeps it for 7 days. The console shows them under an app's **Logs**, to everyone in its team.

What is kept of each request: the time, method, path with its query string, status, how long it took, CPU and memory if measured, the host name, the visitor's address and country, HTTP version, user agent, referrer, sizes, content type, and the node's own note (like `cold start`). Bodies, cookies and other headers aren't. While someone watches an app's live logs, headers are shown too, but not kept; those that hold credentials (`authorization`, `cookie`, names with `token` or `secret`) show only their length.

**Secrets in addresses are hidden:** the value of a query parameter whose name is common for one (`token`, `code`, `key`, `password`, `signature`, `session`, `state` and similar) shows as `[hidden]`, in paths, referrers and redirects. A secret in the path itself (`/reset/8f3a...`) or in a parameter with another name isn't recognized. An app can keep more out in its `app.toml`:

```toml
[log]
hide = ["email", "phone"]   # hide these parameters' values too
query = false               # or leave out query strings altogether
requests = false            # or keep no requests at all
```

With `requests = false`, the app's requests are in no log, on the node either: only totals are counted (requests, statuses, times), without paths. Use it for an app with secrets in its paths. The settings apply from the deploy that has them; what was logged before stays until its 7 days are over.

What an app prints itself isn't changed. Versions from before these settings don't know the `[log]` section: update the deploy service, every node and `dod` before you use it, or the app won't deploy or start.
