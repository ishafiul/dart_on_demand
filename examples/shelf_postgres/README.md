# shelf_postgres

A Shelf app with a Postgres database through the node's connection pool: `DB` is a local URL (a Unix socket in the app's own folder), so the app opens its database without logging in, even right after it wakes up. See [Postgres](../../docs/postgres.md).

**Live:** [shelf_postgres.craftiq.studio](https://shelf_postgres.craftiq.studio), on a [Neon](https://neon.tech) database in `us-east-2`

## Endpoints

| Method | Path | What it does |
|---|---|---|
| GET | `/` | Records a visit and returns the count (two queries) |
| GET | `/time` | How long opening the pool and creating the table took when this copy started, how long one query takes, and which copy answered |

## Why the demo is slow sometimes

Three different waits, and only one of them is the node's:

| What you see | Why | Where the time goes |
|---|---|---|
| The first request after a long quiet spell fails with `502` after 10 s, or takes a few seconds | Neon's compute sleeps after about 5 minutes without queries. The app opens its database while it starts, so its start waits for Neon to wake up, and the node gives an app 10 s to start | Neon waking up, plus the pool's one real login (TLS and SCRAM to Neon): about 2 s when it fits, a failed start when it doesn't. The next request works |
| `/time` shows `query_ms` around 250 | Every query goes from the server to Neon in Virginia and back | The distance to the database. The pool can't shorten it |
| `/` takes about 500 ms | It runs two queries | Two of those trips |

What the pool saves is the login. Without it, each time the app woke up it would open a new connection to Neon: TCP, TLS and a SCRAM login, about 2 s from this server. With it, the node keeps the logged-in connections, and the app gets one over its local socket at once. `open_and_create_table_ms` in `/time` is only large for the copy that started while the pool was cold.

To make it fast, put the database near the server: a Neon project in the server's region (`ap-southeast-1` for a server in South Asia) brings each query down to tens of milliseconds. A database on the same machine or network takes a millisecond or two (allow it with `RUNTIME_PG_ALLOW_PRIVATE=true`).

## Deploy

```sh
dod deploy examples/shelf_postgres
dod env set --app shelf_postgres DB   # typed without echo: postgresql://user:password@host/db
curl https://shelf_postgres.<your apps domain>/
```

For Neon, use the direct host (without `-pooler`): the node is already the pool, and Neon's pooler runs in transaction mode, which the node's session pooling doesn't fit.

## Run it alone

```sh
DB=postgres://localhost/test dart run bin/server.dart   # on PORT, default 8080
```
