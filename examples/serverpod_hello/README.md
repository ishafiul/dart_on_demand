# serverpod_hello

A Serverpod 4 project (the `server` template, no database) set up to run on the DOD runner. Its `greeting` endpoint returns a greeting.

- `serverpod_hello_server/` is the server; `app.toml` there holds its runtime settings.
- `serverpod_hello_client/` is the generated client, for a Flutter or Dart app.

**Live:** [serverpod_hello.craftiq.studio](https://serverpod_hello.craftiq.studio)

It serves its own TCP port (`listen = "port"`), so it answers once the server runs `install.sh` from this version: older installs drop an app's answers on its own port.

## Endpoints

| Method | Path | What it does |
|---|---|---|
| POST | `/greeting/hello` | Takes `{"name": "..."}`, returns a `Greeting`: `message` (`Hello <name>`), `author` and `timestamp` |

```sh
curl -X POST -H 'content-type: application/json' -d '{"name":"DOD"}' \
  https://serverpod_hello.craftiq.studio/greeting/hello
```

Serverpod opens its own port, so `app.toml` sets `listen = "port"`: the runtime gives the app a free port in `PORT` and proxies to it. Serverpod reads its whole config from `SERVERPOD_*` variables, and `SERVERPOD_API_SERVER_PORT = "${PORT}"` passes the port on. Its public address comes from the node too: `${APP_HOST}`, `${APP_PUBLIC_PORT}` and `${APP_SCHEME}` are filled in from the node's `RUNTIME_PUBLIC_URL` (for example `https://{app}.dod.run`), so the same `app.toml` works for any app name and any node. `config/*.yaml` is not needed.

## Run it locally

From the repository root, with `./build.sh` done:

```sh
./target/release/dod build examples/serverpod_hello/serverpod_hello_server
rm -rf apps/serverpod_hello && mkdir -p apps/serverpod_hello
cp -R examples/serverpod_hello/serverpod_hello_server/.dart_tool/dod/serverpod_hello_server/{bin,lib} apps/serverpod_hello/
mv apps/serverpod_hello/bin/serverpod_hello_server.aot apps/serverpod_hello/bin/serverpod_hello.aot
cp examples/serverpod_hello/serverpod_hello_server/app.toml apps/serverpod_hello.toml
RUNTIME_PORT=8090 ./run.sh

curl -X POST -H 'content-type: application/json' -d '{"name":"DOD"}' \
  serverpod_hello.localhost:8090/greeting/hello
```

## Deploy it

```sh
cd examples/serverpod_hello/serverpod_hello_server
dod env set SERVERPOD_SERVICE_SECRET --app serverpod_hello   # then delete the placeholder from app.toml
dod deploy --name serverpod_hello
```

`dod deploy` prints the app's address, for example `https://serverpod_hello.dod.run`: point the Flutter client at it.

## Limits

- Only the API server is served: leave the Insights and web server ports unset.
- To add a database, use Postgres through `SERVERPOD_DATABASE_*` variables (the password with `dod env set`). Serverpod's SQLite library ships with the build now (see [Native libraries](../../docs/apps.md#native-libraries)), but it isn't tested here.
- Run migrations separately (`--apply-migrations`), not on every cold start.
- Future calls need a database, so there are none here. To have them wake the app, see [Serverpod future calls](../../docs/cron.md#serverpod-future-calls).
