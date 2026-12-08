# Examples

Each folder is a Dart server that runs on Dart on Demand. Deploy one with `dod deploy examples/<name>`, or run them all locally with `./build.sh && ./run.sh` (see [Develop locally](../docs/development.md)).

Most of them are live on a demo server, deployed with `dod deploy`. The first request to an app that's asleep starts it (about 30 ms), and it stops again after 20 quiet seconds.

| Example | What it shows | Live |
|---|---|---|
| [hello](hello) | The smallest app: `serveApp` from the runtime SDK | [hello.craftiq.studio](https://hello.craftiq.studio) |
| [shelf_hello](shelf_hello) | A Shelf app on the SDK's server (`bindApp`): routes, JSON, POST, streaming | [/users/7](https://shelf_hello.craftiq.studio/users/7) |
| [relic_hello](relic_hello) | A Relic app (the server inside Serverpod) on `bindApp` | [/users/7](https://relic_hello.craftiq.studio/users/7) |
| [relic_plain](relic_plain) | The same Relic app with no SDK: plain `dart:io` on the app's socket | [relic_plain.craftiq.studio](https://relic_plain.craftiq.studio) |
| [dart_frog_hello](dart_frog_hello) | A Dart Frog project, built by `dod deploy` with `dart_frog build` | [/users/7](https://dart_frog_hello.craftiq.studio/users/7) |
| [dox_hello](dox_hello) | A Dox app, static files served without waking it, notes in KV | [dox_hello.craftiq.studio](https://dox_hello.craftiq.studio) |
| [orpc_todo](orpc_todo) | A dart_orpc app: RPC, REST, OpenAPI docs and a typed client from one contract, todos in KV | [/docs](https://orpc_todo.craftiq.studio/docs) |
| [sqlite_hello](sqlite_hello) | SQLite through `sqlite3`: its native library ships with the build | [sqlite_hello.craftiq.studio](https://sqlite_hello.craftiq.studio) |
| [shelf_kv](shelf_kv) | State in the node's key-value store, kept while the app sleeps | [/notes](https://shelf_kv.craftiq.studio/notes) ¹ |
| [shelf_do](shelf_do) | Durable objects: exact counters, a guestbook, chat rooms over WebSockets, alarms | [/counter/demo](https://shelf_do.craftiq.studio/counter/demo) ¹ |
| [port_server](port_server) | A plain `dart:io` server on its own TCP port (`listen = "port"`) | [port_server.craftiq.studio](https://port_server.craftiq.studio) ¹ |
| [shelf_postgres](shelf_postgres) | Postgres through the node's connection pool | Not deployed: needs a database (`dod env set DB ...`) |
| [serverpod_hello](serverpod_hello) | A Serverpod project | Not deployed: needs Postgres, see its README |
| [busy](busy) | Burns CPU and holds memory on request, to watch limits and copies | Local only: anyone could load the server with it |
| [probe](probe) | Tries what the sandbox should block (files, env, network, programs) | Local only: a public copy would help someone map the server |

¹ These serve a TCP port (`listen = "port"`). They answer once the server runs the installer from this version, whose firewall lets the node's connections to an app's port get their answers.

Try a few:

```sh
curl https://shelf_hello.craftiq.studio/users/7
curl -d 'hi' https://dart_frog_hello.craftiq.studio/echo
curl -H 'content-type: application/json' -d '{"title":"milk"}' https://orpc_todo.craftiq.studio/todos
curl https://sqlite_hello.craftiq.studio/some/path
```

The demo server is a small single machine: data in it (todos, notes) is shared with everyone trying it and may be reset.
