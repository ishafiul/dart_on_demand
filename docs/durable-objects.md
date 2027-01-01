# Durable objects and WebSockets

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

- **Storage:** each object is a kv cell (`kv/cells/<app>/<BINDING>.<id>/`), so it has the same owner, epochs, log, snapshots, takeover, monthly write limit and [size limits](kv.md) as a KV store. `getByName` derives the id from the name (SHA-256), so a name reaches the same object from every node.
- **Code runs on the owner:** a call goes to the app's node, which forwards it (at most once) to the owner node. That node starts the app if needed and delivers the request on the app's object socket (`DOD_OBJECT_SOCKET`), served by `dod_platform`.
- **Synchronous storage:** an activation loads the object's data into memory, so `get`/`put` never wait, and a read and the write after it can't be interleaved with another request. Each turn's writes are saved as one atomic batch. While one batch is on its way, later ones join the next (one busy counter: about 4,300 exact increments per second through a shelf app with the local RustFS).
- **Output gate:** the response waits until the object's writes are saved. `state.blockConcurrencyWhile` holds other requests across `await`s.
- **Fencing:** each delivery names the cell's epoch. Saves from an older activation get 409, and the SDK drops that instance; the next request starts the object again from its storage.
- **Locally** (`dart run`), objects run in the process with storage in memory. Example: `examples/shelf_do` (a counter and a guestbook per name).
- **Alarms:** `storage.setAlarm(time)` wakes the object at that time (its `alarm()` handler), even if the app sleeps, the object moves or its node stops. The alarm is in the object's log, and before `setAlarm` is acknowledged a wake entry is written to the bucket (`kv/alarms/<app>@<BINDING>@<id>@<time>`). Each node keeps timers for the alarms it knows and lists the wake entries once a minute, so an alarm whose node died fires on another. The owner fires it once, and a failing handler is retried with backoff, up to 6 times. A node that stops or is paused doesn't count as a failure: another one fires the alarm.
- **Cookies:** `ObjectResponse(body, cookies: ['id=7; Path=/; HttpOnly'])` sends a `Set-Cookie` header for each, and the answer to a `fetch` has them in `cookies`. The SDK's `Response` takes them the same way.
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
- **Subprotocols:** if the browser offers some (`new WebSocket(url, ['chat.v2', 'chat.v1'])`), pick one of `r.webSocketProtocols`: `state.acceptWebSocket(r, protocol: 'chat.v2')` in the object, or `webSocketHandoff(protocol: 'chat.v2')` in the app. Browsers close the socket if none is picked.
- **What persists:** a socket's tags and a small attachment (`serializeAttachment`, at most 2 KB) are kept by the runner, so a woken object finds its sockets with `getWebSockets()`. Messages the object sends leave after its writes are saved (the output gate).
- **Several nodes:** the socket is held on the object's owner node. A browser connected to another node is relayed there over the [encrypted link between machines](install.md#how-the-machines-reach-each-other).
- **When sockets close:** if the object moves (its node crashes, fences itself, or is drained), its sockets close with 1012 and clients reconnect. A node shutting down closes them with 1001. They stay open across app restarts and deploys, since the runner holds them, and a cell with open sockets is never let go for being idle.
- **Limits:** 1 MB per message, 10 tags of up to 256 bytes per socket, 100,000 object sockets per node.
- **Locally** (`dart run`), alarms run on timers in the process. WebSockets to objects need a node.
- Example: `examples/shelf_do` (`/chat/<room>?user=ada` over WebSocket, `POST /remind/<name>?in=5` for an alarm).
