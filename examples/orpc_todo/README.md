# orpc_todo

A [dart_orpc](https://github.com/ishafiul/dart_orpc) app on the DOD runner. One contract in `lib/todo` gives:

- RPC: `POST /rpc` with `{"method": "todo.create", "input": {...}}`
- REST: `GET /todos`, `POST /todos`, `GET|PATCH|DELETE /todos/<id>`
- OpenAPI at `/openapi.json` and Scalar docs at `/docs`
- a typed Dart client (`const AppModule().createClient(...)`)

Inputs are checked before the controller runs (Luthor): an empty or unknown field is a `400 BAD_REQUEST`. Todos live in the node's key-value store (`Kv('TODOS')`, declared in `app.toml`), so they outlive the app stopping when it's idle. No runtime SDK needed: dart_orpc serves HTTP with rust_http, like the SDK, and `bin/server.dart` serves the app's private socket with `app.listenUnix(APP_SOCKET)`.

**Live:** [orpc_todo.craftiq.studio](https://orpc_todo.craftiq.studio) (open `/docs` to try the calls in Scalar)

## Endpoints

| Method | Path | What it does |
|---|---|---|
| GET | `/todos` | Every todo: `{items: [...]}` |
| POST | `/todos` | Creates one from `{"title": "..."}` (1 to 200 characters): 201 |
| GET | `/todos/<id>` | One todo, or 404 `NOT_FOUND` |
| PATCH | `/todos/<id>` | Changes `title` and/or `done` |
| DELETE | `/todos/<id>` | Deletes it and returns it |
| POST | `/rpc` | The same procedures over RPC: `{"method": "todo.list" \| "todo.create" \| "todo.get" \| "todo.update" \| "todo.delete", "input": ...}`, answered as `{"data": ...}` |
| GET | `/openapi.json` | The OpenAPI 3.0.3 document |
| GET | `/docs` | Scalar API docs |

## Try it

```sh
URL=https://orpc_todo.craftiq.studio
curl $URL/todos
curl -H 'content-type: application/json' -d '{"title":"milk"}' $URL/todos
curl -H 'content-type: application/json' -d '{"method":"todo.list","input":null}' $URL/rpc
```

## Change the contract

The DTOs, modules and client are generated, and `dod deploy` doesn't run the generator, so regenerate and keep the output with the source:

```sh
dart run build_runner build
```

## Deploy

```sh
dod deploy   # prints the app's address, e.g. https://orpc_todo.craftiq.studio
```

Then try it with the commands above, using your app's address as `URL`.

## Run it alone

```sh
dart run bin/server.dart   # on PORT, default 8081; todos kept in memory
```

On a local node (`./build.sh && ./run.sh`): `curl -H 'x-app: orpc_todo' 127.0.0.1:8080/todos`.
