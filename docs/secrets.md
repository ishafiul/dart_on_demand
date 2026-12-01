# Env and secrets

`app.toml` keeps the limits and plain settings that belong with the code. Use `dod env` for anything secret. Values are encrypted, nobody can read them back (admins included), and only the running app sees them:

```sh
dod env set DB_PASSWORD             # asks for the value without echo (stays out of shell history)
dod env set LOG_LEVEL=debug API_URL=https://x   # several at once: one restart
dod env list                        # names, who set them and when; never values
dod env unset LOG_LEVEL
```

In a project folder these use the app from `pubspec.yaml`; elsewhere pass `--app <name>`. You can set env before the first deploy (that gives the name to your team, like a deploy). In the app they're ordinary env vars (`Platform.environment['DB_PASSWORD']`). A `dod env` value wins over the same name in `app.toml`'s `[env]`.

How it works:
- **Storage:** each value is encrypted with AES-256-GCM under a per-app key, and that key is encrypted with the service's master key (`API_SECRET_KEY`, or a key file made on first start). Each ciphertext is tied to its app and name, so rows can't be swapped around in the database. A copy of the database alone reveals nothing. **Back up the key file**: without it the secrets can't be read.
- **The bucket never holds values.** A change bumps the app's secrets revision, and only that number goes into `current.json`. Nodes hear about the new revision at once (or on their next check without a deploy service), let requests in progress finish, and restart the app on the same build with the new values (about 30 ms). Rollbacks don't roll secrets back.
- **Getting the values to the app:** when a node starts an app that has secrets, it fetches them from the service with its node token. The values stay in memory and are never written to disk or logs. If the service is down, running apps keep going, and a new start fails with a clear error.
- **Node tokens** (`dodn_...`) come from `api node add <name>` on the server, or `dod node add <name>` as an admin. They can only fetch env, and user tokens can't fetch env. Revoke one with `dod node remove <name>`.

| On the node | |
|---|---|
| `RUNTIME_API` | the deploy service, e.g. `https://deploy.example.com` |
| `RUNTIME_NODE_TOKEN` | this node's token |

Limits: someone who can deploy an app can still deploy code that prints its env, so write-only protects against accidents (screenshots, CLI output, logs), not against your own team. Root on the API server can read the master key, and root on a node can read process memory.

`dod apps`, `versions`, `rollback` and `remove` work the same as before. With the service, they only show and change your teams' apps.
