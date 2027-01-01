# Isolation and limits

Each app runs confined. Defaults come from the `RUNTIME_*` [settings](settings.md), and `apps/<name>.toml` overrides them per app. The file is read at each start, so edits apply on the next cold start:

```toml
memory = "256MB"     # or "none"
cpu = 0.5            # cores
open_files = 1024
processes = 32
disk = "200MB"       # files it keeps while it runs (default RUNTIME_DISK, 1 GB)
bandwidth = "10MB"   # most it sends to visitors a second (default: no limit)
network = true       # outbound connections (Postgres, APIs)
subprocess = false   # running other programs
idle_timeout = 120   # seconds without requests before it stops, 5 to 600
                     # (default RUNTIME_IDLE_TIMEOUT); for apps with a costly warm-up
max_copies = 4       # copies it may run when one isn't enough, 1 to 16
                     # (default RUNTIME_MAX_COPIES, half the cores); 1: never more
max_nodes = 2        # machines it may run on at once, 1 to 64 (default 1)
max_in_flight = 500  # requests one copy works on at once; more get 503
                     # (default RUNTIME_MAX_IN_FLIGHT, 1000)
request_timeout = 120 # seconds until an answer has to start, 1 to 3600
                     # (default RUNTIME_REQUEST_TIMEOUT, 30)

[env]                # the app's own environment
DATABASE_URL = "postgres://..."

[rate_limit]         # requests a minute; more get 429 (see Rate limits)
visitor = 300

[[kv]]               # a key-value store (see Storing data)
binding = "CACHE"
```

Sections (`[env]`, `[[kv]]`) go after the plain keys: in TOML, a key written after a section header belongs to that section, so `idle_timeout` below `[[kv]]` is read as a field of the store and refused.

On every platform:
- **Clean environment.** The app gets only `APP_SOCKET` (or `PORT`), `DOD_PLATFORM_SOCKET`, `DOD_OBJECT_SOCKET`, `APP_NAME`, `APP_URL`, `APP_HOST`, `APP_PUBLIC_PORT`, `APP_SCHEME`, `APP_COPY`, `HOME`, `TMPDIR`, `PATH`, `RUST_HTTP_LIB`, its databases' local URLs ([Postgres](postgres.md)) and its own `[env]`, never the runtime's environment.
- **Private directory.** Its working directory, `HOME` and `TMPDIR` are a fresh private folder, removed when the process stops.
- **Limits** on open files (`RLIMIT_NOFILE`), and no core dumps.
- **Memory limit.** An app over its memory limit is killed and restarts on the next request (`limit` in the log).
- **Disk limit.** The files an app keeps in its private folder take at most `disk`. They're gone when it stops, so this is for temporary files: keep the rest in [KV](kv.md), a database or a bucket. In the Linux sandbox a write over it fails with "no space left on device", and the files are in memory, so they count towards the app's memory limit too. Elsewhere, and with bubblewrap before 0.7, the node looks every two seconds and kills an app that is over (`limit` in the log).
- **Bandwidth limit.** With `bandwidth`, the node sends the app's answers, its static files too, at no more than that many bytes a second in all, after a second's worth at once: big downloads get slower, and nothing is refused. It's counted where visitors come in: once for all machines with [shared requests](install.md#sharing-requests), else on each node. Not limited: what an app sends over connections it opens itself, and WebSockets.
- **Shared memory budget.** When all apps together go over `RUNTIME_APPS_MEMORY`, or a cold start would take them over it, idle apps stop early, the least recently used first: `stop  hello  pid 79546, idle 3s, stopped early to make room for shop: apps would use 46.6MB of their 35.0MB memory`. An app idle for less than a second, or with requests in flight, is never stopped this way. A start isn't refused when nothing can stop; it is logged as a warning.

The sandbox adds:

| | macOS (`sandbox-exec`) | Linux (bubblewrap + cgroup v2) |
|---|---|---|
| Your files, other apps' files | blocked (can't read home folders or temp dirs) | not mounted; filesystem read-only |
| Other apps' sockets | blocked | not visible |
| Writing | only its own directory | only its own directory and `/tmp` |
| Running programs | blocked unless `subprocess = true` | blocked unless `subprocess = true` (seccomp: no programs mounted, and none can run, not even one the app writes); `processes` limit |
| Kernel interfaces | | seccomp: no new namespaces or mounts, no `bpf`, `io_uring`, `userfaultfd`, `perf_event_open`, keyrings or `ptrace` |
| `network = false` | outbound connections blocked | own network namespace |
| `network = true` | allowed | allowed, but not to this machine or cloud metadata (the apps firewall, below) |
| Memory | watchdog every 500 ms | kernel limit (`memory.max`, no swap) |
| CPU | not limited | `cpu.max` |

