# shelf_do

A Shelf app whose state lives in [durable objects](../../docs/durable-objects.md): one object per name, each running on one node at a time with its own storage, so counts are exact however many requests arrive at once. Run alone, the objects run in the process, in memory.

**Live:** [shelf_do.craftiq.studio](https://shelf_do.craftiq.studio)

It serves its own TCP port (`listen = "port"`), so it answers once the server runs `install.sh` from this version: older installs drop an app's answers on its own port.

## Endpoints

| Method | Path | What it does |
|---|---|---|
| GET | `/` | What to try |
| GET | `/counter/<name>` | The counter: `{name, count}` |
| POST | `/counter/<name>?by=1` | Adds `by` (default 1) and returns the count |
| GET | `/guestbook/<name>` | The entries, in order |
| POST | `/guestbook/<name>` | Adds the body as an entry |
| POST | `/remind/<name>?in=5` | Sets an alarm `in` seconds away with the body as its text; it fires even while the app sleeps |
| GET | `/remind/<name>` | The pending alarm and the ones that fired |
| GET | `/chat/<room>` | Who's online and the last 20 messages |
| WebSocket | `/chat/<room>?user=<you>` | Joins the room: each message goes to everyone in it. The node holds the sockets, so the app can sleep while people stay connected |

## Try it

```sh
URL=https://shelf_do.craftiq.studio
curl -X POST "$URL/counter/demo?by=5"
curl -X POST -d 'hello from the docs' $URL/guestbook/demo
curl -X POST -d 'tea' "$URL/remind/demo?in=3"; sleep 4; curl $URL/remind/demo
websocat "wss://shelf_do.craftiq.studio/chat/lobby?user=ada"   # any WebSocket client
```

## Deploy

```sh
dod deploy examples/shelf_do
```

## Run it alone

```sh
dart run bin/server.dart   # on PORT, default 8080
```
