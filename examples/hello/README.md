# hello

The smallest app: one handler with `serveApp` from the runtime SDK.

**Live:** [hello.craftiq.studio](https://hello.craftiq.studio)

## Endpoints

| Method | Path | What it does |
|---|---|---|
| GET | `/<any path>` | `hello world` |

## Try it

```sh
curl https://hello.craftiq.studio/
```

## Deploy

```sh
dod deploy examples/hello
```

## Run it alone

```sh
dart run bin/server.dart   # on PORT, default 8081
```
