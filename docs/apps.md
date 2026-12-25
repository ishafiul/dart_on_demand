# Your app: frameworks and settings

```dart
import 'package:runtime_sdk/runtime_sdk.dart';
Future<void> main() => serveApp((req) => Response.ok('hello'));
```

## Shelf

`bindApp()` returns the app's server: a `dart:io` `HttpServer` on the socket the runtime expects, or on `PORT` when run alone. It stops cleanly on SIGTERM. Shelf apps keep their handlers and middleware; only the line that starts the server changes:

```dart
import 'package:runtime_sdk/runtime_sdk.dart' show bindApp;
import 'package:shelf/shelf_io.dart' as shelf_io;

Future<void> main() async {
  final handler = const Pipeline().addMiddleware(myMiddleware()).addHandler(router.call);
  shelf_io.serveRequests(await bindApp(), handler); // was: shelf_io.serve(handler, 'localhost', 8080)
}
```

See `examples/shelf_hello` (`shelf_router`, JSON, POST, streaming). The SDK doesn't depend on Shelf. Any framework that can serve a `Stream<HttpRequest>` works the same way.

## Relic

Relic (the web server inside Serverpod) runs on the socket too: wrap `bindApp()` in its `IOAdapter`.

```dart
await app.run(() async => IOAdapter(await bindApp())); // was: await app.serve()
```

See `examples/relic_hello` (routes, path parameters, JSON, POST, middleware). No SDK is needed either: `examples/relic_plain` is the same app on plain `dart:io`, which can serve the runtime's socket itself (`HttpServer.bind(InternetAddress(APP_SOCKET, type: InternetAddressType.unix), 0)`), with its own SIGTERM handling and a `PORT` fallback. No settings file needed. WebSockets work too: the node passes the upgrade through (see [WebSockets](durable-objects.md#websockets)).

