# Postgres

Apps here sleep when they're quiet, so a normal app would open a new database connection every time it wakes. That costs a TCP connection, a TLS handshake and a login: about 7 round trips, 30–60 ms to a database next door and much more to one further away. Its copies would each open their own connections too.

So the node keeps the connections instead. It holds a small pool of logged-in connections to each app's database, and the app connects to the node, locally, in about a millisecond. The pool stays warm while the app sleeps.

```mermaid
flowchart LR
    subgraph node["Node"]
        a1["shop copy 0"] -- "local socket<br/>no password" --> pool["shop's pool<br/>(warm connections)"]
        a2["shop copy 1"] --> pool
    end
    pool -- "TLS + login, once" --> pg[("Postgres")]
```

## Use it

Declare the database in the app's settings:

```toml
[[postgres]]
binding = "DB"
max_connections = 10   # optional: this app's connections on one node (1 to 100)
```

Put its real URL in a secret of the same name:

```sh
dod env set DB 'postgres://shop:password@db.example.com:5432/shop'
```

The app never sees that URL or its password. Instead it gets a local URL in `DB`, which most clients take as it is:

```dart
import 'package:postgres/postgres.dart';

final db = Pool.withUrl(Platform.environment['DB']!);
```

`examples/shelf_postgres` is a whole app.

**Hosted databases** take their connection string as the provider gives it. Neon's, for example:

```sh
dod env set DB 'postgresql://neondb_owner:...@ep-cool-name-a1b2c3.eu-central-1.aws.neon.tech/neondb?sslmode=require&channel_binding=require'
```

Neon's compute sleeps after about 5 minutes without queries, and the pool closes connections idle for `RUNTIME_PG_IDLE` (5 minutes too): after a quiet spell, the first request waits for Neon to wake up, then the pool is warm again.

## What the app gets

| Variable | Value |
|---|---|
| `DB` | `postgres://shop@/shop?host=<socket>&sslmode=disable`, for `package:postgres` |
| `DB_SOCKET` | the Unix socket in the app's private folder |
| `DB_SOCKET_DIR` | its folder, for libpq-style clients (`host=<dir>`, port 5432) |
| `DB_USER`, `DB_NAME` | the database's user and name |
| `DB_HOST`, `DB_PORT`, `DB_PASSWORD`, `DB_TCP_URL` | a loopback port and a password made for this app, for clients that can't use a Unix socket. Only with `network = true`. |

Settings values can use them as `${DB_SOCKET}` and so on. **Serverpod** 4 connects over the socket:

```toml
[[postgres]]
binding = "DB"

[env]
SERVERPOD_DATABASE_HOST = "${DB_SOCKET}"
SERVERPOD_DATABASE_IS_UNIX_SOCKET = "true"
SERVERPOD_DATABASE_NAME = "${DB_NAME}"
SERVERPOD_DATABASE_USER = "${DB_USER}"
SERVERPOD_DATABASE_REQUIRE_SSL = "false"   # local; the node uses TLS to the database
```

## How it behaves

- **Session pooling.** A connection is the app's from when it connects until it disconnects. Then the node rolls back any open transaction, runs `DISCARD ALL` (settings, prepared statements, temporary tables, listeners and advisory locks all go) and keeps it for the next connection. A connection whose state isn't known, because the app left in the middle of a query, is closed instead of reused.
- **Per app, per node.** Each app has its own pool on each node that runs it, never shared with another app, even one with the same URL. Its copies on that node share it. The database sees at most `nodes × max_connections` connections (nodes: see [`max_nodes`](isolation.md#more-machines-for-one-app)) from an app.
- **Waiting.** When all of an app's connections are in use, a new one waits up to 10 seconds (`RUNTIME_PG_WAIT`), then gets an error (`53300`) that says so.
- **Idle connections** close after 5 minutes (`RUNTIME_PG_IDLE`). One unused for 30 seconds is checked before it's lent.
- **Cancel** works: a client's cancel request (Ctrl-C in psql, a query timeout) reaches the right connection.
- **In the log:** `info  shop  postgres DB: connected to shop@db.example.com:5432/shop in 45ms (1 of 10 open)`. The password is never logged, and errors never repeat the URL.

A test on one machine, with the database in Docker: the first connection took 65 ms, and each one after that through the pool 0.4–0.6 ms. An app woken from sleep opened its database and ran its first query in 6.7 ms, against 37.6 ms connecting directly.

## Security

- **The password stays in the node.** The app gets a socket in its own private folder, which no other app can reach; that's how the node knows who's connecting. Over TCP, the password in `DB_PASSWORD` is random and only identifies the app to the node.
- **TLS to the database checks the certificate** by default (public CAs). For a private CA, as with AWS RDS, the server's admin puts its certificate file in `/etc/dod/ca` on every node (readable by the `dod` user), and the URL names it: `sslrootcert=rds.pem`. Files elsewhere are refused, since the node reads them as itself. `sslmode=require` encrypts without checking. `sslmode=disable` doesn't encrypt, for a database on a private network. `prefer` and `allow` are refused, since the node never quietly falls back to no encryption.
- **The login is bound to the TLS connection** when the database offers it (SCRAM-SHA-256-PLUS with `tls-server-end-point`, as libpq does): the node proves it logged in over the same connection whose certificate it saw, so a man in the middle with another certificate can't relay the login, even with `sslmode=require`. `channel_binding=require` makes it a must: the login fails if the database can't bind it, asks for the password in another way (it isn't sent), or lets the node in before proving that it knows the password too. `channel_binding=disable` turns it off; the default is `prefer`.
- **Only safe addresses.** The node resolves the database's host itself and refuses link-local and cloud metadata addresses (`169.254.169.254`), always. It also refuses private and loopback addresses (`10.x`, `192.168.x`, `127.0.0.1`, ...) unless `RUNTIME_PG_ALLOW_PRIVATE=true`. Without this, an app with `network = false` could reach the machine's private network through its "database".
- **One app can't use up the database:** `max_connections` caps its connections on each node. A deploy with another number applies it to the pool there is; when it's lower, connections over it close as they're given back.
- **Not supported:** replication connections, and startup `options` other than `-c name=value`.

## Settings

| Variable | Default | |
|---|---|---|
| `RUNTIME_PG_ALLOW_PRIVATE` | `false` | allow databases on private and loopback addresses (a database on the same machine or private network) |
| `RUNTIME_PG_MAX_CONNECTIONS` | 10 | connections per app and database on one node, unless the binding sets `max_connections` |
| `RUNTIME_PG_IDLE` | 300 s | idle connections close after this long |
| `RUNTIME_PG_WAIT` | 10 s | how long a connection waits when all are in use |
| `RUNTIME_PG_CA_DIR` | `/etc/dod/ca` | the folder of CA files that `sslrootcert` in a database's URL may name |
| `RUNTIME_PG_LISTEN` | `127.0.0.1:0` (a free port; the installer sets `127.0.0.1:8090`, which the apps firewall lets apps reach) | the loopback port for clients without Unix sockets; `off` for none |

Not yet: transaction pooling (one connection serving many apps' connections between transactions), MySQL, and caching query results.
