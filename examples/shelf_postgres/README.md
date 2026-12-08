# shelf_postgres

A Shelf app with a Postgres database through the node's connection pool: `DB` is a local URL (a Unix socket in the app's own folder), so opening it takes about a millisecond even right after the app wakes up. See [Postgres](../../docs/postgres.md).

**Live:** not deployed: it needs a database. Set one, then deploy (below).

## Endpoints

| Method | Path | What it does |
|---|---|---|
| GET | `/` | Records a visit and returns the count |
| GET | `/time` | How long opening the pool and one query took, and which copy answered |

## Deploy

```sh
dod deploy examples/shelf_postgres
dod env set --app shelf_postgres DB   # postgres://user:password@host:5432/db, typed without echo
curl https://shelf_postgres.<your apps domain>/
```

## Run it alone

```sh
DB=postgres://localhost/test dart run bin/server.dart   # on PORT, default 8080
```
