# Storing data (KV)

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

- **Limits:** keys are 1 to 512 bytes (but not `.` or `..`), values up to 1 MB, and expiry (`ttl`) is 1 second to 100 years. Up to 1,000 keys per list page.
- **In the console:** the KV page lists the stores of all your apps (keys, size, writes, which node serves each); open one to browse its keys, read values and [change them](#changing-data-from-outside). The Durable objects page lists the namespaces, with their open WebSockets (reported by the nodes) and waiting alarms (from the wake entries). An app's Resources tab shows its writes this month against the limit, what it uses, and how many sockets it serves itself, which keep it awake. The deploy service reads them from the bucket, so it works while the app is asleep.
- **Writes per month:** each app may make 30,000 writes (puts and deletes, over all its stores) per calendar month, UTC. After that, writes get 429 until the 1st, and reads keep working. Writes are what cost bucket requests; reads come from the node's disk and are free. `RUNTIME_KV_WRITE_LIMIT` changes it (`none`: no limit). The count is kept with each store, so it survives restarts and moves between nodes. An admin can also limit the writes and the stored data of [a whole team](accounts.md#team-quotas).
- **Stored data:** a store holds up to 256 MB of keys and values, and an app up to 1 GB over all its stores, objects and queues (counted by the node that runs it). A write that goes over gets 507; deletes and reads keep working. `RUNTIME_KV_STORE_MAX_MB` and `RUNTIME_KV_APP_MAX_MB` change it. A node has a whole store in memory for a moment when it makes a snapshot or takes the store over, so allow no more than its memory can take.
- **Durable:** a write is in the bucket before `put` returns, so no acknowledged write is lost if the node dies, disk and all. Writes waiting at the same time go up together, so they add up: through a shelf app on an M4 Mac with the local RustFS, one connection writes in about 5 ms, 32 connections about 6,000 writes per second, 128 about 12,000; reads come from the node's disk, about 24,000 per second.
- **Always current:** one node answers for each store, so a read always sees the latest write, from any node.
- **Private:** each app reaches its stores on its own Unix socket (`DOD_PLATFORM_SOCKET`, in its private directory). The node knows whose socket it is, so there are no credentials to leak, and an app can't reach another app's data, or a binding its settings don't declare. An app that is taken offline keeps its data, and its alarms and queues wait. To delete it, use `dod erase <app>` or **Delete data** in the app's settings, while the app is offline.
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

## Changing data from outside

Open a store on the console's KV page to add, edit and delete keys, and to export or import all of it. Or use `dod`, after `dod login --data`:

```sh
dod kv list                                 # the app's stores
dod kv list CACHE --prefix user:            # keys
dod kv get CACHE user:1                     # the value, as it is
dod kv set CACHE user:1 '{"name": "Ada"}' --ttl 3600
dod kv set CACHE logo --file logo.png       # or from stdin
dod kv delete CACHE user:1
dod kv export CACHE > cache.jsonl
dod kv import CACHE cache.jsonl             # keys that aren't in the file stay
```

They work on the app of the project in this folder; `--app <name>` picks another.

- **An export** is one key per line, as JSON: `{"key": "user:1", "value": "Ada", "expires_at": 1796083199000}`. A value that isn't text has `base64` instead of `value`. It isn't a snapshot of one moment: keys that change meanwhile may be in it as they were or as they are.
- **An import isn't all or nothing.** If it stops halfway, the keys before that are written; run it again.
- **These writes count as the app's own,** with its limits. The app can keep running or sleep.
- **A node does the work,** so one must be online, and not paused. Nodes of a version from before this can't: update them. When the answer says that a change may or may not have been made, look before you repeat it.
- **Who may:** everyone in the app's team, in the console. A token needs the `data:write` scope to change keys, `data:read` to read them. The [audit log](accounts.md#audit-log) says who changed which store and when, not which keys, since their names can hold visitors' data.

In the API: `GET` and `PUT /v1/apps/{app}/kv/{store}/entries`, and `DELETE /v1/apps/{app}/kv/{store}/value?key=`.

## Where the data is

Each store (one app's binding) is a **cell**: a [redb](https://www.redb.org) file on the node that owns it, in `RUNTIME_DATA/cells/`, plus its history in the bucket. The node serves reads from its file. Every commit is also uploaded as a log segment, and now and then a snapshot replaces the segments before it:

```
kv/nodes/<node>.json                         each node's lease: alive until
kv/cells/<app>/<BINDING>/owner.json          which node owns the cell, and since which write
kv/cells/<app>/<BINDING>/log/<first>-<last>-<epoch>
kv/cells/<app>/<BINDING>/snap/<write>-<epoch>
```

The nodes agree through the bucket alone, using conditional writes ("write only if unchanged"), so there is no database or coordinator to run:

- **Owning.** The first node to need a cell claims it by writing `owner.json` on the condition that nobody changed it meanwhile; if two try at once, one wins. Each claim gets the next *epoch* number, and `owner.json` records which writes each epoch may make.
- **Forwarding.** A node that gets a request for a cell owned by another node passes it on, so an app can run on any node. The deploy service connects the nodes, over an encrypted link: see [how machines reach each other](install.md#how-the-machines-reach-each-other).
- **Taking over.** Every node renews its lease in the bucket every 2 seconds, for 10 seconds. A node that can't renew for 7 seconds stops answering for its cells. Once the lease has run out, the next node that needs a cell rebuilds it from the bucket and claims it with the next epoch. Anything the old node uploads afterwards carries the old epoch and is ignored. A crashed node's stores come back in about 10 seconds, with every acknowledged write.
- **Moving.** A cell unused for 5 minutes (`RUNTIME_KV_RELEASE`) is let go, its writes all in the bucket, and moves to the next node that needs it, usually where its app now runs. A node that stops cleanly lets go of all of them.

The bucket must support conditional writes (`If-None-Match` and `If-Match` on PUT): RustFS (tested here), Cloudflare R2 and AWS S3 do; Hetzner Object Storage does not. `cargo test -p store --test s3_conditional -- --ignored` checks yours. A directory bucket works for a single node.

| Variable | Default | |
|---|---|---|
| `RUNTIME_KV_BUCKET` | `RUNTIME_BUCKET`, else `RUNTIME_DATA/bucket` | where kv data goes |
| `RUNTIME_KV_DURABILITY` | `bucket` | `local`: a write counts once it is on this node's disk, and reaches the bucket moments later. A node that dies along with its disk loses its last writes |
| `RUNTIME_KV_RELEASE` | `300` | seconds before an unused cell is let go |
| `RUNTIME_KV_WRITE_LIMIT` | `30000` | writes per app per calendar month (UTC); `none` for no limit |
| `RUNTIME_KV_STORE_MAX_MB` | `256` | most data one store (or durable object, or queue) holds; `none` for no limit |
| `RUNTIME_KV_APP_MAX_MB` | `1024` | most data an app holds in all of them; `none` for no limit |
| `RUNTIME_PEER_PORT` | `8091` | where this node takes the other nodes' connections, encrypted; open only while there are others |
| `RUNTIME_PEER_ADDRESS` | found by itself | how the other nodes reach it, like `10.0.0.5` or `node.example.com:9091` |

Nodes without a deploy service can be connected by hand. All of them need these, and none then uses the encrypted link:

| Variable | Default | |
|---|---|---|
| `RUNTIME_PEER_LISTEN` | off | where this node takes requests forwarded by other nodes, like `10.0.0.5:8091` |
| `RUNTIME_PEER_URL` | `http://<RUNTIME_PEER_LISTEN>` | how other nodes reach it (needed when listening on `0.0.0.0`) |
| `RUNTIME_PEER_TOKEN` | | the same secret on every node; forwarded requests carry it |

Connected by hand, requests are plain HTTP: keep that port on a private network or VPN. A node's id is kept in `RUNTIME_DATA/node-id`. Not yet: copies on a second node (so writes don't wait for the bucket), and moving busy cells to balance load.
