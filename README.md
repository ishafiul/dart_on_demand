# Dart AOT runtime (minimal)

Runs Dart `.aot` snapshots on demand: starts on first request, stops when idle, and logs stats to the console.

## Build and run

Rust comes from [asdf](https://asdf-vm.com): `.tool-versions` pins it (`asdf install` once). Dart doesn't need asdf: `build.sh` downloads the SDK the apps need into `.cache/`.

```sh
./build.sh          # builds the node and the dod CLI (target/release/), compiles examples/* -> apps/<name>.aot
./run.sh            # listens on localhost:8080 (127.0.0.1 and ::1), serves apps/
```

Apps serve HTTP with [`rust_http`](https://pub.dev/packages/rust_http), which needs Dart 3.14+.
`build.sh` puts what it needs in `.cache/` (gitignored) the first time:

- **Dart SDK** (`DART_SDK`, default `.cache/dart-sdk`): downloaded if missing. Its
  `dartaotruntime` runs the snapshots, so compiler and runtime always match.
- **rust_http native library** (`RUST_HTTP_LIB`, default `.cache/lib/librust_http.dylib` or `.so`):
  the prebuilt file from the GitHub release named in rust_http's manifest, checked against its SHA-256.
  `run.sh` exports it, and every app the runtime starts inherits it.

Set `DART_SDK` or `RUST_HTTP_LIB` yourself to use your own copies.

## Picking an app

`apps/<name>.aot` is selected by either:

```sh
curl hello.localhost:8080/some/path                 # Host subdomain
curl -H 'x-app: hello' 127.0.0.1:8080/path    # header (takes priority)
```

An unknown name returns 404 with the list of available apps. You can drop a new `.aot` into `apps/` while the runtime runs.

Test CPU and memory with the `busy` app: `curl 'busy.localhost:8080/?ms=3000&mb=50'` (burns CPU for 3 s, holds 50 MB).

## Your own app

```dart
import 'package:runtime_sdk/runtime_sdk.dart';
Future<void> main() => serveApp((req) => Response.ok('hello'));
```

### Shelf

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

### Relic

Relic (the web server inside Serverpod) runs on the socket too: wrap `bindApp()` in its `IOAdapter`.

```dart
await app.run(() async => IOAdapter(await bindApp())); // was: await app.serve()
```

See `examples/relic_hello` (routes, path parameters, JSON, POST, middleware). No SDK is needed either: `examples/relic_plain` is the same app on plain `dart:io`, which can serve the runtime's socket itself (`HttpServer.bind(InternetAddress(APP_SOCKET, type: InternetAddressType.unix), 0)`), with its own SIGTERM handling and a `PORT` fallback. No settings file needed. WebSockets work too: the node passes the upgrade through (see WebSockets below).

Put it in `examples/myapp/` and run `./build.sh`. Plain `dart compile aot-snapshot` refuses
packages with build hooks (rust_http has one), so `build.sh` runs the two steps it would run
(`gen_kernel_aot`, then `gen_snapshot`). The app loads the library from `RUST_HTTP_LIB` instead.

### Dart Frog

`dod deploy` in a Dart Frog project runs `dart_frog build` and compiles the server it writes to `build/` (it needs the CLI: `dart pub global activate dart_frog_cli`). Dart Frog's generated server listens on `PORT`, so it works with `listen = "port"` and no other change. A [custom entrypoint](https://dart-frog.dev/advanced/custom-entrypoint) can serve on the app's private socket instead, which is faster and not reachable from other machines; see `examples/dart_frog_hello`:

```dart
// main.dart
Future<HttpServer> run(Handler handler, InternetAddress ip, int port) {
  final socket = Platform.environment['APP_SOCKET'];
  if (socket == null || socket.isEmpty) return serve(handler, ip, port);
  return serve(handler, InternetAddress(socket, type: InternetAddressType.unix), 0);
}
```

### Servers that open their own port (Serverpod, Dart Frog, plain `dart:io`)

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

Leave the Insights and web server ports unset: only the API port is served. Run database migrations separately (`--apply-migrations`), not on every cold start. Future calls run only while the app is awake. Serverpod's SQLite needs a native library that `dod` builds leave out (build hooks), so use Postgres. A working project is in `examples/serverpod_hello`.

## Storing data (KV)

An app stops when idle, so anything it keeps in memory is gone on the next cold start. For state that must last, such as sessions, caches and settings, the node gives each app key-value stores. Declare them in the app's settings:

```toml
[[kv]]
binding = "CACHE"
```

and use them with the `dod_platform` package (`dod_platform/`, plain `dart:io`, so it works the same in shelf, Relic, Dart Frog, Serverpod or no framework):

```dart
import 'package:dod_platform/dod_platform.dart';

final cache = Kv('CACHE');
await cache.put('user:1', 'Ada', ttl: const Duration(minutes: 10));
await cache.get('user:1');                    // 'Ada', or null
await cache.putJson('cart:7', {'items': [3]});
await cache.list(prefix: 'user:');            // a page of keys; .cursor for the next
await cache.delete('user:1');
```

- **Limits:** keys are 1 to 512 bytes, values up to 1 MB, and expiry (`ttl`) is at least 1 second. Up to 1,000 keys per list page.
- **In the console:** an app's Storage tab shows its writes this month against the limit, its stores (keys, size, which node serves each), and lets you browse keys and read values. It also shows its durable objects per namespace, their open WebSockets (reported by the nodes) and waiting alarms (from the wake entries), and how many sockets the app serves itself, which keep it awake. The deploy service reads them from the bucket, read-only, so it works while the app is asleep.
- **Writes per month:** each app may make 30,000 writes (puts and deletes, over all its stores) per calendar month, UTC. After that, writes get 429 until the 1st, and reads keep working. Writes are what cost bucket requests; reads come from the node's disk and are free. `RUNTIME_KV_WRITE_LIMIT` changes it (`none`: no limit). The count is kept with each store, so it survives restarts and moves between nodes.
- **Durable:** a write is in the bucket before `put` returns, so no acknowledged write is lost if the node dies, disk and all. Writes waiting at the same time go up together, so they add up: through a shelf app on an M4 Mac with the local RustFS, one connection writes in about 5 ms, 32 connections about 6,000 writes per second, 128 about 12,000; reads come from the node's disk, about 24,000 per second.
- **Always current:** one node answers for each store, so a read always sees the latest write, from any node.
- **Private:** each app reaches its stores on its own Unix socket (`DOD_PLATFORM_SOCKET`, in its private directory). The node knows whose socket it is, so there are no credentials to leak, and an app can't reach another app's data, or a binding its settings don't declare. When an app is removed, its data is deleted.
- **Local development:** without `DOD_PLATFORM_SOCKET` (`dart run`, tests), `Kv` keeps data in memory and says so once on stderr. `Kv.inMemory('CACHE')` does that explicitly, for tests.
- **Not for exact counters:** two requests that read, change and write the same key can overwrite each other.

The socket speaks plain HTTP, for other languages or a quick look:

```
GET    /kv/CACHE/<key>              200 value (x-expires-at: ms since the epoch), or 404
PUT    /kv/CACHE/<key>?ttl=<secs>   204
DELETE /kv/CACHE/<key>              204
GET    /kv/CACHE?prefix=&cursor=&limit=   {"keys":[{"name","expires_at"}],"cursor"}
```

Keys are percent-encoded in the path. Errors are JSON `{"error": "..."}`: 400 a bad key or ttl, 403 a binding the settings don't declare, 413 a value over 1 MB, 429 the app's writes for the month are used up, 503 the store can't be reached right now (the bucket is down, or its node is being replaced); try again. A write forwarded to a node that stopped answering midway also gets 503, and isn't sent again: that node may have saved it, and sending it later could overwrite a newer write.

Examples: `examples/shelf_kv` (a shelf server without the SDK) and `/greeting` in `examples/dart_frog_hello` (Dart Frog's `provider<Kv>`).

### Where the data is

Each store (one app's binding) is a **cell**: a [redb](https://www.redb.org) file on the node that owns it, in `RUNTIME_DATA/cells/`, plus its history in the bucket. The node serves reads from its file. Every commit is also uploaded as a log segment, and now and then a snapshot replaces the segments before it:

```
kv/nodes/<node>.json                         each node's lease: alive until, address
kv/cells/<app>/<BINDING>/owner.json          which node owns the cell, and since which write
kv/cells/<app>/<BINDING>/log/<first>-<last>-<epoch>
kv/cells/<app>/<BINDING>/snap/<write>-<epoch>
```

The nodes agree through the bucket alone, using conditional writes ("write only if unchanged"), so there is no database or coordinator to run:

- **Owning.** The first node to need a cell claims it by writing `owner.json` on the condition that nobody changed it meanwhile; if two try at once, one wins. Each claim gets the next *epoch* number, and `owner.json` records which writes each epoch may make.
- **Forwarding.** A node that gets a request for a cell owned by another node passes it on (`RUNTIME_PEER_*`, below), so an app can run on any node.
- **Taking over.** Every node renews its lease in the bucket every 2 seconds, for 10 seconds. A node that can't renew for 7 seconds stops answering for its cells. Once the lease has run out, the next node that needs a cell rebuilds it from the bucket and claims it with the next epoch. Anything the old node uploads afterwards carries the old epoch and is ignored. A crashed node's stores come back in about 10 seconds, with every acknowledged write.
- **Moving.** A cell unused for 5 minutes (`RUNTIME_KV_RELEASE`) is let go, its writes all in the bucket, and moves to the next node that needs it, usually where its app now runs. A node that stops cleanly lets go of all of them.

The bucket must support conditional writes (`If-None-Match` and `If-Match` on PUT): RustFS (tested here), Cloudflare R2 and AWS S3 do; Hetzner Object Storage does not. `cargo test -p store --test s3_conditional -- --ignored` checks yours. A directory bucket works for a single node.

| Variable | Default | |
|---|---|---|
| `RUNTIME_KV_BUCKET` | `RUNTIME_BUCKET`, else `RUNTIME_DATA/bucket` | where kv data goes |
| `RUNTIME_KV_DURABILITY` | `bucket` | `local`: a write counts once it is on this node's disk, and reaches the bucket moments later. A node that dies along with its disk loses its last writes |
| `RUNTIME_KV_RELEASE` | `300` | seconds before an unused cell is let go |
| `RUNTIME_KV_WRITE_LIMIT` | `30000` | writes per app per calendar month (UTC); `none` for no limit |
| `RUNTIME_PEER_LISTEN` | off | where this node takes requests forwarded by other nodes, like `0.0.0.0:8091` |
| `RUNTIME_PEER_URL` | `http://<RUNTIME_PEER_LISTEN>` | how other nodes reach it (needed when listening on `0.0.0.0`) |
| `RUNTIME_PEER_TOKEN` | | the same secret on every node; forwarded requests carry it |

Forwarded requests are plain HTTP: keep the peer port on a private network or VPN. A node's id is kept in `RUNTIME_DATA/node-id`. Not yet: copies on a second node (so writes don't wait for the bucket), and moving busy cells to balance load.

## Durable objects

A durable object is a piece of the app with its own storage, like one chat room or one counter, that runs on exactly one node at a time. Two requests can't both read 41 and write 42: counts are exact without locks. Declare a namespace and register its class:

```toml
[[durable_objects]]
binding = "COUNTERS"
```

```dart
class Counter extends DurableObject {
  Counter(super.state);

  @override
  ObjectResponse fetch(ObjectRequest request) {
    final n = (storage.get<int>('n') ?? 0) + 1;   // storage is in memory: no await
    storage.put('n', n);                          // saved before the response leaves
    return ObjectResponse.json({'count': n});
  }
}

void main() async {
  DurableObjects.register('COUNTERS', Counter.new);
  // ...start the server as usual; then, from any handler:
  final res = await DurableObjectNamespace('COUNTERS').getByName('room-1').fetch('/inc', method: 'POST');
}
```

- **Storage:** each object is a kv cell (`kv/cells/<app>/<BINDING>.<id>/`), so it has the same owner, epochs, log, snapshots, takeover and monthly write limit as a KV store. `getByName` derives the id from the name (SHA-256), so a name reaches the same object from every node.
- **Code runs on the owner:** a call goes to the app's node, which forwards it (at most once) to the owner node. That node starts the app if needed and delivers the request on the app's object socket (`DOD_OBJECT_SOCKET`), served by `dod_platform`.
- **Synchronous storage:** an activation loads the object's data into memory, so `get`/`put` never wait, and a read and the write after it can't be interleaved with another request. Each turn's writes are saved as one atomic batch. While one batch is on its way, later ones join the next (one busy counter: about 4,300 exact increments per second through a shelf app with the local RustFS).
- **Output gate:** the response waits until the object's writes are saved. `state.blockConcurrencyWhile` holds other requests across `await`s.
- **Fencing:** each delivery names the cell's epoch. Saves from an older activation get 409, and the SDK drops that instance; the next request starts the object again from its storage.
- **Locally** (`dart run`), objects run in the process with storage in memory. Example: `examples/shelf_do` (a counter and a guestbook per name).
- **Alarms:** `storage.setAlarm(time)` wakes the object at that time (its `alarm()` handler), even if the app sleeps, the object moves or its node stops. The alarm is in the object's log, and before `setAlarm` is acknowledged a wake entry is written to the bucket (`kv/alarms/<app>@<BINDING>@<id>@<time>`). Each node keeps timers for the alarms it knows and lists the wake entries once a minute, so an alarm whose node died fires on another. The owner fires it once, and a failing handler is retried with backoff, up to 6 times.
- **Not yet:** objects larger than memory (an activation loads the whole object).

## WebSockets

The node passes WebSocket upgrades through. An app that serves a socket itself (`dart:io`'s `WebSocketTransformer`, shelf_web_socket) just works. The socket lives in the app, so the app stays awake while it is open.

For many quiet connections (chat, notifications, live documents), hand the socket to a durable object instead. The **node** then holds it, and the app sleeps between messages (hibernation):

```dart
// In the app: answer the upgrade by naming the object (any status).
router.get('/chat/<room>', (Request r, String room) =>
    Response(200, headers: rooms.getByName(room).webSocketHandoff()));

// In the object:
class Room extends DurableObject {
  Room(super.state);

  @override
  ObjectResponse fetch(ObjectRequest r) =>
      state.acceptWebSocket(r, tags: ['user:${r.uri.queryParameters['user']}'], attachment: {'joined': '...'});

  @override
  void webSocketMessage(HibernatableWebSocket ws, Object message) {
    for (final other in state.getWebSockets()) {
      other.send('$message');
    }
  }
}
```

- **Hibernation is the default** for object sockets. The runner on the object's owner node holds each connection, answers pings without waking anything, and for each message or close starts the app if it's asleep and calls `webSocketMessage` / `webSocketClose`. Measured on an M4 Mac: 1,000 open sockets added about 18 MB to the runner (about 18 KB each) with the app asleep, and a message after the app slept reached all 1,000 in 38 ms, including the app's start.
- **What persists:** a socket's tags and a small attachment (`serializeAttachment`, at most 2 KB) are kept by the runner, so a woken object finds its sockets with `getWebSockets()`. Messages the object sends leave after its writes are saved (the output gate).
- **Several nodes:** the socket is held on the object's owner node. A browser connected to another node is relayed there over the peer link.
- **When sockets close:** if the object moves (its node crashes, fences itself, or is drained), its sockets close with 1012 and clients reconnect. A node shutting down closes them with 1001. They stay open across app restarts and deploys, since the runner holds them, and a cell with open sockets is never let go for being idle.
- **Limits:** 1 MB per message, 10 tags of up to 256 bytes per socket, 100,000 object sockets per node.
- **Locally** (`dart run`), alarms run on timers in the process. WebSockets to objects need a node.
- Example: `examples/shelf_do` (`/chat/<room>?user=ada` over WebSocket, `POST /remind/<name>?in=5` for an alarm).

## Deploying with `dod`

Serving `apps/` is for development. To deploy, point the node at a **bucket** and upload builds with `dod`, a separate CLI. `dod` always goes through the deploy service (`api`, below): you need an account and `dod login`, and every app belongs to a team. The service holds the bucket's keys, so users only get a token.

Locally the bucket is [RustFS](https://github.com/rustfs/rustfs), an S3-compatible object store, in a container:

```sh
cp .env.example .env                  # once: bucket, S3 endpoint, credentials (set a real secret)
docker compose up -d                  # RustFS: S3 API on 127.0.0.1:9000, console on 127.0.0.1:9001
./run.sh                              # a node serving the bucket (reads .env)
./target/release/api                  # the deploy service (see below for the first account)

cargo install --path crates/cli       # puts dod on PATH (with asdf, then: asdf reshim rust)
dod login                             # opens the browser to sign in

cd examples/shelf_hello && dod deploy # build this Dart project, upload it, make it live
dod deploy examples/hello --name greet
dod deploy --settings prod.toml       # limits/env; default: app.toml in the project
dod deploy apps/hello.aot             # an already built snapshot (name: hello)
dod build                             # build only: .dart_tool/dod/<name>.aot
dod apps                              # live version of each app
dod versions hello                    # every version, * = live
dod rollback hello [VERSION]          # the previous version, or a given one (a prefix is enough)
dod remove hello                      # take it offline; versions stay for rollback
```

`.env` holds this machine's settings and credentials: `RUNTIME_BUCKET=s3://apps`, `S3_ENDPOINT`, `AWS_REGION`, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`. `dod`, the runtime and `docker compose` all read it (compose gives the same key pair to RustFS as its admin login, which is also the console login). Variables set in the shell win. Apps never see any of it: their environment is cleared. The same settings work for Cloudflare R2, MinIO or AWS S3 by changing `S3_ENDPOINT` and the keys. `RUNTIME_BUCKET` can also be a directory (or `file://...`), for tests or offline use.

`dod deploy` in a project folder compiles it the way `build.sh` does (`pub get`, AOT kernel, `gen_snapshot`; about 1–2 s for the examples) into `.dart_tool/dod/<name>.aot`. The app name is `name` in `pubspec.yaml`, the entry point `bin/server.dart` (or `bin/main.dart`, `bin/<name>.dart`, `--entry`). It compiles with `DART_SDK`, else the repo's `.cache/dart-sdk`, else the `dart` on PATH. A snapshot only runs on the Dart version and platform it was built with, so each version records both, and a node refuses one that doesn't match (`built for macos-arm64, this node is linux-x64`) instead of crashing. Builds are reproducible: unchanged code gives the same build, and nothing is uploaded.

What happens:

- A deploy stores the build once by its SHA-256 (`builds/<sha>.aot`), writes the version (build + settings) to `apps/<name>/versions/<v>.json`, then replaces `apps/<name>/current.json`. That last write is the switch. Deploying the same build again uploads nothing.
- The node keeps every app's live version in memory; requests never touch the bucket. A new app is served without a restart.
- **How a node hears about deploys:** with a deploy service (`RUNTIME_API` and `RUNTIME_NODE_TOKEN`), the node keeps one request open to it (`GET /v1/node/changes`, held up to 25 s). Every deploy, rollback, removal and env change goes through the service, so it answers at once with the apps that changed, and the node reads only their `current.json`. That's one bucket read per change, and the new version is live within milliseconds. As a safety net the node re-reads the whole bucket every 5 minutes, and every 30 s while the service can't be reached. Without a deploy service, it re-reads the whole bucket every `RUNTIME_DEPLOY_POLL`.
- **Why it matters for R2 or S3:** a whole-bucket read is one listing plus one read per app, and each is a billed request. Every second with 100 apps that's about 260 million requests a month (about $97 on R2). Waiting for changes stays inside R2's free allowance.
- When a running app's version changes, the node stops sending it new requests, lets the ones in flight finish, stops it, and starts the new version (in the test below: 3 ms to drain and stop, 22–29 ms to start). Requests that arrive meanwhile wait for the new process instead of failing. A removed app is stopped the same way.
- **Builds live on the node's disk** in `RUNTIME_CACHE`, named by hash. As soon as the node hears of a deploy, it downloads the new build and checks its SHA-256 (a build changed in the bucket is refused). So the first request after a deploy doesn't wait for a download, and no cold start reads the bucket: the node already knows each app's live version. A cold start only downloads when the build isn't there yet (for example, right after the node starts, or an app it hasn't seen). Measured with RustFS: 75 ms with a download, 41 ms from disk.
- **The cache cleans itself:** once an hour it removes builds that aren't live and weren't used for 7 days (a rollback to one downloads it again), and leftover partial downloads. Live builds are always kept.
- If the bucket server is down, running apps keep serving their last known version and the node logs one warning, then one line when it's back. A node can also start before the bucket exists (it's created on the first `dod deploy`).
- `dod deploy` refuses a file that isn't an AOT snapshot, bad app names, and invalid settings (unknown keys, reserved env vars), before uploading anything. `dod versions` shows settings keys but never env values.

Tested on this Mac with the sandbox on, against the RustFS container: deploying a new version while 64 connections kept requesting the app gave 409,125 responses, all 200, at 102k req/s.

### The deploy service

`api` (in `crates/api`) is what `dod` talks to once you've signed in:
- It holds the bucket's keys; users get tokens.
- It checks who may deploy what: apps belong to teams, and a team can deploy only builds it uploaded itself.
- It checks every upload's SHA-256, size and format before it reaches the bucket.
- It runs one deploy at a time per app, and keeps an audit log.

Nodes don't change: they keep reading the bucket.

```sh
cargo build --release -p api
./target/release/api user add you@example.com --admin   # on the server: the first admin; prints a link to set a password
./target/release/api user password you@example.com      # or set it here (typed without echo, or from stdin)
./target/release/api app adopt you                      # give a team the apps already in the bucket with no owner
./target/release/api                                    # serve on API_ADDR (127.0.0.1:8100); docs at /docs

dod login --api http://127.0.0.1:8100   # opens the browser: sign in, allow access, done
dod whoami                              # you, your teams, and what this token may do
dod logout                              # revokes this machine's token
dod user add bob@example.com            # admins: add an account; prints a link for bob to set a password
dod user invite bob@example.com         # a new link (forgotten password, or the first expired)
dod team create acme                    # a team; you're its owner
dod team add acme bob@example.com       # add a member (--owner to let them manage members)
dod deploy --team acme                  # a new app goes to a team (default: your only team)
dod history hello                       # who deployed, rolled back or removed it
dod token create ci --expires 90        # a token for CI: DOD_API=... DOD_TOKEN=... dod deploy
dod token list / dod token revoke 3
dod logout
```

#### Env and secrets

`app.toml` keeps the limits and plain settings that belong with the code. Use `dod env` for anything secret. Values are encrypted, nobody can read them back (admins included), and only the running app sees them:

```sh
dod env set DB_PASSWORD             # asks for the value without echo (stays out of shell history)
dod env set LOG_LEVEL=debug API_URL=https://x   # several at once: one restart
dod env list                        # names, who set them and when; never values
dod env unset LOG_LEVEL
```

In a project folder these use the app from `pubspec.yaml`; elsewhere pass `--app <name>`. You can set env before the first deploy (that gives the name to your team, like a deploy). In the app they're ordinary env vars (`Platform.environment['DB_PASSWORD']`). A `dod env` value wins over the same name in `app.toml`'s `[env]`.

How it works:
- **Storage:** each value is encrypted with AES-256-GCM under a per-app key, and that key is encrypted with the service's master key (`API_SECRET_KEY`, or a key file made on first start). Each ciphertext is tied to its app and name, so rows can't be swapped around in the database. A copy of the database alone reveals nothing. **Back up the key file**: without it the secrets can't be read.
- **The bucket never holds values.** A change bumps the app's secrets revision, and only that number goes into `current.json`. Nodes hear about the new revision at once (or on their next check without a deploy service), let requests in progress finish, and restart the app on the same build with the new values (about 30 ms). Rollbacks don't roll secrets back.
- **Getting the values to the app:** when a node starts an app that has secrets, it fetches them from the service with its node token. The values stay in memory and are never written to disk or logs. If the service is down, running apps keep going, and a new start fails with a clear error.
- **Node tokens** (`dodn_...`) come from `api node add <name>` on the server, or `dod node add <name>` as an admin. They can only fetch env, and user tokens can't fetch env. Revoke one with `dod node remove <name>`.

| On the node | |
|---|---|
| `RUNTIME_API` | the deploy service, e.g. `https://deploy.example.com` |
| `RUNTIME_NODE_TOKEN` | this node's token |

Limits: someone who can deploy an app can still deploy code that prints its env, so write-only protects against accidents (screenshots, CLI output, logs), not against your own team. Root on the API server can read the master key, and root on a node can read process memory.

`dod apps`, `versions`, `rollback` and `remove` work the same as before. With the service, they only show and change your teams' apps.

#### Signing in

`dod login` works like `wrangler login`:

```
$ dod login
Opened a browser to sign in. If it didn't open, visit:
  https://deploy.example.com/oauth/authorize?...
Waiting for you to allow access…

Successfully logged in as bob@example.com on https://deploy.example.com
Permissions: apps:read, apps:deploy, env:write, teams:write, tokens:write
```

What happens:
1. **Sign in:** you sign in on the service's page with your email and password. The password is set from the invite link and is stored as an Argon2id hash. The CLI never sees it.
2. **Consent:** a page shows which machine is asking ("dod on bobs-laptop") and what it will be able to do. You click **Allow** or **Deny**.
3. **The token:** the browser goes back to `dod` on a random port at `127.0.0.1` with a one-time code. `dod` exchanges the code for a token named after the machine, and only gets the permissions you approved.

This is OAuth 2 with PKCE and a loopback redirect, which is what `gh`, `gcloud` and Wrangler use. Why it's safe:
- **The code is useless on its own:** it only works with a secret that never leaves `dod`, and only once.
- **The redirect can't leave the machine:** it can only go to `127.0.0.1`.
- **The pages are hardened:** they can't be framed, their forms carry a CSRF token, and the session cookie is `HttpOnly` and `SameSite`.

**Scopes:** every token has scopes, and every route checks the one it needs. A token that lacks one gets a clear error naming it.

| Scope | Allows |
|---|---|
| `apps:read` | apps, versions, history, env names |
| `apps:deploy` | upload, deploy, roll back, remove |
| `env:write` | `dod env set` / `unset` |
| `teams:write` | create teams, manage members |
| `tokens:write` | create and revoke tokens |
| `admin` | accounts and nodes (only offered to admins) |

**Inviting people** (invite-only): an admin's token with the `admin` scope creates the account, and the response has the link to send them:

```sh
curl -X POST https://deploy.example.com/v1/users \
  -H "authorization: Bearer $DOD_TOKEN" -H 'content-type: application/json' \
  -d '{"email": "bob@example.com"}'
# {"user": {...}, "team": "bob", "setup_url": "https://.../setup?code=...", "token": "dod_..."}
```

`setup_url` opens the console's page to set a password (it works once, for 7 days). `POST /v1/users/{email}/invite` makes a new link. `dod user add` does the same from the CLI.

**The console** (`web/apps/console`) signs in with email and password and shows only your teams' apps: versions and roll back, env & secrets, and tokens. It uses a session cookie (HttpOnly, SameSite=Lax, 12 hours) for the API at the same origin. A request that changes something must also carry the `x-dod-console` header, which another site can't send (the API allows no cross-origin requests). Serve the console and the API at one origin: `/v1/*` and `/oauth/*` go to the API, everything else to the console. Set `API_PUBLIC_URL` to that origin, so invite links open the console's `/setup` page and `dod login` signs in on the console's `/login` page. In development, `pnpm dev` in `web/apps/console` does this on port 3000 (`API_URL` is the API).

**Other ways to sign in:**
- **No browser on the machine** (SSH, CI): `dod login --token dod_…`, `--paste`, or `DOD_API` and `DOD_TOKEN`.
- **A narrower token**, for example for CI: `POST /v1/tokens` with `"scopes": "apps:read apps:deploy"`. A token can never have more scopes than the token that made it.

How it works:
- **Accounts:** an admin adds each account. It gets a personal team and an invite link (good for 7 days) to set a password. The first admin is added on the server with `api user add`, which also prints a token for a machine without a browser.
- **Your apps:** lists (`dod apps`, the console) show your teams' apps only, admins included. Admins can still open any app by name.
- **Tokens:** a token is `dod_` and 48 hex digits. Only its SHA-256 is stored, and the list shows just the first characters. `dod login` saves it in `~/.config/dod/config.toml`, readable only by you.
- **Who can do what:** teams own apps. Members deploy, roll back and remove. Owners also manage members, and the last owner can't leave. Admins act as owners of every team.
- **Claiming a name:** the first deploy of a name gives it to that team. A name already in the bucket with no owner can only be claimed by an admin, or given to a team with `api app adopt`.
- **What gets refused:**
  - a wrong hash or size
  - a file that isn't an AOT snapshot
  - a build over `API_MAX_BUILD`
  - another team's build, even if you know its hash
  - invalid settings
- **What's hidden:** versions show env variable names, never their values. Errors from the bucket or the database are logged on the server and come back to the client as a short message.
- **API reference:** the OpenAPI document is generated from the handlers. It's served at `/openapi.json`, with reference docs at `/docs`, and `api openapi` prints it.

| Var | Default | |
|---|---|---|
| `API_ADDR` | `127.0.0.1:8100` | where it listens; put it behind HTTPS (a reverse proxy) before exposing it |
| `API_PUBLIC_URL` | `http://<API_ADDR>` | the address people use (`https://deploy.example.com`): used in invite links, and makes cookies `Secure` |
| `DATABASE_URL` | `sqlite://.data/api.db?mode=rwc` | accounts, teams, tokens, audit log |
| `RUNTIME_BUCKET` and the S3 settings | from `.env` | the bucket the nodes serve |
| `API_MAX_BUILD` | `256MB` | largest build upload |
| `API_TMP` | system temp dir | where uploads are staged |
| `API_SECRET_KEY` | none | the master key for secrets, 64 hex digits (`openssl rand -hex 32`) |
| `API_SECRET_KEY_FILE` | `.data/secret.key` | used when `API_SECRET_KEY` isn't set; created on first start (back it up) |

Not done yet: compare-and-swap for two deploys of one app at the same moment, cleaning old builds from the cache, and moving a busy app without a short pause (that needs several instances per app).

## Settings (env vars)

| Var | Default |
|---|---|
| `RUNTIME_PORT` | `8080` (on 127.0.0.1 and ::1) |
| `RUNTIME_LISTEN` | one exact address instead, e.g. `0.0.0.0:8080` |
| `RUNTIME_PUBLIC_URL` | `http://{app}.localhost:<RUNTIME_PORT>`: where apps are reached from outside, e.g. `https://{app}.dod.run`. Each app gets its own address in `APP_URL`, `APP_HOST`, `APP_PUBLIC_PORT` and `APP_SCHEME` |
| `RUNTIME_APPS` | `./apps` (when no bucket is set) |
| `RUNTIME_BUCKET` | none; `s3://<bucket>` (with `S3_ENDPOINT` and `AWS_*` keys), a directory or `file://`: serve apps deployed with `dod` instead of `apps/` |
| `RUNTIME_DATA` | `./.data/node`: this node's copy of the kv stores and durable objects it owns, and its id |
| `RUNTIME_CACHE` | `./.cache/builds`: local copies of builds from the bucket (unused ones are removed after 7 days) |
| `RUNTIME_DEPLOY_POLL` | 1 s: how often the whole bucket is re-read for deploys, only on a node without a deploy service (with `RUNTIME_API`, the service tells the node) |
| `RUNTIME_AOT_BIN` | `$DART_SDK/bin/dartaotruntime` (set by `run.sh`) |
| `RUNTIME_IDLE_TIMEOUT` | 20 s: how long an app runs without requests before it stops; an app can set its own `idle_timeout` |
| `RUNTIME_APPS_MEMORY` | `75%` of the machine's memory; or a size like `6GB`, or `none`: how much all apps together may use. Over it, idle apps stop before their timeout, the least recently used first |
| `RUNTIME_STARTUP_TIMEOUT` | 10 s |
| `RUNTIME_REQUEST_TIMEOUT` | 30 s |
| `RUNTIME_STOP_GRACE` | 5 s (SIGTERM, then SIGKILL) |
| `RUNTIME_STATS_INTERVAL` | 5 s |
| `RUNTIME_REQ_LOG` | `all`; or `errors` (status >= 400 only), `off` |
| `RUNTIME_POOL_MAX_IDLE` | 256 spare kept-alive connections per app process |
| `RUNTIME_SANDBOX` | `auto` (best available); `required` (refuse to start without one); `none` |
| `RUNTIME_MEMORY` | `512MB` per app; `none` |
| `RUNTIME_CPU` | none; e.g. `0.5` cores (Linux cgroups) |
| `RUNTIME_OPEN_FILES` | 4096 |
| `RUNTIME_PROCESSES` | 512 processes + threads (Linux cgroups) |
| `RUNTIME_NETWORK` | `true`: apps may connect out |
| `RUNTIME_SUBPROCESS` | `false`: apps may not run other programs |
| `RUNTIME_CGROUP` | Linux: the cgroup v2 directory to manage; default: the runtime's own |

## Isolation and limits

Each app runs confined. Defaults come from the `RUNTIME_*` settings above, and `apps/<name>.toml` overrides them per app. The file is read at each start, so edits apply on the next cold start:

```toml
memory = "256MB"     # or "none"
cpu = 0.5            # cores
open_files = 1024
processes = 32
network = true       # outbound connections (Postgres, APIs)
subprocess = false   # running other programs
idle_timeout = 120   # seconds without requests before it stops, 5 to 600
                     # (default RUNTIME_IDLE_TIMEOUT); for apps with a costly warm-up

[env]                # the app's own environment
DATABASE_URL = "postgres://..."

[[kv]]               # a key-value store (see Storing data)
binding = "CACHE"
```

Sections (`[env]`, `[[kv]]`) go after the plain keys: in TOML, a key written after a section header belongs to that section, so `idle_timeout` below `[[kv]]` is read as a field of the store and refused.

On every platform:
- **Clean environment.** The app gets only `APP_SOCKET` (or `PORT`), `DOD_PLATFORM_SOCKET`, `DOD_OBJECT_SOCKET`, `APP_NAME`, `APP_URL`, `APP_HOST`, `APP_PUBLIC_PORT`, `APP_SCHEME`, `HOME`, `TMPDIR`, `PATH`, `RUST_HTTP_LIB` and its own `[env]`, never the runtime's environment.
- **Private directory.** Its working directory, `HOME` and `TMPDIR` are a fresh private folder, removed when the process stops.
- **Limits** on open files (`RLIMIT_NOFILE`), and no core dumps.
- **Memory limit.** An app over its memory limit is killed and restarts on the next request (`limit` in the log).
- **Shared memory budget.** When all apps together go over `RUNTIME_APPS_MEMORY`, or a cold start would take them over it, idle apps stop early, the least recently used first: `stop  hello  pid 79546, idle 3s, stopped early to make room for shop: apps would use 46.6MB of their 35.0MB memory`. An app idle for less than a second, or with requests in flight, is never stopped this way. A start isn't refused when nothing can stop; it is logged as a warning.

The sandbox adds:

| | macOS (`sandbox-exec`) | Linux (bubblewrap + cgroup v2) |
|---|---|---|
| Your files, other apps' files | blocked (can't read home folders or temp dirs) | not mounted; filesystem read-only |
| Other apps' sockets | blocked | not visible |
| Writing | only its own directory | only its own directory and `/tmp` |
| Running programs | blocked unless `subprocess = true` | no programs mounted unless `subprocess = true`; `processes` limit |
| `network = false` | outbound connections blocked | own network namespace |
| Memory | watchdog every 500 ms | kernel limit (`memory.max`, no swap) |
| CPU | not limited | `cpu.max` |

On Linux, the runtime needs bubblewrap (`apt install bubblewrap`) and a cgroup it may manage. Running it under systemd with `Delegate=yes`, or in its own container cgroup, is enough. Without either, the banner says what's missing, and memory falls back to the watchdog.

Not yet: a seccomp filter (on Linux, a program the app writes into its own directory could still run), a separate user per app, and disk and bandwidth quotas. `examples/probe` is a test app that tries each blocked action.

## Log format

Every line is `time  event  app  message`. Events: `info`, `start`, `stop`, `req`, `out`/`err` (app stdout/stderr), `crash`, `stats`.

```
07:15:45  start  hello     pid 97158, ready in 66ms
07:15:45  req    hello     200  GET /a  66ms  cpu <1ms  mem 14.2MB (+0.1MB)  (cold start)
07:20:20  req    busy      200  GET /?ms=500&mb=20  507ms  cpu 504ms (99%)  mem 83.8MB (+19.4MB)
07:15:45  req    nope      404  GET /  0.1ms  (no such .aot)
07:15:47  crash  hello     pid 97158 exited unexpectedly (signal: 9 (SIGKILL))
07:15:47  req    busy      200  GET /?ms=200  1200ms  cpu/mem n/a (overlapped other requests)
07:15:48  stats  -         2 apps running | 7.3 req/s | total cpu 100.5% (10.1% of 10 cores) mem 38.6MB | runtime cpu 0.0% mem 9.4MB
                              busy      pid 97248   up     2s  cpu  100.5%  mem   15.0MB  reqs 21       (4.2/s)  conns 6    serving 1
                              hello     pid 97395   up     1s  cpu    0.0%  mem   14.2MB  reqs 3        (0.6/s)  conns 1    idle, stops in 3s  crashes 1
07:15:52  stop   hello     pid 97395, idle 5s, ran 5s, stopped in 3.5ms
```

A `req` line is written when the response body has been fully sent. It shows wall time, the CPU time the app process used during the request (and % of one core), and the app's memory after the request (with the change). CPU and memory are measured only for a request that ran alone in its process; when requests overlap they can't be separated, so the line says `cpu/mem n/a (overlapped other requests)` (and skips the measuring, which keeps busy apps fast).

Log lines are written by a background thread in batches. If the output can't keep up (a slow terminal under heavy load), lines are dropped and a `warn` line says how many; use `RUNTIME_REQ_LOG=errors` or `off` then.

Stats print only while an app is running, plus one line when the last one stops. CPU % is per core (100% = one full core). "total" = the runtime + all app processes. `req/s` is since the previous stats line; `conns` is the open connections to that process (in use and spare).

## Code

The repo root is a Cargo workspace with four crates; binaries go to `target/release/`:

- `crates/runtime/`: the node, split into config, telemetry, catalog, launcher, upstream, apps, proxy and node.
- `crates/store/`: the bucket format, shared by the node and the CLI: the blob store, the layout (builds, versions, live version) and the app settings format.
- `crates/cli/`: `dod`, the CLI. It depends only on `store`, not on the node.
- `crates/api/`: the deploy service: axum, SeaORM (SQLite), OpenAPI from utoipa. Each feature (`users`, `tokens`, `teams`, `apps`) has handlers (HTTP), a service (rules and permissions) and a repo (queries). Its tests run the whole router against an in-memory database and a directory bucket.
- `web/`: the landing page and the control panel. It uses TanStack Start, a shadcn/ui design system, and an API client that Orval generates from `crates/api`'s OpenAPI document. See [web/README.md](web/README.md).

 [crates/runtime/ARCHITECTURE.md](crates/runtime/ARCHITECTURE.md) shows how a request flows, the rules that keep it correct, and where planned features (load shedding, several instances, deploys, isolation, several nodes) plug in. Run the unit tests with `cargo test --workspace`.

## Performance

How a request goes through the runtime:

- **No locks on the hot path.** The app's state is one atomic: requests in flight plus a "closed" bit. A request enters with one atomic add; the reaper stops an idle app with a compare-and-swap that fails while any request is in flight. The running process is read lock-free (`arc-swap`). Starting, crash handling and stopping go through a per-app lock.
- **Connections stay open.** Each client connection keeps its last connection to the app and reuses it for its next request, so steady traffic never touches a shared pool. Spare connections go to a per-process pool (dropped after 20 s idle, before the app closes them at 30 s). A connection is reused only after its response was read to the end.
- **Each client connection caches its app**, so the apps map isn't locked per request.
- **Logging is off the request path.** Lines go into a lock-free queue; one thread writes them in batches. If output can't keep up, lines are dropped and counted, not buffered without limit.
- **Request CPU and memory** are measured only for requests that ran alone, with one OS call (`proc_pid_rusage` on macOS, `/proc/<pid>/schedstat` and `statm` on Linux).
- mimalloc, LTO, `TCP_NODELAY`.

`hello`, 256 concurrent connections, 10-core Mac, load generator (`oha`) on the same machine, every request logged:

| | first version | now |
|---|---|---|
| rust_http app | 19,100 req/s, p99 5.7 ms | 142,000 req/s, p99 4.2 ms |
| rust_http app, 64 connections | 19,100 req/s, p99 5.7 ms | 136,700 req/s, p99 0.9 ms |
| dart:io app | 17,500 req/s | 84,300 req/s |
| runtime CPU per request | ~100 µs | ~20 µs |

For comparison, `oha` straight to the rust_http app over TCP (no runtime) does 161,000 req/s, so on this machine the runtime costs about 10%, and the rest of the limit is TCP loopback and the load generator. A dart:io app is faster behind the runtime (84k) than serving TCP itself (72k), because the runtime talks to it over a Unix socket.
