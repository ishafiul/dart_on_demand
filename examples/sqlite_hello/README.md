# sqlite_hello

An app that uses SQLite through [`sqlite3`](https://pub.dev/packages/sqlite3).

**Live:** [sqlite_hello.craftiq.studio](https://sqlite_hello.craftiq.studio)

`sqlite3` ships its native library (`libsqlite3`) through a build hook. `dod deploy` runs the hook for the server's platform, uploads the library with the build, and the node puts it next to the snapshot, so it loads with nothing installed on the server (see [Native libraries](../../docs/apps.md#native-libraries)).

## Endpoints

| Method | Path | What it does |
|---|---|---|
| GET | `/<any path>` | Records the visit, then answers with SQLite's version and the five most visited paths |

## Try it

```sh
curl https://sqlite_hello.craftiq.studio/a
{"sqlite":"3.54.1","top_paths":[{"path":"/a","visits":1}]}
```

The database is in memory, so it isn't kept: each copy of the app has its own, and it starts empty after the app stops when idle (20 s), is redeployed or the node restarts. A file wouldn't last either, since an app's folder is fresh at each start. Keep data that must last in [KV](../../docs/kv.md), [durable objects](../../docs/durable-objects.md) or [Postgres](../../docs/postgres.md).

## Deploy

```sh
dod deploy examples/sqlite_hello
```

`dod build examples/sqlite_hello --target linux-x64` shows what goes up: `bin/sqlite_hello.aot` and `lib/` with `libsqlite3.so` and `librust_http.so`.