On Linux, the runtime needs bubblewrap (`apt install bubblewrap`) and a cgroup it may manage. Running it under systemd with `Delegate=yes`, or in its own container cgroup, is enough. Without either, the banner says what's missing, and memory falls back to the watchdog.

### Maximums

An app sets its own limits in `app.toml`, and may set `memory = "none"`. To cap what any app can take, set maximums in `/etc/dod/dod.env`, then `sudo systemctl restart dod-api dod-node`:

```sh
RUNTIME_MAX_MEMORY=2GB
RUNTIME_MAX_CPU=2
RUNTIME_MAX_OPEN_FILES=8192
RUNTIME_MAX_PROCESSES=1024
RUNTIME_MAX_DISK=500MB
RUNTIME_MAX_BANDWIDTH=20MB
```

A deploy that asks for more is refused, with the maximum in the message. Apps deployed before keep running, held to the maximum from their next start, and so are the node's own defaults. Bandwidth is per app and applies at once, also to apps that set none. The others are per copy: how many copies run is up to [`RUNTIME_MAX_COPIES` and `RUNTIME_EXTRA_COPIES`](settings.md). Each machine reads its own `dod.env`, so set them on machines that joined too. To limit all of a team's apps together, see [Team quotas](accounts.md#team-quotas).

### The apps firewall (servers installed with `install.sh`)

An app with `network = true` shares the server's network, so without more it could reach things that aren't meant for it: the deploy service on `127.0.0.1:8100`, other apps' ports (skipping the node's limits and logs), a database or Redis on the same machine, and the cloud's metadata service (`169.254.169.254`), which hands out the server's cloud credentials.

So the installer adds a firewall rule (nftables) for the apps' cgroup only; the node itself isn't affected:

