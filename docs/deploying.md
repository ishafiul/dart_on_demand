# Deploying with dod

Serving `apps/` is for development. To deploy, point the node at a **bucket** and upload builds with `dod`, a separate CLI. `dod` always goes through the deploy service (`api`, see [Accounts, teams and the console](accounts.md)): you need an account and `dod login`, and every app belongs to a team. The service holds the bucket's keys, so users only get a token.

Locally the bucket is [RustFS](https://github.com/rustfs/rustfs), an S3-compatible object store, in a container:

```sh
cp .env.example .env                  # once: bucket, S3 endpoint, credentials (set a real secret)
docker compose up -d                  # RustFS: S3 API on 127.0.0.1:9000, console on 127.0.0.1:9001
./run.sh                              # a node serving the bucket (reads .env)
./target/release/api                  # the deploy service (accounts.md: the first account)

cargo install --path crates/cli       # puts dod on PATH (with asdf, then: asdf reshim rust)
dod login                             # opens the browser to sign in

dod init my_api --template shelf      # a new project: plain, shelf or site; in one that's there, only an app.toml
cd examples/shelf_hello && dod deploy # build this Dart project, upload it, make it live
dod deploy examples/hello --name greet # the first deploy prints its address: greet-k3f9x2.your-domain
dod deploy --settings prod.toml       # limits/env; default: app.toml in the project
                                      # assets = "public" in it ships static files (static-files.md)
dod deploy apps/hello.aot             # an already built snapshot (name: hello); ../lib/ next to its bin/ goes too
dod deploy ./site                     # a folder of files, or a Flutter app: a static site (static-files.md)
dod deploy --preview                  # try it at an address of its own first (previews.md)
dod deploy --check                    # goes live only if it starts (see below)
dod deploy --message "before the sale" # a note kept with the version
dod build                             # build only: .dart_tool/dod/<name>/ (bin/<name>.aot, lib/)
dod apps                              # live version of each app
dod versions hello                    # every version, * = live, who deployed it and from which commit
dod rollback hello [VERSION]          # the version before the live one, or a given one (a prefix is enough)
dod logs hello --follow               # what it prints, and its starts and crashes (see Logs)
dod restart hello                     # a new process, same version and env
dod stats hello --range 7d            # its requests, errors, speed, CPU and memory
dod rename hello greet                # another name; its address stays
dod move hello --to acme              # to another of your teams, with all it has
dod remove hello                      # take it offline; versions and stored data stay for rollback
dod erase hello                       # delete what an offline app stored (it asks for the name)
dod delete hello                      # delete an offline app for good (it asks for the name)
dod delete hello 3f9a                 # delete one version that isn't live
dod kv, dod queue, dod cron           # its data and jobs (kv.md, queues.md, cron.md)
```

An AI assistant can run all of these as tools: see [AI assistants](ai.md).

**For scripts:** `--json` on a command that lists or shows something (`dod apps`, `versions`, `history`, `logs`, `stats`, `whoami`, and every `list`) prints what the [service's API](accounts.md) answers, as JSON. Logs, a store's keys and queue messages are one object a line. Errors go to stderr, with exit code 1. `dod deploy --json FILE` writes what was deployed to a file.

**Newer versions of `dod`:** when the server is newer, `dod` says so in the terminal. `dod update` downloads the newest release, checks it against the release's `SHA256SUMS` and replaces itself. Where `dod` belongs to root (`/usr/local/bin`), that's `sudo dod update`.

`.env` holds this machine's settings and credentials: `RUNTIME_BUCKET=s3://apps`, `S3_ENDPOINT`, `AWS_REGION`, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`. The deploy service, the runtime and `docker compose` read it; `dod` takes only `DART_SDK` and `FLUTTER_ROOT` from it, never a server or a token, so a cloned project can't send your login elsewhere (compose gives the same key pair to RustFS as its admin login, which is also the console login). Variables set in the shell win. Apps never see any of it: their environment is cleared. The same settings work for Cloudflare R2, MinIO or AWS S3 by changing `S3_ENDPOINT` and the keys. `RUNTIME_BUCKET` can also be a directory (or `file://...`), for tests or offline use.

`dod deploy` in a project folder compiles it with `dart build cli`, which also runs its packages' build hooks (about 4–12 s for the examples), into `.dart_tool/dod/<name>/`: the snapshot in `bin/<name>.aot`, and the native libraries the hooks made in `lib/` (see [Native libraries](apps.md#native-libraries)). The app name is `name` in `pubspec.yaml`, the entry point `bin/server.dart` (or `bin/main.dart`, `bin/<name>.dart`, `--entry`). It compiles with `DART_SDK`, else the repo's `.cache/dart-sdk`, else the `dart` on PATH. A snapshot only runs on the Dart version and platform it was built with, so each version records both, and a node refuses one that doesn't match (`built for macos-arm64, this node is linux-x64`) instead of crashing.

**Building for the server's platform.** Nodes tell the deploy service their platform and Dart version (`GET /v1/platform`), and `dod deploy` builds for that, wherever it runs: on a Mac deploying to Linux servers, it prints `building shop (bin/server.dart) with Dart 3.14.1 for linux-x64`. `dart build cli` uses Dart's cross compiler for the target, which it downloads once (about 4 MB) into Dart's own cache, `~/.dart/dartdev/sdk_cache/<version>`, and the hooks download their prebuilt libraries for the target. Dart cross-compiles to Linux (x64, arm64, riscv64) only. If the nodes run another Dart version than your SDK, `dod deploy` stops before building and says which to use. `--target linux-arm64` picks the platform yourself; `dod build --target ...` builds without deploying. With no node reporting yet (or a deploy service older than this), it builds for the machine it runs on and says so. Builds are reproducible: unchanged code gives the same build, and nothing is uploaded.

What happens:

- A deploy stores the build once by its SHA-256 (`builds/<sha>.aot`), and its native libraries the same way (`libs/<sha>.tar`), writes the version (build + libraries + settings) to `apps/<name>/versions/<v>.json`, then replaces `apps/<name>/current.json`. That last write is the switch. Deploying the same build again uploads nothing.
- The node keeps every app's live version in memory; requests never touch the bucket. A new app is served without a restart.
- **How a node hears about deploys:** with a deploy service (`RUNTIME_API` and `RUNTIME_NODE_TOKEN`), the node keeps one request open to it (`GET /v1/node/changes`, held up to 25 s). Every deploy, rollback, removal and env change goes through the service, so it answers at once with the apps that changed, and the node reads only their `current.json`. That's one bucket read per change, and the new version is live within milliseconds. As a safety net the node re-reads the whole bucket every 5 minutes, and every 30 s while the service can't be reached. Without a deploy service, it re-reads the whole bucket every `RUNTIME_DEPLOY_POLL`.
- **Why it matters for R2 or S3:** a whole-bucket read is one listing plus one read per app, and each is a billed request. Every second with 100 apps that's about 260 million requests a month (about $97 on R2). Waiting for changes stays inside R2's free allowance.
- When a running app's version changes, the node starts the new version beside the old one, which keeps answering until the new one is ready. From then on new requests go to the new version, and the old one only finishes its own: requests get up to `RUNTIME_REQUEST_TIMEOUT` (30 s), or the app's own `request_timeout` if that is longer, then what's left (a long stream, an open WebSocket) is cut; cron jobs and queue batches get their own timeout. Then it stops. Other apps notice nothing of it.
- **Both versions run for a moment**, so both must work with the same database, and a timer in the app can run in both. They use up to twice the app's memory meanwhile. A durable object never runs in both: a request for an object the old version still works on waits until that's done.
- **When a node stops** (an update, a restart), its apps finish their requests first, for at most 30 s. Open WebSockets are cut at once: clients connect again.
- **If the new version doesn't start** while the old one is answering, the old one keeps running, the app's log says why, and the node tries again after 2 s, then less and less often (up to every minute). It's no safety net for a quiet app: an app without a request for a second is just stopped, and its next request starts the new version (or fails). `dod rollback` goes back.
- **To be sure before it goes live**, deploy with `--check`. A node starts the new version first, with the app's own env, limits and sandbox, but without sending it requests. Only when it listens does the version go live; if it doesn't, the version before stays and `dod` prints why, with the app's last lines. The app runs its `main` once more for this, with `DOD_CHECK=1` in its environment (and `APP_COPY` 1, like a second copy), so work in `main` that must happen once can look at that. A static site has nothing to check. It needs a node that is online and up to date; leave out `--check` to deploy without one.
- **Where a version comes from:** `dod deploy` in a git repository sends the commit, the first line of its message, and whether there were changes that weren't committed. With `--message`, also a note. `dod versions` and the console show them, and who deployed it. In CI, `DOD_COMMIT` and `DOD_MESSAGE` say them instead, which [the action](previews.md#a-preview-for-every-pull-request) sets.
- **Restarting an app** (`dod restart`, or **Restart** in the console) starts a new process with the same version and env, for one that hangs or holds on to something old. It goes like a deploy: the new process takes over before the old one stops. A node older than this keeps the process it has, so update every node first.
- A removed app gets no new requests, finishes the ones in flight and stops.
- **Builds live on the node's disk** in `RUNTIME_CACHE`, named by hash. As soon as the node hears of a deploy, it downloads the new build and checks its SHA-256 (a build changed in the bucket is refused). So the first request after a deploy doesn't wait for a download, and no cold start reads the bucket: the node already knows each app's live version. A cold start only downloads when the build isn't there yet (for example, right after the node starts, or an app it hasn't seen). Measured with RustFS: 75 ms with a download, 41 ms from disk.
- **The cache cleans itself:** once an hour it removes builds that aren't live and weren't used for 7 days (a rollback to one downloads it again), and leftover partial downloads. Live builds are always kept.
- **Old versions go by themselves:** once a day the deploy service deletes each app's versions beyond its newest 20 (`API_KEEP_VERSIONS`; `all` keeps every one). The live version always stays, however old.
- **So do files nobody uses:** builds, static files and native libraries that no version of any app needs any more are deleted from the bucket after 7 days. Deploying one again within that time uploads nothing.
- **Renaming an app** (`dod rename`, or Settings in the console) changes what its team calls it, not its address. `dod deploy` finds a project's app by its name, so deploy with `--name <new name>` from then on, also in CI: under the old name it would make a new app.
- **Moving an app** (`dod move`, or Settings) gives it to another team you're in. It stays live at its address and keeps its domains, versions, secrets, logs and stored data. An API token for only this app keeps working if the person who made it is in the new team too. The new team's [quotas](accounts.md#team-quotas) must have room for it. Renaming and moving are for an owner of its team.
- **Deleting an app** (`dod delete`, or Settings in the console) is for an owner of its team, and only while it's offline. Its versions, secrets, logs and everything it stored are gone for good. The audit log keeps who did it. Its address isn't given to another app, and deploying the project again makes a new app with a new address. A node that is off deletes its copy of the data when it's back, within 30 days.
- If the bucket server is down, running apps keep serving their last known version and the node logs one warning, then one line when it's back. A node can also start before the bucket exists (it's created on the first `dod deploy`).
- `dod deploy` refuses a file that isn't an AOT snapshot, bad app names, and invalid settings (unknown keys, reserved env vars), before uploading anything. `dod versions` shows settings keys but never env values.

From GitHub: [the action](previews.md#a-preview-for-every-pull-request) deploys the main branch, and a preview for every pull request.

Tested on this Mac with the sandbox on, against the RustFS container: deploying a new version while 64 connections kept requesting the app gave 409,125 responses, all 200, at 102k req/s.

## Your own domain

An app is at `<app>.<apps domain>`, and it can have up to 20 domains of its own too. In the console: the app's **Settings**, **Domains**. In the terminal:

```sh
dod domain add www.example.com        # in the app's folder, or with --app; prints two DNS records to make
dod domain check www.example.com      # once they're made: the app is served there
dod domain main www.example.com       # optional: its other addresses lead there
dod domain list
dod domain remove www.example.com
```

The records, at your DNS provider:

| Type | Name | Value |
|---|---|---|
| TXT | `_dod.www.example.com` | a code, shown when you add the domain |
| A | `www.example.com` | the server's IP (or a CNAME to the app's address, when the server doesn't know its IP) |

- **Why the TXT record:** only who controls a domain can make it, so nobody else on the server can take a domain that already points here. Keep it. If it's gone and another app's team makes theirs, the domain goes to that app: that's how a domain's next owner gets it.
- **HTTPS:** Caddy gets the certificate the first time someone visits, so that visit takes a second or two longer. Plain HTTP leads to HTTPS.
- **The main address:** without one, every address serves the app. With one, the others (also `<app>.<apps domain>`) answer with a redirect to it that keeps the path, method and body, and the app gets it as `APP_URL`, so it restarts. WebSockets aren't redirected: they work at every address.
- Domains belong to the app, not to a version: deploys and rollbacks keep them. Taking the app offline keeps them too, and deleting it frees them.
- Update every node before using this: an older one answers 404 at such a domain.
