# relic_plain

The same Relic app as [relic_hello](../relic_hello), with no runtime SDK: plain `dart:io` serves the app's private Unix socket (`APP_SOCKET`), and it stops cleanly on SIGTERM itself. Run alone, it listens on `PORT`.

**Live:** [relic_plain.craftiq.studio](https://relic_plain.craftiq.studio)

## Endpoints

| Method | Path | What it does |
|---|---|---|
| GET | `/` | `hello from relic, no SDK` |
| GET | `/users/<id>` | JSON with the id and the query string |
| POST | `/echo` | Sends the body back |
| GET | `/slow?ms=1000` | Answers after `ms` milliseconds, for trying clean stops |

## Try it

```sh
URL=https://relic_plain.craftiq.studio
curl $URL/users/7
curl "$URL/slow?ms=500"
```

## Deploy

```sh
dod deploy examples/relic_plain
```

## Run it alone

```sh
dart run bin/server.dart   # on PORT, default 8080
```
