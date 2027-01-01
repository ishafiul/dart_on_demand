# Commands and tools

Each `dod` command is also a tool of `dod mcp`, with `_` between the words: `dod kv set` is `kv_set`. Options are arguments: `--share-data` is `share_data`. `dod <command> --help` has every option.

Commands that list or show something take `--json`, for scripts. Logs, a store's keys and queue messages come as one object a line.

Commands that take `--app` default to the project in the current folder, or in `dir` with the tools.

## Setup

| Command | |
|---|---|
| `dod login --api URL` | set the server and sign in in the browser; `--data` also asks for logs and stored data. As tools: `set_server`, `login`, `status` |
| `dod logout` | revoke this computer's token and forget it |
| `dod whoami` | who is signed in, their teams and permissions |
| `dod update` | replace `dod` with the newest release. An assistant gets it after a restart |
| `dod mcp` | serve these commands to an assistant; `--read-only` |

## Deploy

| Command | |
|---|---|
| `dod init [FOLDER]` | a new project. `--template plain`, `shelf` or `site`. In a project that's there, it only adds an `app.toml` |
| `dod deploy [PATH]` | build and make live. `--check` (only if it starts), `--message TEXT`, `--name`, `--entry`, `--settings`, `--no-settings`, `--team`, `--target`, `--spa`, `--preview [NAME]`, `--share-data`, `--days`, `--json FILE` |
| `dod build [PATH]` | build only, into `.dart_tool/dod/<name>/` |
| `dod preview list` | an app's previews |
| `dod preview promote PREVIEW` | make a preview's version live |
| `dod preview delete PREVIEW` | delete it with what it stored |

## Apps

| Command | |
|---|---|
| `dod apps` | the apps and their live versions |
| `dod versions APP` | its versions, who deployed each, and from which commit. `*` is live |
| `dod rollback APP [VERSION]` | the version before, or a given one |
| `dod history APP` | who deployed, rolled back or removed it |
| `dod restart [APP]` | a new process with the same version and env |
| `dod logs [APP]` | what it printed, and crashes. `--errors`, `--search`, `--since 2h`, `--lines`; `--follow` in the terminal |
| `dod logs [APP] --requests` | the requests it answered: time, status, duration, path. Also `--status 5xx` |
| `dod stats [APP]` | requests, errors, speed, CPU, memory. `--range 1h`, `24h`, `7d` |
| `dod rename APP NEW_NAME` | its address stays |
| `dod move APP --to TEAM` | to another team, with all it has |
| `dod remove APP` | take it offline; a rollback brings it back |
| `dod erase APP` | **delete** what an offline app stored |
| `dod delete APP [VERSION]` | **delete** an offline app for good, or one version |

As tools, `erase`, `delete` and `team_delete` need `confirm`: the name once more, after the user has agreed.

## Settings and data

| Command | |
|---|---|
| `dod env list` | names of the variables. `--previews` for those of previews, here and below |
| `dod env set KEY[=VALUE]...` | without a value it asks for it (terminal only). `--file .env` sets all in a file; `KEY --from-file key.pem` takes one value from a file |
| `dod env unset KEY...` | |
| `dod domain list` | domains and the DNS records they need |
| `dod domain add DOMAIN` | |
| `dod domain check DOMAIN` | look for the records, then serve it |
| `dod domain main [DOMAIN]` | the main address; without one: none |
| `dod domain remove DOMAIN` | |

These need a sign-in with data access, except `cron list` and `cron runs`:

| Command | |
|---|---|
| `dod kv list [STORE]` | the stores, or a store's keys. `--prefix` |
| `dod kv get STORE KEY` | |
| `dod kv set STORE KEY VALUE` | `--file`, `--ttl SECONDS` |
| `dod kv delete STORE KEY...` | |
| `dod kv export STORE` | all keys and values, a JSON object a line |
| `dod kv import STORE FILE` | other keys stay |
| `dod queue list` | the queues and what waits |
| `dod queue messages QUEUE` | with their ids |
| `dod queue send QUEUE JSON` | `--delay SECONDS` |
| `dod queue retry QUEUE ID...` | or `--all` dead letters |
| `dod queue delete QUEUE ID...` | or `--all` |
| `dod queue pause QUEUE` | |
| `dod queue resume QUEUE` | |
| `dod cron list` | next runs, and how the last went |
| `dod cron runs JOB` | its last 20 |
| `dod cron run JOB` | start it now |
| `dod cron pause JOB` | |
| `dod cron resume JOB` | |

## People and machines

| Command | |
|---|---|
| `dod team list` | your teams, and invitations |
| `dod team create NAME` | |
| `dod team rename TEAM NEW_NAME` | |
| `dod team delete TEAM` | only without apps |
| `dod team members TEAM` | |
| `dod team add TEAM EMAIL` | `--owner`; they need an account |
| `dod team accept TEAM` | join a team that added you |
| `dod team decline TEAM` | |
| `dod team remove TEAM EMAIL` | |
| `dod token list` | |
| `dod token create NAME` | `--expires DAYS`, `--scope`, `--app`, `--team`. Shown once: with a tool, it goes through the chat |
| `dod token revoke ID` | |
| `dod node list` | the server's machines (admins) |
| `dod node add NAME` | prints its token |
| `dod node pause NAME` | it stops its apps and takes no requests; the others get them if they share requests |
| `dod node resume NAME` | |
| `dod node remove NAME` | its token stops working, it stops its apps, and the other machines take over their data |

Machines connect to each other by themselves, encrypted, on TCP port 8091: open it in each provider's firewall. The console's Fleet page shows which ones can't be reached and why. Until they connect, an app on one machine gets errors for KV and durable objects that another one owns.

Only in the console: accounts and invitations to the server, quotas, alerts, backups, server updates, the server's own domains.