- **Refused:** every address of this machine (loopback, and its public and private addresses too), link-local and cloud metadata addresses.
- **Allowed on this machine:** DNS (port 53), the node's Postgres pool (`RUNTIME_PG_LISTEN`, 8090), and ports you list in `RUNTIME_APPS_LOCAL_PORTS` (`6379,9000`). Answers on connections the app didn't open pass too: that's the node reaching an app that serves a TCP port (`listen = "port"`).
- **Other machines on private networks:** refused on new installs, see [below](#private-networks).
- Everything else outside is allowed: the internet, on any port.

The rule names the apps' cgroup, which is new each time the node starts, so systemd reloads it then (`/usr/local/lib/dod/apps-firewall`). The node starts no app until that script has said the rule is in place for it (`RUNTIME_APPS_FIREWALL`), and logs `apps firewall in place` when it has. A database on the same machine is best reached through the [Postgres pool](postgres.md), with `RUNTIME_PG_ALLOW_PRIVATE=true`.

#### Private networks

An app can also be kept from the other machines your server shares a network with: the storage server, other nodes, a database, an admin page on an office network. This is in `/etc/dod/dod.env`:

```sh
RUNTIME_APPS_PRIVATE_NETWORK=off
RUNTIME_APPS_PRIVATE_ALLOW=10.0.0.5,10.1.0.0/16,shop-k3f9x2=10.0.0.6:5432
```

- **`off`** refuses private addresses (`10.x`, `172.16.x` to `172.31.x`, `192.168.x`, `100.64.x` to `100.127.x`, `198.18.x`, `198.19.x`, and `fc00::/7` for IPv6), so a connection fails with "connection refused". New installs have it. A server installed before this setting existed doesn't, and its apps reach those machines as before: add the line to close them off.
- **`RUNTIME_APPS_PRIVATE_ALLOW`** lists what apps may reach all the same: an address, a network, or one port of an address (`10.0.0.6:5432`, `[fd00::6]:5432`). With an app's id before it (`shop-k3f9x2=`), only for that app; an app with several has several entries. Addresses only, not names. The operator decides this, so it isn't in `app.toml`.
- **DNS keeps working:** the DNS servers in `/etc/resolv.conf` can be reached on port 53.
- The node itself isn't limited: it reaches the bucket and other nodes, and [Postgres](postgres.md) databases for apps through its pool (with `RUNTIME_PG_ALLOW_PRIVATE=true`), without an entry here.
- Each machine has its own settings; after a change, `sudo systemctl restart dod-node`. If the list has a mistake, the service says what is wrong (`journalctl -u dod-node`) and starts no apps.

This doesn't limit the internet. An app that should connect to nothing outside has `network = false`.

### When there's no sandbox

Without bubblewrap, apps run as one user, unconfined: any app can read the others' secrets (in `/proc`) and files, and reach their kv stores and databases through their sockets. So the installer refuses to install without a working sandbox unless you pass `--no-sandbox`, and sets `RUNTIME_SANDBOX=required` when it works, which makes the node refuse to start rather than run apps without one. With `RUNTIME_SANDBOX=none` the node logs a warning at every start.

The node connects to a socket in an app's directory only if the app made it there: a link to another app's socket is refused. An app's `[env]` and secrets reach only the app, inside the sandbox, never the programs that set the sandbox up.

The apps' sockets live in a private folder: `/run/dod-node/apps` under systemd (its `RuntimeDirectory`, mode 0700), else a new `/tmp/runtime-<pid>` (0700). The node refuses a folder that already exists and isn't its own.

### The seccomp filter (Linux)

Inside the sandbox, the node's own binary installs a seccomp filter and then starts the Dart runtime. The filter refuses (`Operation not permitted`):

- **Running programs**, unless `subprocess = true`. Not mounting `/usr/bin` isn't enough on its own: an app can write a program into its own directory, or into memory, and run that. The runtime itself is started from an open file the app can never get back: the node opens it at the highest file number the app's `open_files` allows, then lowers that limit by one, so the app's open-files limit is one less than `open_files` says.
- **New namespaces and mounts** (`unshare`, `setns`, `clone` with a namespace flag, `mount`, `chroot`). In a user namespace of its own an app would be root there, which opens much more of the kernel to it.
- **Kernel interfaces a server doesn't need** and that have a history of exploits: `bpf`, `io_uring`, `userfaultfd`, `perf_event_open`, keyrings, `ptrace`, file handles, kernel modules, kexec, swap, reboot, changing the clock or the host name.

`subprocess = true` keeps the rest of the filter, for the app and every program it runs. Turn the filter off with `RUNTIME_SECCOMP=false` (the banner then says so). The banner shows `bubblewrap + cgroups (...) + seccomp` when it's on.

The filter isn't a reason to deploy apps you don't trust: an app still runs its own native code through `dart:ffi`, under the limits above.

Not yet: a separate user per app. `examples/probe` is a test app that tries each blocked action.

## Busy apps: more copies

A Dart server runs its requests on one thread, so one copy of an app uses about one core, however many the machine has. When that isn't enough, the node starts more copies of the app on the same machine and spreads requests over them, each to the copy with the fewest requests in progress. No load balancer to set up.

- **More:** when the copies use at least 75% of the CPU they can (one core each, or their `cpu` limit) for a second while serving requests, more start, up to `max_copies`: enough for each to be about 60% busy, or half as many again while they're all at full speed (then how much more they'd use is unknown). A copy starts in about as long as a cold start, and takes requests as soon as it's ready.
- **Fewer:** when one copy fewer would be at most 60% busy for 10 seconds, the highest copy takes no new requests and stops once its own are done, WebSockets included. When traffic stops, copies go idle from the highest down, and the first copy stops last.
- **Limits apply per copy:** each copy has its own memory and CPU limits, and its own private folder. All copies count against `RUNTIME_APPS_MEMORY`; a copy isn't added when it wouldn't fit.
- **Room for everyone:** all apps together run at most `RUNTIME_EXTRA_COPIES` copies beyond their first (default: the cores minus 2, leaving CPU for the node), and no copy is added while the machine's CPU is 90% in use, since another copy couldn't get any. The log says once why an app didn't get more: `warn  shop  busy, but the node runs as many extra copies as it may (RUNTIME_EXTRA_COPIES)`.
- **Shared state** belongs in [KV](kv.md) and [durable objects](durable-objects.md), which all copies see. Durable objects always run in the first copy, so each object still lives in one process and counts stay exact. Anything an app keeps in its own memory (a cache, a counter in a variable) is separate in each copy; the log says so the first time an app gets more copies.
- **Apps that serve their own WebSockets stay one copy,** since a server holding sockets usually keeps who's connected in memory, and users on different copies wouldn't see each other. Set `max_copies` in its settings to allow more anyway (when it keeps that state in kv or durable objects). Sockets handed to [durable objects](durable-objects.md#websockets) don't count: those apps get copies.
- **`APP_COPY`** tells each copy which it is: `0` for the first. Work that must run once per app, like a timer that cleans up, can check for `0`.
- **In the log:** `start  shop  copy 1, pid 5139, ready in 22ms, added: 1 copy used 1.0 cores` and `stop  shop  copy 1, pid 5139, not needed: the other copies keep up`. The stats lines show one row per copy (`shop#1`), and the console shows how many run.

Set `max_copies = 1` for an app that must run as one process, for example one that keeps state in memory.

### More machines for one app

With [requests shared between machines](install.md#sharing-requests), an app runs on one machine at a time, and moves when that one is paused or down. When all its copies are full there, or use all the CPU they can, it can get another machine too:

```toml
max_nodes = 3        # machines it may run on at once, 1 to 64 (default 1)
```

It's off by default because the machines share no memory: an app that keeps logins or a counter in a variable would answer differently on each. Put that in [KV](kv.md) or [durable objects](durable-objects.md) first. Then:

- **Each machine has a copy 0.** `APP_COPY` is `0` once per machine, so a timer that checks for it runs on each of them. Use a [cron job](cron.md) for work that must run once.
- **Without shared requests it does nothing.** The switch is on the Fleet page.
- **An app can be on a second machine without it,** for a moment: a cron job, a queue or a durable object runs where it's kept, and a new machine takes over while the old one finishes its requests.

What the limits count when an app is on several machines:

| | Counted |
|---|---|
| `[rate_limit]`, `bandwidth` | once for all machines, where visitors come in |
| `max_copies`, `RUNTIME_EXTRA_COPIES`, `RUNTIME_APPS_MEMORY` | per machine |
| `memory`, `cpu`, `disk`, `max_in_flight` | per copy |
| Postgres `max_connections` | per machine: the database sees up to `max_nodes` times as many |
| KV and queue limits | on the machine that owns the store or queue: once |
| Requests, logs | once each, from the machine that answered |

## Rate limits

An app can limit how many requests it takes a minute, from one visitor and from all of them:

```toml
[rate_limit]
visitor = 300        # requests a minute from one visitor
app = 10000          # and from all of them together
```

Either can be left out; without the section there's no limit. The next request over a limit gets `429 Too Many Requests` with `Retry-After`, from the node: the app isn't asked, or woken. A minute's requests may come at once, and after that they come back evenly: with `visitor = 300`, five a second. Requests a visitor makes over their limit don't use up the app's.

- **Who a visitor is:** an IPv4 address, or an IPv6 /64 network. People behind one office or mobile network share an address, so leave them room. It's the address in the request log: behind a CDN or proxy on another machine, that's the proxy's own address, so list its networks in `RUNTIME_TRUSTED_PROXIES`. With a CDN in front of the Caddy that `install.sh` sets up, the node sees the CDN's addresses: set only `app` there.
- **What counts:** requests for the app, and WebSocket handshakes (not messages). [Static files](static-files.md), cron runs and queues don't.
- **Where visitors come in:** the node that visitors reach counts, in memory. With [shared requests](install.md#sharing-requests) that's the main server, for all machines. With a load balancer of your own in front of two nodes, each counts what it gets, so an app takes up to twice as much. A restart of the node starts from zero.

Versions from before these settings don't know the section: update the deploy service, every node and `dod` before you use it, or the app won't deploy or start.

## Too many requests

When every copy of an app already works on `max_in_flight` requests (default `RUNTIME_MAX_IN_FLIGHT`, 1000; open WebSockets don't count), the next request gets `503 Service Unavailable` with `Retry-After: 1` right away, instead of waiting in a queue that slows every request down. A flood to one app then costs the node about as little as a 404, and the requests that do get in stay fast.

In a test, one copy limited to 8 requests at a time, each taking 20 ms of CPU, got 64 connections at once: 1.48 million requests were turned away in about 0.2 ms each, and the ones let in took at most about 170 ms (8 × 20 ms), not seconds. Each node reports how many it turned away to the deploy service (`shed`).

Pick `max_in_flight` from how long a request takes: a copy at full speed works through about `1000 / ms per request` requests a second, so 1000 in flight on 10 ms requests is already 10 seconds of waiting.

## Slow requests

An app has `RUNTIME_REQUEST_TIMEOUT` (30 seconds) to start its answer; then the visitor gets `504 Gateway Timeout`. For an app that takes longer over a report or an export, set its own time in `app.toml`:

```toml
request_timeout = 120   # seconds, 1 to 3600
```

- **The upload doesn't count.** With a request that has a body, the time starts when the last of it has gone on to the app, so a big file over a slow line isn't cut while it moves. An upload that stands still for as long as the limit is cut, and so is one that takes more than an hour.
- **Headers have their own limit.** A connection that sends no complete request for 130 seconds is closed, also between two requests.
- **Only the start of the answer counts.** Once it began, it may take as long as it likes, like a stream or a big download. A cold start is part of the time.
- **A deploy lets requests finish** for as long as the app's own time, if that is longer than the server's. When a server stops or is paused, requests get `RUNTIME_REQUEST_TIMEOUT` in any case.
- Work that takes minutes is better sent to a [queue](queues.md) and answered at once: a visitor's browser, or a proxy in front of the server, may give up sooner than your app.

Versions from before this setting don't know it: update the deploy service, every node and `dod` first.
