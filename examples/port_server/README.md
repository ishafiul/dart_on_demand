# port_server

A plain `dart:io` server that opens its own TCP port, like Serverpod or Dart Frog do. `listen = "port"` in `app.toml` tells the runtime to give it a free port in `PORT` and proxy to it. No SDK.

**Live:** [port_server.craftiq.studio](https://port_server.craftiq.studio)

It serves its own TCP port (`listen = "port"`), so it answers once the server runs `install.sh` from this version: older installs drop an app's answers on its own port.

## Endpoints

| Method | Path | What it does |
|---|---|---|
| GET | `/slow?ms=1000` | Answers after `ms` milliseconds, for trying clean stops |
| GET | `/<any other path>` | Hello, with its port and `APP_URL` (the address clients reach it at) |

## Try it

```sh
URL=https://port_server.craftiq.studio
curl $URL/
curl "$URL/slow?ms=500"
```

## Deploy

```sh
dod deploy examples/port_server
```

## Run it alone

```sh
dart run bin/server.dart   # on PORT, default 8080
```
