---
name: dart-on-demand
description: Create, convert, deploy and run Dart server apps, Flutter web apps and static sites on Dart on Demand with the `dod` CLI or its MCP server. Use this whenever the user mentions Dart on Demand, `dod`, `app.toml` or `dod_platform`, wants to deploy or host a Dart backend (Shelf, Relic, Dart Frog, Serverpod, Dox, dart_orpc, plain dart:io) or a Flutter web build on their own server, wants to move an existing Dart server to it, or asks about its KV stores, queues, cron jobs, durable objects, WebSockets, Postgres pool, secrets, previews, domains, logs or tokens, even if they only say "deploy my Dart server".
---

# Dart on Demand

Dart on Demand runs Dart servers on the user's own machine. `dod deploy` compiles a project and uploads it. The first request starts the app in about 30 ms, and after about 20 quiet seconds it stops and frees its memory.

That one fact decides how apps are written here:

- **Memory and local files are gone when the app stops**, and a busy app runs as several copies that don't share memory. Keep state in KV, a durable object or a database.
- **Timers don't fire while the app sleeps.** Use a cron job, a queue or an alarm.
- **Start fast.** Everything before the server listens is paid on every cold start. Run migrations and other one-time work somewhere else.

## Which file to read

Each is in `references/`. With the MCP server, the `guide` tool has them too, under the same names.

| The user wants to | Read |
|---|---|
| install `dod`, connect it to a server, sign in, use it in CI, set up the MCP server | [setup](references/setup.md) |
| make a new app or site | [new-app](references/new-app.md) |
| bring an existing server or site | [convert](references/convert.md) |
| store data, run jobs, use WebSockets, Postgres, secrets, previews, domains, static files | [features](references/features.md) |
| set limits or other settings | [app-toml](references/app-toml.md) |
| find a command or tool | [commands](references/commands.md) |
| fix something that fails | [troubleshooting](references/troubleshooting.md) |

For more depth than these have, the full documentation is one page per topic: `guide` with topic `kv`, `durable-objects`, `cron`, `queues`, `postgres`, `static-files`, `previews`, `secrets`, `isolation`, `deploying`, `apps`, `accounts`, `install` and so on, or `https://github.com/ishafiul/dart_on_demand/blob/main/docs/<topic>.md`.

## Tools or terminal

If the `dod` MCP tools are there (`status`, `deploy`, `logs`, ...), use them; otherwise run `dod` in the terminal. They are the same commands: `dod kv set` is `kv_set`. Tools that work on a project take `dir`, its absolute path.

## The usual path

1. **Check the setup:** `status`, or `dod whoami`. If there's no server or sign-in, follow [setup](references/setup.md).
2. **Make or change the project** (`dod init` starts a new one), and add an `app.toml` next to `pubspec.yaml` only if it needs settings.
3. **Run it on this machine first:** `dart run bin/server.dart`, then a request with `curl`. `PORT` picks the port. A failed deploy costs more time than a local run.
4. **Set secrets before the first deploy**, so that the app doesn't start without them.
5. **Deploy:** `deploy`, or `dod deploy`. It prints the address: a new app gets a random suffix, like `shop-k3f9x2.example.com`.
6. **Check it:** request that address, then read `logs` with `errors`. A deploy that worked says only that the build was uploaded, not that the app starts, unless it was made with `--check`.

If the new version is broken, `rollback` brings the last one back at once. Do that first when visitors are affected, and look for the cause after.

## With care

- **Secrets stay out of the chat, the code and `app.toml`.** Have the user run `dod env set NAME` in their own terminal: it asks for the value without showing it. The console can do it too.
- **Ask before** taking an app offline (`remove`), `erase`, `delete`, deleting keys or messages, changing who is in a team, making tokens, and node commands. `erase` and `delete` can't be undone.
- **A deploy goes live at once.** When the user wants to look first, or the app has visitors and the change is risky, deploy a preview: `dod deploy --preview`. With `--check`, a version that doesn't start never goes live.
- **Don't guess the server's address or the team.** Ask.