Put it in `examples/myapp/` and run `./build.sh`. It builds each example the way `dod deploy` does (see [Native libraries](#native-libraries)).

## Dart Frog

`dod deploy` in a Dart Frog project runs `dart_frog build` and compiles the server it writes to `build/` (it needs the CLI: `dart pub global activate dart_frog_cli`). Dart Frog's generated server listens on `PORT`, so it works with `listen = "port"` and no other change. A [custom entrypoint](https://dart-frog.dev/advanced/custom-entrypoint) can serve on the app's private socket instead, which is faster and not reachable from other machines; see `examples/dart_frog_hello`:

```dart
// main.dart
Future<HttpServer> run(Handler handler, InternetAddress ip, int port) {
  final socket = Platform.environment['APP_SOCKET'];
  if (socket == null || socket.isEmpty) return serve(handler, ip, port);
  return serve(handler, InternetAddress(socket, type: InternetAddressType.unix), 0);
}
```

## Dox

A [Dox](https://github.com/dartondox/dox) app takes a binder for its server, so it can serve the app's private socket with `dart:io` and no SDK. Keep one isolate, and set a 32-character `APP_KEY` (`dod env set APP_KEY=$(openssl rand -hex 16)`); see `examples/dox_hello`:

```dart
Future<HttpServer> bind(int port, Object? address) async {
  final socket = Platform.environment['APP_SOCKET'];
  if (socket == null || socket.isEmpty) {
    return HttpServer.bind(InternetAddress.loopbackIPv4, port, shared: true);
  }
  return HttpServer.bind(InternetAddress(socket, type: InternetAddressType.unix), 0);
}

Dox().initialize(AppConfig(appKey: Platform.environment['APP_KEY'] ?? '', totalIsolate: 1, routers: [WebRouter()]));
await Dox().startServer(server: CustomServer(bind));
```

Give the binder: it's what's tested here. (`dod deploy` ships `dox_http_native`'s library too, since `dox_core` depends on it, but the app doesn't load it.)

## dart_orpc

A [dart_orpc](https://github.com/ishafiul/dart_orpc) app serves HTTP with rust_http, like the SDK, and can listen on a Unix socket, so it serves the app's private socket itself with no SDK:

```dart
final app = const AppModule().buildRpcApp(openApi: const OpenApiDocumentOptions(title: 'Todo API'));
final socket = Platform.environment['APP_SOCKET'];
final server = socket == null || socket.isEmpty
    ? await app.listen(8081, hostname: '127.0.0.1')
    : await app.listenUnix(socket); // was: await app.listen(3000)
```

Stop on SIGTERM with `server.close(gracePeriod: ...)`, then `exit(0)`. Run `build_runner` before `dod deploy` and keep the generated files: the deploy doesn't run it. Use `listen`/`listenUnix`, not `RpcHttpIsolateServer`: the node runs more copies of a busy app itself. Keep state in kv or a database, not in a service's memory: an idle app stops. See `examples/orpc_todo` (RPC and REST from one contract, validated DTOs, OpenAPI docs, todos in kv).

## Native libraries

Packages with native code ship it through a [build hook](https://dart.dev/tools/hooks): `rust_http` (the HTTP server under the SDK and dart_orpc), `sqlite3`, and other Rust or C packages. `dod build` and `dod deploy` run those hooks for the platform they build for, with `dart build cli`, and keep what they make next to the snapshot:

```text
.dart_tool/dod/<name>/bin/<name>.aot   the snapshot
.dart_tool/dod/<name>/lib/             its native libraries (librust_http.so, libsqlite3.so, ...)
```

`dod deploy` uploads `lib/` as its own bundle, stored once by hash like the build. A node unpacks it into `lib/` next to the snapshot's `bin/`, where the snapshot looks for it, so **each version loads the libraries it was built with**. Apps built with different versions of a package (say `rust_http` 0.1.0-dev.9 and dev.10) run side by side on one node, and updating a node never breaks an app that's already deployed. The sandbox lets the app read its own folder, nothing more.

Building on a Mac for Linux nodes works when the hook downloads prebuilt libraries for the target, as `rust_http` and `sqlite3` do. A hook that compiles from source needs a compiler for the target: then build on a machine of that platform. `dod build --target linux-x64` shows what goes up without deploying. See `examples/sqlite_hello`.

Versions deployed before builds carried their libraries still run: the node gives them its own `librust_http` (`RUST_HTTP_LIB`), which works while their `rust_http` matches the node's. Deploy them again to give them their own.

Packages that load a library by path at run time, without a hook, aren't covered yet: their library isn't part of the build.

## Servers that open their own port (Serverpod, Dart Frog, plain `dart:io`)

Apps that can't use `bindApp()` set `listen = "port"` in their settings. The runtime then gives the app a free loopback port in `PORT`, waits until it accepts connections, and proxies to it over TCP. No SDK is needed; a socket is a little faster, so the SDK stays the default. `"${PORT}"` in an `[env]` value becomes the port, for servers that read it from their own variable. The app's public address works the same way: `${APP_URL}` (`https://shop.dod.run`), `${APP_HOST}`, `${APP_PUBLIC_PORT}` and `${APP_SCHEME}`, from the node's `RUNTIME_PUBLIC_URL`. So no hostname is written into an app's settings, and one settings file fits every app. `args` passes command-line arguments. See `examples/port_server`.

**Serverpod** (tested with 4.0.4): `dod deploy` in the server folder (`<project>_server`, it finds `bin/main.dart` and the workspace's dependencies) with this `app.toml`. Serverpod reads all its config from these variables; put secrets in with `dod env set` instead of `app.toml`:

```toml
listen = "port"

[env]
SERVERPOD_RUN_MODE = "production"
SERVERPOD_API_SERVER_PORT = "${PORT}"
SERVERPOD_API_SERVER_PUBLIC_HOST = "${APP_HOST}"
SERVERPOD_API_SERVER_PUBLIC_PORT = "${APP_PUBLIC_PORT}"
SERVERPOD_API_SERVER_PUBLIC_SCHEME = "${APP_SCHEME}"
# dod env set SERVERPOD_SERVICE_SECRET, SERVERPOD_DATABASE_PASSWORD, ...
```

Or let the node keep its database connections warm, so a woken server doesn't log in again: see [Postgres](postgres.md) (the `[[postgres]]` binding and the `SERVERPOD_DATABASE_*` lines).

Leave the Insights and web server ports unset: only the API port is served. Run database migrations separately (`--apply-migrations`), not on every cold start. Future calls run only while the app is awake, unless you add the `dod_serverpod` package: then the node wakes the app for them (see [Serverpod future calls](cron.md#serverpod-future-calls)). Serverpod is tested here with Postgres; SQLite needs a native library, which `dod deploy` now ships (see [Native libraries](#native-libraries)), but it isn't tested with Serverpod yet. A working project is in `examples/serverpod_hello`.

## When an app crashes

The node starts a crashed app again for the next request. If it crashes, or doesn't start, more than twice in a row, each start waits longer than the one before: 1 second, then 2, 4 and so on up to 30. Requests get a `503` with `Retry-After` meanwhile, and cron jobs and queues try again later.

- A process that ran for 10 seconds was fine: its crash is the first in a row again.
- A new version, or changed secrets, start at once.
- The console shows the app as **Crashing**, with the reason, and its output has what it printed: `dod logs --errors`.
