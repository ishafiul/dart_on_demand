# Examples

Each folder is a Dart server that runs on Dart on Demand, or a site it serves without one (`flutter_web`). Deploy one with `dod deploy examples/<name>`, or run them all locally with `./build.sh && ./run.sh` (see [Develop locally](../docs/development.md)).

Most of them are live on a demo server, deployed with `dod deploy`. The first request to an app that's asleep starts it (about 30 ms), and it stops again after 20 quiet seconds.

| Example | What it shows | Live |
|---|---|---|
| [hello](hello) | The smallest app: `serveApp` from the runtime SDK | [hello.craftiq.studio](https://hello.craftiq.studio) |
| [shelf_hello](shelf_hello) | A Shelf app on the SDK's server (`bindApp`): routes, JSON, POST, streaming | [shelf_hello.craftiq.studio](https://shelf_hello.craftiq.studio) |
| [relic_hello](relic_hello) | A Relic app (the server inside Serverpod) on `bindApp` | [relic_hello.craftiq.studio](https://relic_hello.craftiq.studio) |
| [relic_plain](relic_plain) | The same Relic app with no SDK: plain `dart:io` on the app's socket | [relic_plain.craftiq.studio](https://relic_plain.craftiq.studio) |
| [dart_frog_hello](dart_frog_hello) | A Dart Frog project, built by `dod deploy` with `dart_frog build` | [dart_frog_hello.craftiq.studio](https://dart_frog_hello.craftiq.studio) |
| [dox_hello](dox_hello) | A Dox app, static files served without waking it, notes in KV | [dox_hello.craftiq.studio](https://dox_hello.craftiq.studio) |
| [orpc_todo](orpc_todo) | A dart_orpc app: RPC, REST, OpenAPI docs and a typed client from one contract, todos in KV | [orpc_todo.craftiq.studio](https://orpc_todo.craftiq.studio) |
| [sqlite_hello](sqlite_hello) | SQLite through `sqlite3`: its native library ships with the build | [sqlite_hello.craftiq.studio](https://sqlite_hello.craftiq.studio) |
| [serverpod_hello](serverpod_hello) | A Serverpod project on its own port (`listen = "port"`) | [serverpod_hello.craftiq.studio](https://serverpod_hello.craftiq.studio) |
| [shelf_kv](shelf_kv) | State in the node's key-value store, kept while the app sleeps | [shelf_kv.craftiq.studio](https://shelf_kv.craftiq.studio) |
| [shelf_do](shelf_do) | Durable objects: exact counters, a guestbook, alarms, chat rooms over WebSockets | [shelf_do.craftiq.studio](https://shelf_do.craftiq.studio) |
| [shelf_cron](shelf_cron) | Cron jobs, one through a handler and one through a path | — |
| [shelf_queue](shelf_queue) | A queue with retries and a dead-letter queue | — |
| [port_server](port_server) | A plain `dart:io` server on its own TCP port (`listen = "port"`) | [port_server.craftiq.studio](https://port_server.craftiq.studio) |
| [shelf_postgres](shelf_postgres) | Postgres (Neon) through the node's connection pool | [shelf_postgres.craftiq.studio](https://shelf_postgres.craftiq.studio) |
| [flutter_web](flutter_web) | A Flutter web app as a static site: no server process, deep links through the single-page fallback | [flutter-web-uk3u3t.craftiq.studio](https://flutter-web-uk3u3t.craftiq.studio) |
| [busy](busy) | Burns CPU and holds memory on request, to watch limits and copies | — |
| [probe](probe) | Tries what the sandbox should block (files, env, network, programs) | — |

Each example's README lists its endpoints, with commands to try them.

Not deployed: `shelf_cron` and `shelf_queue` need servers updated to this version first. `busy` and `probe` stay local, since a public copy would let anyone load the server or map its sandbox. `shelf_postgres` runs on a Neon database far from the demo server, so its queries are slow; its README explains each delay.

`serverpod_hello`, `shelf_kv`, `shelf_do`, `shelf_cron`, `shelf_queue` and `port_server` serve their own TCP port (`listen = "port"`). They answer once the server runs `install.sh` from this version: older installs drop an app's answers on its own port.

Try a few:

```sh
curl https://shelf_hello.craftiq.studio/users/7
curl -d 'hi' https://dart_frog_hello.craftiq.studio/echo
curl -H 'content-type: application/json' -d '{"title":"milk"}' https://orpc_todo.craftiq.studio/todos
curl https://sqlite_hello.craftiq.studio/some/path
```

The demo server is a small single machine: data in it (todos, notes) is shared with everyone trying it and may be reset.
