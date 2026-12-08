# shelf_kv

A Shelf app that keeps notes in the node's key-value store (`Kv('NOTES')`), so they outlive the app stopping when idle, and caches a slow report for 10 seconds (`Kv('CACHE')` with a TTL). Both stores are declared in `app.toml`. The store's refusals (a value over 1 MB, the month's writes used up) reach the client with their status. Run alone, the stores live in memory. See [KV](../../docs/kv.md).

**Live:** [shelf_kv.craftiq.studio](https://shelf_kv.craftiq.studio)

It serves its own TCP port (`listen = "port"`), so it answers once the server runs `install.sh` from this version: older installs drop an app's answers on its own port.

## Endpoints

| Method | Path | What it does |
|---|---|---|
| GET | `/` | What to try |
| GET | `/notes?prefix=` | The notes' names |
| GET | `/notes/<name>` | A note's text, or 404 |
| PUT | `/notes/<name>` | Saves the body as the note |
| DELETE | `/notes/<name>` | Deletes the note |
| GET | `/report` | A slow (200 ms) report, cached for 10 s: `cached` says which |

## Try it

```sh
URL=https://shelf_kv.craftiq.studio
curl -X PUT -d 'milk, eggs' $URL/notes/shopping
curl $URL/notes/shopping
curl $URL/notes
curl $URL/report   # twice: the second is cached
```

## Deploy

```sh
dod deploy examples/shelf_kv
```

## Run it alone

```sh
dart run bin/server.dart   # on PORT, default 8080
```
