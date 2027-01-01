# Dart on Demand

**Run your Dart servers on your own machine. They start in milliseconds when a request comes in, and stop when it's quiet.**

You deploy a Dart server with one command. It doesn't run all the time: the first request starts it in about 30 ms, and after 20 quiet seconds it stops and gives all its memory back. So one small server can host many apps, and an app nobody is using costs nothing.

```text
$ dod deploy
building my_server (bin/server.dart) with Dart 3.14.1
uploaded build d3feb179e291 (1.6MB)
my_server: version 3368bf4e09af is live
  https://my-server.example.com
```

> **Early stage.** It works and is tested, but expect changes before 1.0.

## How it works

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Asleep: dod deploy
    Asleep --> Running: a request comes in<br/>(starts in ~30 ms)
    Running --> Running: more requests<br/>(~1 ms each)
    Running --> Asleep: 20 s with no requests<br/>(memory freed)
```

```mermaid
flowchart LR
    you["💻 You<br/>dod deploy"] --> api["Deploy service<br/>+ web console"]
    api --> store[("Your apps<br/>and their versions")]
    users["🌍 Visitors<br/>my-app.example.com"] --> node["Node"]
    store --> node
    node --> app1["app 1 (running)"]
    node -.-> app2["app 2 (asleep)"]
    node -.-> app3["app 3 (asleep)"]
```

## Why use it

| | |
|---|---|
| ⚡ **Fast to wake** | An app starts in about **30 ms**. Your apps are compiled ahead of time, so nothing needs to stay warm. |
| 💤 **Free while idle** | A sleeping app uses **0 MB**. A running one uses about **8–15 MB**. The node itself uses about **10 MB**. |
| 🚀 **Fast while busy** | About **140,000 requests a second** on a 10-core Mac. The node adds only about **10%** over talking to the app directly. When one copy of an app isn't enough, more start in milliseconds and share the load: a CPU-heavy app went from **216 to 996 requests a second** with 5 copies. |
| 🔁 **Deploys never drop a request** | A new version takes over once the old one finishes its requests. In a test, a deploy under load at 102,000 req/s returned **409,125 responses, all OK**. Roll back to any version with one command. |
| 🔌 **Cheap WebSockets** | **1,000 open WebSockets use about 18 MB** while the app sleeps. A message wakes the app and reaches all of them in 38 ms. |
| 🔒 **Apps are kept apart** | On Linux each app runs in a sandbox with its own memory, CPU and process limits, and can't see your files or other apps. |

Measured on an M4 Mac and in a Linux test server. Details in [Performance](docs/performance.md).

## What works today

**Frameworks:** [Shelf](https://pub.dev/packages/shelf), [Relic](https://pub.dev/packages/relic), [Dart Frog](https://dart-frog.dev), [Dox](https://github.com/dartondox/dox), [Serverpod](https://serverpod.dev) and plain `dart:io`. Any Dart server that listens on a port works.

**For your apps**
- ✅ Deploy, list versions and roll back with the `dod` CLI
- ✅ Secrets: encrypted, write-only, and seen only by the running app
- ✅ Key-value storage that survives restarts ([KV](docs/kv.md))
- ✅ Postgres through the node's connection pool: an app that wakes up gets a logged-in connection in about a millisecond, and never sees the password ([docs](docs/postgres.md))
- ✅ Durable objects: exact counters and shared state, with alarms ([docs](docs/durable-objects.md))
- ✅ Cron jobs: the app wakes for each run, on one server ([docs](docs/cron.md)); Serverpod's future calls wake it too
- ✅ Queues: slow work done later, with retries, batches and dead letters ([docs](docs/queues.md))
- ✅ WebSockets, including sockets that keep working while the app sleeps
- ✅ Per-app limits: memory, CPU, open files, disk, bandwidth, network on or off, with maximums the operator sets
- ✅ Busy apps get more copies on the same machine, and go back to one (then zero) when it's quiet
- ✅ A flood gets a quick "busy, try again" instead of slowing everything down

**For you, running it**
- ✅ A one-line installer for Linux servers, from verified release builds
- ✅ First run in the browser: the installer prints a link to create your admin, no terminal commands
- ✅ A web console: your apps, versions, logs, charts, secrets, storage and tokens
- ✅ People and teams in the console: invite people, make admins, add team members and owners, reset passwords
- ✅ A fleet in two commands: install the first server on a bucket, then each new machine joins with one command from the Fleet page, which shows every machine's status, apps, CPU and memory, pauses or resumes them, and updates every machine to the latest release with one button (the main server last)
- ✅ Apps in a folder on one server, or in any S3-compatible bucket (RustFS, Cloudflare R2, AWS S3) shared by several: install on it from the start, or move there with one command
- ✅ Browser sign-in for the CLI (like `gh` or `wrangler`)
- ✅ AI assistants can do what the CLI does, and know how to make or convert an app: an MCP server (`dod mcp`) and a skill ([docs](docs/ai.md))
- ✅ Deploys from GitHub: connect a repository, and every push deploys, with no token to store
- ✅ Tokens for CI, with only the permissions you give them
- ✅ Rate limits per app and visitor (`[rate_limit]` in `app.toml`)
- ✅ Quotas per team: apps, memory, builds, stored data and KV writes
- ✅ HTTPS from the console: add your domains under Domains, and certificates come and renew on their own (Caddy and Let's Encrypt), one per app on its first visit
- ✅ `./dev.sh`: the whole thing on your own machine with one command

**Runs on:** Linux servers (x86_64 and arm64). macOS works for development.

## What's planned

- 🎯 The SDK packages on pub.dev
- 👥 Optional open sign-up
- 📈 Moving apps between machines without a pause
- 🛡️ A stronger sandbox: a separate user per app

## Install

On a Linux server (Debian, Ubuntu or Fedora) with systemd:

```sh
curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash
```

It downloads the latest release (checked against its checksums), starts the services and prints a link to `http://<server ip>/welcome?...`: open it to create your admin account in the browser. It takes seconds, and the same command updates it later; `--version v0.4.0` installs a given release.

