# When something fails

Start with `dod logs --errors` (or `logs` with `errors`): it has the crash and what the app printed before it. `dod logs --requests --errors --since 1h` has the requests that failed. `dod versions` and `dod history` say what changed. If visitors are affected, `dod rollback` first.

## Setup

| Message | Do |
|---|---|
| `not signed in` | [setup](setup.md): set the server, then sign in |
| `DOD_API is ..., but you're signed in to ...` | the variable names another server: unset it, or set `DOD_TOKEN` too |
| `can't reach ...` | the address, or the server is down. On it: `systemctl status dod-api dod-node dod-caddy` |
| a missing permission, `data:read` or `data:write` | `dod login --data`, or `login` with `data` = true |
| the sign-in timed out | the link works for 5 minutes: start again |

## Deploying

| Message | Do |
|---|---|
| `the server runs Dart X, but this Dart SDK is Y` | use Dart X: `DART_SDK=/path/to/sdk`, also in the project's `.env` |
| `no bin/server.dart, bin/main.dart or bin/<name>.dart` | pass `--entry`, or name a folder |
| `a workspace with several servers` | deploy the folder of the one you mean |
| `is new and you're in several teams` | ask the user which, then `--team` |
| `a package's build hook failed` | the package compiles native code for this machine only: build on a machine like the server, or use one with prebuilt libraries |
| an unknown field in the settings | a typo, or a plain key below a `[section]`. Or the server is older than the setting |
| `the new version didn't start` | `--check` stopped the deploy, and what the app printed follows. The version before is still live |
| `dart_frog` can't run | `dart pub global activate dart_frog_cli` |
| it made a second app | the project's `name` isn't the app's name: deploy with `--name`. Ask before you delete the extra one |

## Running

| What you see | Usual cause |
|---|---|
| it doesn't start, or **Crashing** | a missing variable (`dod env list`), or an error in `main`. After crashes in a row each start waits longer, up to 30 s; a deploy starts at once |
| never ready, then `503` | it doesn't serve what the node gave it: use `bindApp()`, or `listen = "port"` and read `PORT` |
| works at first, loses data later | state in memory or in files: [convert](convert.md), step 3 |
| it hangs, or holds on to an old connection or address | `dod restart` |
| a timer or job doesn't run | the app sleeps: use `[[cron]]` |
| `504` | the answer didn't start within 30 s: `request_timeout`, or a queue |
| `503` with `Retry-After` when busy | more than `max_in_flight` at once: `max_copies`, `max_nodes` with several machines, or make requests faster |
| `429` | `[rate_limit]`, or the month's KV writes are used up |
| killed, `limit` in the log | over `memory` or `disk`: raise it, or stream instead of holding data in memory |
| `Operation not permitted` | it runs a program or opens something the sandbox blocks |
| connection refused to `localhost` or `10.x` | the apps firewall. Postgres: a `[[postgres]]` binding. Else the operator allows it (full page `isolation`) |
| Postgres `53300` | all pooled connections are in use: close them, or raise `max_connections` |
| works with `dart run`, not deployed | a file that isn't uploaded, a variable only this machine has, or `network = false` |
| `404` at the app's own domain | `dod domain check`, and the DNS records |
| slow first request | the app does work before it listens. Move it out of `main`, or raise `idle_timeout` |

Two things aren't faults: the first request after a quiet time says `cold start` in the log, and a version that was replaced goes on for a moment to finish its requests.
