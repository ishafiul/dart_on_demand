# Settings

Every setting is an environment variable. On a server installed with `install.sh`, they're in `/etc/dod/dod.env` (restart with `systemctl restart dod-api dod-node`).

| Var | Default |
|---|---|
| `RUNTIME_PORT` | `8080` (on 127.0.0.1 and ::1) |
| `RUNTIME_LISTEN` | one exact address instead, e.g. `0.0.0.0:8080` |
| `RUNTIME_PUBLIC_URL` | `http://{app}.localhost:<RUNTIME_PORT>`: where apps are reached from outside, e.g. `https://{app}.dod.run`. Each app gets its own address in `APP_URL`, `APP_HOST`, `APP_PUBLIC_PORT` and `APP_SCHEME` |
| `RUNTIME_X_APP` | `on` while apps are at `*.localhost`, else `off` (the installer sets `off`): whether a request may name its app with an `x-app` header, and error pages list the apps and say why one failed. Off, the reason is in the app's live logs and the node's log |
| `RUNTIME_APPS` | `./apps` (when no bucket is set) |
| `RUNTIME_BUCKET` | none; `s3://<bucket>` (with `S3_ENDPOINT` and `AWS_*` keys), a directory or `file://`: serve apps deployed with `dod` instead of `apps/` |
| `RUNTIME_DATA` | `./.data/node`: this node's copy of the kv stores and durable objects it owns, and its id |
| `RUNTIME_CACHE` | `./.cache/builds`: local copies of builds from the bucket (unused ones are removed after 7 days) |
| `RUNTIME_UPDATE_FILE` | none: where the node writes the release the console's Fleet page asks it to update to; the installer sets `/var/lib/dod/node/update-request`, which its `dod-update.path` unit watches (see [Updates](install.md#updates)) |
| `RUNTIME_PEER_PORT` | `8091`: where the node takes the other machines' connections, while there are any (see [how the machines reach each other](install.md#how-the-machines-reach-each-other)) |
| `RUNTIME_PEER_ADDRESS` | found by itself: how the other machines reach this node, like `10.0.0.5` or `node.example.com:9091` |
| `RUNTIME_DEPLOY_POLL` | 1 s: how often the whole bucket is re-read for deploys, only on a node without a deploy service (with `RUNTIME_API`, the service tells the node) |
| `RUNTIME_AOT_BIN` | `$DART_SDK/bin/dartaotruntime` (set by `run.sh`) |
| `RUNTIME_IDLE_TIMEOUT` | 20 s: how long an app runs without requests before it stops; an app can set its own `idle_timeout` |
| `RUNTIME_MAX_COPIES` | half the cores (at least 1, at most 16): how many copies of one busy app may run; an app can set its own `max_copies` (see [Busy apps](isolation.md#busy-apps-more-copies)) |
| `RUNTIME_EXTRA_COPIES` | the cores minus 2: how many copies beyond their first all apps together may run, so busy apps leave CPU for the node and each other |
| `RUNTIME_MAX_IN_FLIGHT` | 1000: requests one copy of an app works on at once; more get 503 with `Retry-After: 1` (WebSockets don't count); an app can set its own `max_in_flight` (see [Too many requests](isolation.md#too-many-requests)) |
| `RUNTIME_PG_*` | the Postgres pool: `ALLOW_PRIVATE`, `MAX_CONNECTIONS`, `IDLE`, `WAIT`, `LISTEN`, `CA_DIR` (see [Postgres](postgres.md#settings)) |
| `RUNTIME_APPS_FIREWALL` | none: a file the apps firewall writes the node's pid to; set, the node starts no app until it has (the installer sets `/run/dod-node/firewall`) |
| `RUNTIME_APPS_LOCAL_PORTS` | none: ports on this machine apps may reach through the firewall, like `6379,9000` (read by the firewall script) |
| `RUNTIME_APPS_PRIVATE_NETWORK` | `on`: apps may reach other machines on private networks; the installer sets `off` on new servers (read by the firewall script; see [Private networks](isolation.md#private-networks)) |
| `RUNTIME_APPS_PRIVATE_ALLOW` | none: with that `off`, what apps may reach all the same, like `10.0.0.5,shop-k3f9x2=10.0.0.6:5432` |
| `RUNTIME_APPS_MEMORY` | `75%` of the machine's memory; or a size like `6GB`, or `none`: how much all apps together may use. Over it, idle apps stop before their timeout, the least recently used first |
| `RUNTIME_STARTUP_TIMEOUT` | 10 s |
| `RUNTIME_REQUEST_TIMEOUT` | 30 s: how long an app may take to start its answer; an app can set its own `request_timeout` (see [Slow requests](isolation.md#slow-requests)) |
| `RUNTIME_STOP_GRACE` | 5 s (SIGTERM, then SIGKILL) |
| `RUNTIME_STATS_INTERVAL` | 5 s |
| `RUNTIME_METRICS_LISTEN` | none: an address for Prometheus, like `127.0.0.1:9464` (see [Metrics](metrics.md)) |
| `RUNTIME_METRICS_TOKEN` | none: what Prometheus must send to read them; needed when the address can be reached from other machines |
| `RUNTIME_REQ_LOG` | `all`; or `errors` (status >= 400 only), `off` |
| `RUNTIME_TRUSTED_PROXIES` | none: addresses and networks of proxies in front of the node, like `10.0.0.5,192.168.0.0/16`. The request log takes the visitor's address from their `X-Forwarded-For`, as it always does from a proxy on this machine (Caddy, nginx, cloudflared). From anyone else the header is ignored |
| `RUNTIME_POOL_MAX_IDLE` | 256 spare kept-alive connections per app process |
| `RUNTIME_SANDBOX` | `auto` (best available); `required` (refuse to start without one); `none` |
| `RUNTIME_SECCOMP` | `true`: on Linux, a [seccomp filter](isolation.md#the-seccomp-filter-linux) in the sandbox; `false` turns it off |
| `RUNTIME_MEMORY` | `512MB` per app; `none` |
| `RUNTIME_CPU` | none; e.g. `0.5` cores (Linux cgroups) |
| `RUNTIME_OPEN_FILES` | 4096 |
| `RUNTIME_PROCESSES` | 512 processes + threads (Linux cgroups) |
| `RUNTIME_DISK` | `1GB` of files an app keeps while it runs; `none` |
| `RUNTIME_MAX_MEMORY`, `RUNTIME_MAX_CPU`, `RUNTIME_MAX_OPEN_FILES`, `RUNTIME_MAX_PROCESSES`, `RUNTIME_MAX_DISK`, `RUNTIME_MAX_BANDWIDTH` | none: the most any app gets, whatever its `app.toml` says, like `2GB`, `1.5`, `8192`, `1024`, `500MB`, `20MB` (a second) (see [Maximums](isolation.md#maximums)) |
| `RUNTIME_NETWORK` | `true`: apps may connect out |
| `RUNTIME_SUBPROCESS` | `false`: apps may not run other programs |
| `RUNTIME_CGROUP` | Linux: the cgroup v2 directory to manage; default: the runtime's own |
