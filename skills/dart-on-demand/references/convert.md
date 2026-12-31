# Bring an existing app

Usually one line changes: how the server starts. The rest of the work is finding what assumes that the process never stops.

## 1. Look before changing

Read `pubspec.yaml`, the entry file, and any `Dockerfile`, `docker-compose.yml`, `fly.toml`, `Procfile`, `.env.example` or CI file. Find out:

- **The framework**, and the line that starts the server.
- **The Dart version.** A build runs only on the server's version (`dod deploy` says which).
- **Environment variables** the app reads: `grep -rn "Platform.environment\|String.fromEnvironment" lib bin`.
- **What it assumes about running all the time** (step 3).
- **What runs beside it:** a database, Redis, a worker, a cron entry, nginx.

Tell the user what you found and what will change before you edit much.

## 2. The server line

| Framework | Change |
|---|---|
| Shelf | `shelf_io.serveRequests(await bindApp(), handler)` instead of `shelf_io.serve(handler, host, port)` |
| Relic | `app.run(() async => IOAdapter(await bindApp()))` instead of `app.serve()` |
| Dart Frog | none, with `listen = "port"` in `app.toml`. `dod deploy` runs `dart_frog build` (needs `dart pub global activate dart_frog_cli`) |
| Serverpod | none in code: the `app.toml` below |
| Dox | a `CustomServer` binder on `APP_SOCKET`, one isolate, `APP_KEY` as a secret: full page `apps` |
| dart_orpc | `app.listenUnix(Platform.environment['APP_SOCKET']!)` when it's set, else `listen`: full page `apps` |
| plain `dart:io` | `await bindApp()` instead of `HttpServer.bind(...)`, or no change with `listen = "port"` |
| Flutter web, a front-end build | none: `dod deploy` in the project, or on the build folder with `--spa` |

`bindApp` comes from the SDK:

```yaml
dependencies:
  runtime_sdk:
    git: { url: https://github.com/ishafiul/dart_on_demand.git, path: sdk }
```

**A server that must keep its own port** needs no SDK. It has to read `PORT`, and the node waits until it accepts connections:

```toml
listen = "port"
```

```dart
final port = int.parse(Platform.environment['PORT'] ?? '8080');
final server = await HttpServer.bind(InternetAddress.loopbackIPv4, port);
```

If it reads the port from a variable of its own, set that one: `MY_PORT = "${PORT}"` under `[env]`.

**Serverpod**, in the server's folder (`<project>_server`):

```toml
listen = "port"

[[postgres]]
binding = "DB"

[env]
SERVERPOD_RUN_MODE = "production"
SERVERPOD_API_SERVER_PORT = "${PORT}"
SERVERPOD_API_SERVER_PUBLIC_HOST = "${APP_HOST}"
SERVERPOD_API_SERVER_PUBLIC_PORT = "${APP_PUBLIC_PORT}"
SERVERPOD_API_SERVER_PUBLIC_SCHEME = "${APP_SCHEME}"
SERVERPOD_DATABASE_HOST = "${DB_SOCKET}"
SERVERPOD_DATABASE_IS_UNIX_SOCKET = "true"
SERVERPOD_DATABASE_NAME = "${DB_NAME}"
SERVERPOD_DATABASE_USER = "${DB_USER}"
SERVERPOD_DATABASE_REQUIRE_SSL = "false"
```

The secrets are `DB` (the database's URL) and `SERVERPOD_SERVICE_SECRET`. Only the API port is served: leave Insights and the web server out. Run migrations by hand (`--apply-migrations`), not at each start. For future calls, add `dod_serverpod`: full page `cron`.

## 3. What assumes the process keeps running

Look for each of these. The app may seem to work without the change, and lose data later.

| In the code | Why it breaks | Instead |
|---|---|---|
| sessions, caches, counters or lists in a variable | gone after 20 quiet seconds, and separate in each copy | KV; exact counts in a durable object |
| `Timer.periodic`, the `cron` package | doesn't fire while the app sleeps | `[[cron]]` |
| work after the answer (`unawaited(sendEmail())`) | the app may stop first | a queue |
| files written next to the program, uploads on disk | a fresh, empty folder at each start | KV up to 1 MB a value, else an S3 bucket |
| a SQLite file | the same | Postgres, or KV |
| reading files of the project at run time (templates, JSON) | only the compiled program and `assets` are uploaded | make them Dart constants, or put public ones in `assets` |
| `Process.run` | programs are blocked | a Dart package. `subprocess = true` allows it, but the sandbox has no programs of its own |
| several isolates each with a server | the node adds copies itself | one isolate |
| migrations in `main` | paid on every cold start, by each copy | run them from a computer or CI |
| WebSockets served by the app | work, but keep it awake and at one copy | fine for a few; a durable object for many quiet ones |
| `localhost:5432`, Redis on the same machine | blocked by the apps firewall | the Postgres pool, KV, or an address outside |
| a health check that pings often | keeps the app awake | drop it; the node restarts a crashed app |
| TLS, gzip, static files or rate limits done by nginx | the server does these | delete them; `[rate_limit]`, `assets` |

A small in-memory cache that can be rebuilt is fine: it just starts empty.

## 4. Settings and secrets

Sort the variables from step 1:

- **Not secret** (a log level, a public URL): `[env]` in `app.toml`.
- **Secret:** `dod env set NAME`. Give the user the list of commands to run in their own terminal, so the values don't go through the chat. For Postgres, use a `[[postgres]]` binding and put the URL in a secret of its name.
- **Set by the server**, so leave them out: `PORT`, `APP_URL`, `APP_HOST`, `HOME`, `TMPDIR`.

Never copy a `.env` file into `app.toml`: that file is in git.

## 5. Try it, deploy it, switch over

1. `dart analyze`, the project's tests, then `dart run bin/server.dart` and a few requests that matter.
2. Set the secrets, then `dod deploy`.
3. Request the address it prints, and read `dod logs --errors`. Wait half a minute and request again: that shows it survives being stopped.
4. Move the data, if any: a database usually stays where it is.
5. Only then the domain: `dod domain add www.example.com` prints the DNS records, `dod domain check` starts serving it. Keep the old server up until DNS has moved.

Leave the `Dockerfile` and old config in place until the user says the switch is done.
