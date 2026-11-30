# dart_frog_hello

A Dart Frog app on the DOD runner: routes with a path parameter (`/users/<id>`), JSON, `POST /echo`, and a middleware that adds a header. No runtime SDK needed.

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
