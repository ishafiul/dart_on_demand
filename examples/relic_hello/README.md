# relic_hello

A [Relic](https://pub.dev/packages/relic) app (the web server inside Serverpod) with a middleware that adds `x-powered-by: relic`. It runs on the server the runtime expects: `app.run(() async => IOAdapter(await bindApp()))` instead of `app.serve()`.

**Live:** [relic_hello.craftiq.studio](https://relic_hello.craftiq.studio)

## Endpoints

| Method | Path | What it does |
|---|---|---|
| GET | `/` | `hello from relic` |
| GET | `/users/<id>` | JSON with the id and the query string |
| POST | `/echo` | Sends the body back |

## Try it

```sh
URL=https://relic_hello.craftiq.studio
curl "$URL/users/7?tab=posts"
curl -d 'hi' $URL/echo
```

## Deploy

```sh
dod deploy examples/relic_hello
```

## Run it alone

```sh
dart run bin/server.dart   # on PORT, default 8081
```
