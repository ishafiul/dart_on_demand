# Features

Contents: [which one](#which-one) · [KV](#kv) · [durable objects](#durable-objects) · [WebSockets](#websockets) · [cron jobs](#cron-jobs) · [queues](#queues) · [Postgres](#postgres) · [secrets](#secrets) · [static files](#static-files) · [previews](#previews) · [domains](#domains) · [versions](#versions) · [logs and numbers](#logs-and-numbers) · [teams and tokens](#teams-and-tokens)

KV, durable objects, cron handlers and queues use the `dod_platform` package. It works with any framework:

```yaml
dependencies:
  dod_platform:
    git: { url: https://github.com/ishafiul/dart_on_demand.git, path: dod_platform }
```

Handlers (`DurableObjects.register`, `CronJobs.on`, `Queues.on`) go in `main`, **before** the server starts. In Dart Frog that's `run` in a custom entrypoint, `main.dart`; in Serverpod, after `Serverpod(...)` is made.

## Which one

| Need | Use |
|---|---|
| a value by key: sessions, caches, settings | KV |
| exact counts, one shared state, a chat room | durable object |
| tables, relations, queries | Postgres |
| slow work after the answer | queue |
| work on a schedule | cron job |
| work at a time only the app knows | `CronJobs.runAt`, or an object's alarm |
| large files | an S3 bucket, with any Dart client |

## KV

```toml
[[kv]]
binding = "CACHE"
```

```dart
import 'package:dod_platform/dod_platform.dart';

final cache = Kv('CACHE');
await cache.put('user:1', 'Ada', ttl: const Duration(minutes: 10));
final name = await cache.get('user:1');          // 'Ada', or null
await cache.putJson('cart:7', {'items': [3]});
final page = await cache.list(prefix: 'user:');  // up to 1,000 keys; .cursor for more
await cache.delete('user:1');
```

A write is saved for good before `put` returns, and reads see the latest one. Keys up to 512 bytes, values up to 1 MB, 256 MB a store, and by default 30,000 writes a month for the app. **Not for counters:** two requests that read, change and write one key overwrite each other.

From outside: `kv_list`, `kv_get`, `kv_set`, `kv_delete`, `kv_export`, `kv_import`. These act on real data.

## Durable objects

An object has its own storage and runs in one place at a time, so a read and the write after it can't be interrupted:

```toml
[[durable_objects]]
binding = "COUNTERS"
```

```dart
class Counter extends DurableObject {
  Counter(super.state);

  @override
  ObjectResponse fetch(ObjectRequest request) {
    final n = (storage.get<int>('n') ?? 0) + 1;  // in memory: no await
    storage.put('n', n);                         // saved before the answer leaves
    return ObjectResponse.json({'count': n});
  }
}

// In main, before the server starts:
DurableObjects.register('COUNTERS', Counter.new);

// In a handler:
final res = await DurableObjectNamespace('COUNTERS').getByName('page-1').fetch('/inc', method: 'POST');
```

Use many small objects (one per room, user or document), not one for everything. `storage.setAlarm(time)` calls the object's `alarm()` then, also when the app sleeps.

## WebSockets

A socket the app serves itself just works, but keeps the app awake and at one copy. For many quiet connections, give them to an object: the node holds them while the app sleeps.

```dart
// The route names the object:
router.get('/chat/<room>', (Request r, String room) =>
    Response(200, headers: DurableObjectNamespace('ROOMS').getByName(room).webSocketHandoff()));

// The object:
class Room extends DurableObject {
  Room(super.state);

  @override
  ObjectResponse fetch(ObjectRequest r) => state.acceptWebSocket(r);

  @override
  void webSocketMessage(HibernatableWebSocket ws, Object message) {
    for (final other in state.getWebSockets()) {
      other.send('$message');
    }
  }
}
```

It needs the server: `dart run` can't do sockets to objects. Clients should reconnect when a socket closes.

## Cron jobs

```toml
[[cron]]
name = "cleanup"
schedule = "0 3 * * *"
timezone = "Europe/Berlin"
```

```dart
CronJobs.on('cleanup', (run) async {
  await deleteOldRows(before: run.scheduledTime);
});
```

Five fields, in **UTC** unless `timezone` names a zone: set it when the user means their local time. `run.scheduledTime` is UTC either way. Or add `path = "/jobs/cleanup"` to get a `POST` instead of a handler; check for the header `x-dod-cron`, since anyone can call the path.

A failed run is tried again, up to 6 times in all. A run can, rarely, happen twice: `run.scheduledTime` is the same both times. A run may take 15 minutes (`timeout`). To try a job now: `cron_run`, and `await CronJobs.trigger('cleanup')` in a test.

## Queues

```toml
[[queue]]
name = "emails"
dead_letter = "failed-emails"

[[queue]]
name = "failed-emails"
```

```dart
Queues.on('emails', (message) async {        // in main
  final email = message.body as Map;
  await sendEmail(email['to'], email['text']);
});

await Queue('emails').send({'to': 'ada@example.com', 'text': 'Hello'});   // in a handler
```

When the handler returns, the message is done; when it throws, it's tried again (3 more times by default), then goes to `dead_letter`, or is dropped without one. A message can, rarely, come twice: use `message.id` to make sure that work such as a payment happens once. Messages are up to 128 KB of JSON; `send` takes a `delay` of up to 7 days.

From outside: `queue_list`, `queue_messages`, `queue_retry` with `all` after fixing a bug, and `queue_pause` while a partner's API is down.

## Postgres

The node keeps logged-in connections, so a woken app doesn't pay for a new one:

```toml
[[postgres]]
binding = "DB"
```

```sh
dod env set DB        # asks for the URL: postgres://user:password@host:5432/name
```

```dart
import 'package:postgres/postgres.dart';

final db = Pool.withUrl(Platform.environment['DB']!);
```

The app gets a local URL in `DB`, never the password. Hosted databases (Neon, Supabase, RDS) take their usual connection string. A database on the server itself or its private network must be allowed by the operator (`RUNTIME_PG_ALLOW_PRIVATE=true`). Pick a database near the server: each query waits for the way there and back.

## Secrets

```sh
dod env set API_KEY                   # asks for the value
dod env set MODE=prod LEVEL=debug     # not secret: several at once, one restart
dod env list                          # names, never values
dod env unset MODE
```

Encrypted, and nobody can read them back. The app reads them with `Platform.environment` and restarts when they change. They stay as they are in a rollback. They can be set before the first deploy.

## Static files

```toml
assets = "public"
```

Files in `public/` are served by the node without waking the app: `public/index.html` at `/`, `public/css/site.css` at `/css/site.css`. Everything no file has goes to the app. Up to 25 MB a file and 100 MB in all. `_headers` and `_redirects` in that folder set headers and move addresses. `spa = true` answers unknown pages with `index.html`.

## Previews

A version at an address of its own, to try before it goes live. The app must have been deployed once.

```sh
dod deploy --preview                 # named after the git branch
dod deploy --preview pr-12 --days 30
dod env set DB=... --previews        # previews don't get the app's env
dod preview list
dod preview promote pr-12            # make it live, without building again
dod preview delete pr-12
```

It starts with empty stores and none of the app's env. `--share-data` gives it the app's own: what it changes there, it changes for the app. Its cron jobs don't run. Anyone with the address can open it.

## Domains

```sh
dod domain add www.example.com       # prints the DNS records to make
dod domain check www.example.com     # after they're made
dod domain main www.example.com      # optional: other addresses lead there
```

The user makes the records at their DNS provider: a `TXT` that proves the domain is theirs, and an `A` or `CNAME` to the server. DNS can take a while; check again rather than add again. HTTPS comes with the first visit.

## Versions

`dod versions shop`, `dod rollback shop [version]`, `dod history shop`. The newest 20 are kept. `rename` changes the name, not the address: deploy with `--name <new name>` from then on, or the project makes a new app.

Going away has three steps: `remove` takes the app offline and can be undone with `rollback`; `erase` deletes what an offline app stored; `delete` deletes an offline app for good.

## Logs and numbers

```sh
dod logs --errors                    # stderr, crashes, warnings (needs dod login --data)
dod logs --search timeout --lines 500
dod logs --follow                    # terminal only
dod stats --range 7d                 # requests, errors, speed, CPU, memory
```

`print` goes to the log. Don't print secrets or personal data.

## Teams and tokens

An app belongs to a team. `dod team create acme`, `dod team add acme bob@example.com` (Bob joins with `dod team accept acme`), `dod move shop --to acme`. Accounts are made in the console, by an admin.

`dod token create ci --expires 90 --app shop --scope "apps:read apps:deploy"` makes a token for CI. Scopes: `apps:read`, `apps:deploy`, `env:write`, `data:read`, `data:write`, `teams:write`, `tokens:write`, `admin`.
