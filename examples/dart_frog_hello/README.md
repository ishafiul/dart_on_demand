# dart_frog_hello

A Dart Frog app on the DOD runner: routes with a path parameter (`/users/<id>`), JSON, `POST /echo`, and a middleware that adds a header. No runtime SDK needed.

**Live:** [dart_frog_hello.craftiq.studio](https://dart_frog_hello.craftiq.studio)

## Endpoints

| Method | Path | What it does |
|---|---|---|
| GET | `/` | `hello from dart frog` |
| GET | `/users/<id>` | JSON with the id and the query string |
| POST | `/echo` | Sends the body back |
| GET | `/greeting` | The greeting, kept in the node's key-value store (default `hello`) |
| PUT | `/greeting` | Changes it to the body |

Every response has `x-powered-by: dart_frog`, added by `routes/_middleware.dart`.

## Try it

```sh
URL=https://dart_frog_hello.craftiq.studio
curl $URL/users/7
curl -d 'hi' $URL/echo
curl -X PUT -d 'hej' $URL/greeting && curl $URL/greeting
```

## How it's built

`/greeting` keeps its text in the node's key-value store (`GET` to read it, `PUT` to change it), so it survives the app stopping when idle. `app.toml` declares the store, `routes/_middleware.dart` provides it with `provider<Kv>`, and the route reads it with `context.read<Kv>()`. Run alone, `dod_platform` keeps it in memory.

`main.dart` is a [custom entrypoint](https://dart-frog.dev/advanced/custom-entrypoint): on the runtime it serves on the app's private Unix socket (`APP_SOCKET`). Without it, Dart Frog's server listens on `PORT` on every network interface. That works too, with `listen = "port"` in an `app.toml`, but the socket is faster and can't be reached from other machines.

## Deploy

```sh
dod deploy
```

`dod` sees a Dart Frog project (a `routes/` folder and a `dart_frog` dependency), runs `dart_frog build`, and compiles the server it writes to `build/`. An `app.toml` next to `pubspec.yaml` goes along. It needs the Dart Frog CLI: `dart pub global activate dart_frog_cli`.

## Run it alone

```sh
dart_frog dev
```
