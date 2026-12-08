# shelf_hello

A [Shelf](https://pub.dev/packages/shelf) app with `shelf_router` and a middleware that adds `x-powered-by: shelf`. Only the line that starts the server differs from a plain Shelf app: it serves on the server the runtime expects (`bindApp`).

**Live:** [shelf_hello.craftiq.studio](https://shelf_hello.craftiq.studio)

## Endpoints

| Method | Path | What it does |
|---|---|---|
| GET | `/` | `hello from shelf` |
| GET | `/users/<id>` | JSON with the id and the query string |
| POST | `/echo` | Sends the body back |
| GET | `/stream` | Three chunks, streamed |

## Try it

```sh
URL=https://shelf_hello.craftiq.studio
curl "$URL/users/7?tab=posts"
curl -d 'hi' $URL/echo
curl -N $URL/stream
```

## Deploy

```sh
dod deploy examples/shelf_hello
```

## Run it alone

```sh
dart run bin/server.dart   # on PORT, default 8081
```
