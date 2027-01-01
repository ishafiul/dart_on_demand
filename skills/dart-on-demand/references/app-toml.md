# app.toml

Settings of an app, next to its `pubspec.yaml`, sent with each deploy. Without the file, the defaults apply, and most apps need only what they use. A rollback brings back the settings of that version.

**Plain keys come first.** In TOML, a key after a `[section]` belongs to that section, so `memory` below `[[kv]]` is refused.

```toml
listen = "port"       # the app opens PORT itself (default: the SDK's socket)
args = ["--fast"]     # command-line arguments
assets = "public"     # a folder of files the node serves without waking the app
spa = true            # pages that no file has get index.html

memory = "256MB"      # or "none"; over it, the app is killed and starts again
cpu = 0.5             # cores
disk = "200MB"        # temporary files, gone when it stops
open_files = 1024
processes = 32
bandwidth = "10MB"    # sent to visitors, a second
network = true        # outbound connections; false: none
subprocess = false    # running other programs

idle_timeout = 120    # quiet seconds before it stops, 5 to 600
max_copies = 4        # copies when it's busy, 1 to 16
max_nodes = 2         # machines at once when it's busy, 1 to 64 (default 1)
max_in_flight = 500   # requests a copy works on at once; more get 503
request_timeout = 120 # seconds until an answer has to start, 1 to 3600

[env]                 # not for secrets: use dod env set
LOG_LEVEL = "info"
PUBLIC_URL = "${APP_URL}"

[rate_limit]          # requests a minute; more get 429
visitor = 300
app = 10000

[log]
hide = ["email"]      # query parameters whose values stay out of the request log

[[kv]]                # Kv('CACHE')
binding = "CACHE"

[[durable_objects]]   # DurableObjects.register('ROOMS', Room.new)
binding = "ROOMS"

[[postgres]]          # its URL: dod env set DB
binding = "DB"
max_connections = 10

[[cron]]              # CronJobs.on('cleanup', ...)
name = "cleanup"
schedule = "0 3 * * *"
timezone = "Europe/Berlin"   # default: UTC

[[queue]]             # Queues.on('emails', ...)
name = "emails"
dead_letter = "failed-emails"

[[queue]]
name = "failed-emails"
```

- **In `[env]` values**, `${PORT}`, `${APP_URL}`, `${APP_HOST}`, `${APP_PUBLIC_PORT}`, `${APP_SCHEME}` and a Postgres binding's `${DB_SOCKET}`, `${DB_NAME}`, `${DB_USER}` are filled in. A `dod env` value wins over the same name here.
- **Unknown keys are refused**, so a typo stops the deploy. A server older than a setting refuses it too: update the server.
- **The operator can set maximums.** A deploy over one is refused, and says which.
- **`max_copies = 1`** for an app that must be one process. Better: move its state out of memory.
- **`max_nodes`** only for an app that keeps nothing in memory: machines share none, and each has an `APP_COPY` `0`. It needs a server with several machines and *Share requests between machines* on.
- **`idle_timeout`** up for an app that is slow to warm up. It keeps its memory that long.

Other files: `dod deploy --settings prod.toml`. The full pages are `isolation` (limits), `static-files` and `logs`.