**Domains and HTTPS:** in the console, under **Domains**. Type your console's domain (`deploy.example.com`) and your apps' domain (`example.com`), add the two DNS records it shows, and save: the certificates come from Let's Encrypt and renew on their own. Until then, the console is at `http://<server ip>` and apps at `http://<app>.<server ip>.sslip.io`, with no DNS setup. See [Domains and HTTPS](docs/install.md#domains-and-https).

Then, on your computer:

```sh
dod login --api https://deploy.example.com
cd my_server && dod deploy
```

For your own proxy instead of Caddy, updates and adding people, see [Install on a server](docs/install.md).

### With an AI assistant

Your assistant can do the rest: sign you in, make a new app or convert the one you have, deploy it and read its logs. Once `dod` is [on your computer](docs/install.md#your-first-deploy), add the MCP server (its tools) and the skill (how to use them). For Claude Code:

```sh
claude mcp add --scope user dod -- dod mcp
npx skills add ishafiul/dart_on_demand -g
```

Then ask it: *"Set up dod for https://deploy.example.com and convert this project"*. For Codex, Cursor, VS Code and others, and what it may do: [AI assistants](docs/ai.md).

### Storage and more machines

A server keeps apps in a folder on its disk unless told otherwise, which is all one machine needs. To run apps on several machines, they go in an S3-compatible bucket every machine reaches (RustFS, Cloudflare R2, AWS S3), with any bucket name.

**Start on S3:** install the first server with its bucket. It asks for the keys, and checks the bucket works (creating it if needed) before anything starts:

```sh
curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash -s -- \
  --bucket s3://dod-production --s3-endpoint http://10.0.0.5:9000
```

**Or move later:** on a server already running on the folder, `sudo dod-server bucket move s3://dod-production` copies every app (checking each file), switches the settings in `/etc/dod/dod.env` and restarts. Apps are down while it copies.

**Add machines:** on the console's **Fleet** page, **Add a machine** gives you one command to run on the new server: it installs only the node and joins. Pause a machine to take it out of rotation (it stops its apps and answers 503), and resume it after. See [Storage](docs/install.md#storage-a-folder-or-s3) and [More machines](docs/install.md#more-machines).

### On your own machine

```sh
./dev.sh    # the deploy service, a node and the console, with no .env: http://localhost:3000
```

The first run builds what's missing and prints a link to create your admin. Apps are stored in `.data/bucket`. See [Develop locally](docs/development.md).

## Your first app

Add the SDK to `pubspec.yaml` (it isn't on pub.dev yet):

```yaml
dependencies:
  runtime_sdk:
    git: { url: https://github.com/ishafiul/dart_on_demand.git, path: sdk }
```

Then serve requests from `bin/server.dart`:

```dart
import 'package:runtime_sdk/runtime_sdk.dart';

Future<void> main() => serveApp((req) => Response.ok('hello'));
```

Already have a Shelf, Relic, Dart Frog, Dox, dart_orpc or Serverpod app? Usually one line changes, or nothing at all. See [Your app](docs/apps.md). Packages with native code, like `sqlite3`, work too: their libraries ship with the build.

An [AI assistant](#with-an-ai-assistant) can make or convert the app for you.

## Examples

[examples/](examples/README.md) has a working app for each framework and feature, most of them live on a demo server: [hello](https://hello.craftiq.studio), [a dart_orpc API with docs](https://orpc_todo.craftiq.studio/docs), [SQLite](https://sqlite_hello.craftiq.studio), [Dox with static files](https://dox_hello.craftiq.studio), and more.

## Docs

Everything else is in [docs/](docs/README.md): settings, storage, durable objects, accounts, isolation, and how to work on the code.

## Contributing

Bug reports, fixes, docs and examples are welcome: see [Contributing](CONTRIBUTING.md). Report security problems privately, from the repository's **Security** tab.

## License

Dart on Demand is licensed under the [GNU AGPL-3.0](LICENSE): use it freely, including commercially, but if you run a modified version for others, including as a hosted service, you must publish your changes under the same license.

The SDK packages your apps use ([`sdk`](sdk/LICENSE), [`dod_platform`](dod_platform/LICENSE) and [`dod_serverpod`](dod_serverpod/LICENSE)) and the [examples](examples/LICENSE) are MIT, so your own apps can use any license.
