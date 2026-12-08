# dox_hello

A [Dox](https://github.com/dartondox/dox) app on the DOD runner: a static home page and icon in `public/` (`assets = "public"` in `app.toml`: the node serves them without waking the app), JSON with a path parameter (`/hello/<name>`), and notes in the node's key-value store (`PUT /notes/<name>` with `{"text": "..."}`, `GET /notes/<name>`). No runtime SDK needed.

Dox opens its server through a binder the app can give it (`CustomServer`). `bin/server.dart` gives one that serves on the app's private Unix socket (`APP_SOCKET`) with `dart:io`, so it runs with one isolate. Dox's own native server (`dox_http_native`) isn't used: its Rust library isn't on the node.

## Deploy

Dox needs an `APP_KEY` of exactly 32 characters, or it stops at startup:

```sh
dod env set APP_KEY=$(openssl rand -hex 16)
dod deploy
```

Then, with the address `dod deploy` prints:

```sh
URL=https://...   # from dod deploy
curl $URL/hello/dart
curl -X PUT -H 'content-type: application/json' -d '{"text":"milk, eggs"}' $URL/notes/shopping
curl $URL/notes/shopping
```

## Run it alone

```sh
APP_ENV=development dart run bin/server.dart   # on PORT, default 3000
```

In development Dox only warns about a missing key, and the notes are kept in memory.
