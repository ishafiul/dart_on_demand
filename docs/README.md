# Docs

**Running it**
- [Install on a server](install.md): the installer, HTTPS, updates, where files go
- [Settings](settings.md): every setting, as environment variables
- [Accounts, teams and the console](accounts.md): signing in, adding people, tokens
- [Alerts](alerts.md): who hears about crashes, offline nodes, limits, certificates and backups
- [Metrics](metrics.md): numbers for Prometheus and Grafana
- [Isolation and limits](isolation.md): the sandbox, memory and CPU limits, and more copies of busy apps
- [Log format](logs.md): what the node prints
- [Log drains](log-drains.md): send logs on to another service

**Building apps**
- [Your app: frameworks and settings](apps.md): Shelf, Relic, Dart Frog, Dox, dart_orpc, Serverpod, plain `dart:io`, and native libraries
- [Examples](../examples/README.md): a working app for each, most of them live
- [Deploying with dod](deploying.md): deploy, versions, rollback
- [Deploy from GitHub](github.md): connect a repository, and every push deploys the app, without a token to store
- [Previews](previews.md): try a version at its own address before it goes live
- [Static files](static-files.md): HTML, favicons, images, served without waking the app; static sites, single-page apps and Flutter web; `_headers` and `_redirects`
- [Env and secrets](secrets.md): `dod env`, encrypted and write-only
- [Storing data (KV)](kv.md): key-value stores for your app
- [Durable objects and WebSockets](durable-objects.md): exact state, alarms, sleeping sockets
- [Cron jobs](cron.md): work on a schedule, run once however many servers you have; Serverpod future calls
- [Queues](queues.md): do slow work later, with retries, batches and dead letters
- [AI assistants](ai.md): `dod` as tools for an assistant (MCP), and a skill that teaches it to make, convert and deploy apps
- [Postgres](postgres.md): the node's connection pool, so waking up doesn't mean reconnecting

**Working on Dart on Demand**
- [Contributing](../CONTRIBUTING.md): setup, checks before a pull request, style, licensing
- [Develop locally](development.md): build, run, and how the code is laid out
- [Performance](performance.md): how requests stay fast, and the numbers
- [The node's architecture](../crates/runtime/ARCHITECTURE.md)
- [The web apps](../web/README.md): the console and the public site
