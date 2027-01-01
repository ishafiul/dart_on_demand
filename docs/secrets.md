# Env and secrets

`app.toml` keeps the limits and plain settings that belong with the code. Use `dod env` for anything secret. Values are encrypted, nobody can read them back (admins included), and only the running app sees them:

```sh
dod env set DB_PASSWORD             # asks for the value without echo (stays out of shell history)
dod env set LOG_LEVEL=debug API_URL=https://x   # several at once: one restart
dod env set --file .env             # all variables of a file
dod env set TLS_KEY --from-file key.pem   # one value, from a file as it is
dod env list                        # names, who set them and when; never values
dod env unset LOG_LEVEL
```

In a project folder these use the app from `pubspec.yaml`; elsewhere pass `--app <name>`. You can set env before the first deploy (that gives the name to your team, like a deploy). In the app they're ordinary env vars (`Platform.environment['DB_PASSWORD']`). [Previews](previews.md) of the app get none of these unless they share its data: set theirs with `dod env set --previews`. A `dod env` value wins over the same name in `app.toml`'s `[env]`.

**`.env` files:** `NAME=value` a line, with `#` comments and an optional `export`. Values in quotes can go over several lines; in double quotes, `\n`, `\t`, `\"`, `\\` and `\$` are escapes, and in single quotes everything is as it is. `$NAME` isn't filled in from your machine: the app gets it as it's written. Values given beside `--file` win over the file's. In the console, choose **Add variable** in the app's settings and paste the whole file into the **Name** field.

How it works:
- **Storage:** each value is encrypted with AES-256-GCM under a per-app key, and that key is encrypted with the service's master key (`API_SECRET_KEY`, or a key file made on first start). Each ciphertext is tied to its app and name, so rows can't be swapped around in the database. A copy of the database alone reveals nothing. **Back up the key file**: without it the secrets can't be read.
- **In the bucket, sealed.** A change bumps the app's secrets revision and writes the values into the bucket, encrypted, next to the app's code (`apps/<name>/env/<revision>.sealed`), then puts the revision number into `current.json`. The file is AES-256-GCM under the fleet's env key, a key made from the master key, and tied to its app and revision, so one app's file can't stand in for another's or for an older revision. Older revisions' files are deleted. Nodes hear about the new revision at once (or on their next check without a deploy service), let requests in progress finish, and restart the app on the same build with the new values (about 30 ms). Rollbacks don't roll secrets back.
- **Getting the values to the app:** a node opens the sealed file with the env key, which it gets from the service (with its node token) and keeps in its data folder (`/var/lib/dod/node/env-key`, readable only by the `dod` user). So like the code, the values come from the bucket alone: apps with secrets start while the deploy service is down, even on a node that just restarted. The values stay in the app's environment and the node's memory, never in logs. A node that has no env key yet, or a revision the bucket has no sealed copy of, asks the service for the values instead, and keeps them in memory in case it goes down.
- **Secrets set before this** (on v0.2 and earlier) are sealed into the bucket when the updated deploy service starts.
- **Node tokens** (`dodn_...`) come from `api node add <name>` on the server, or `dod node add <name>` as an admin (not with a token that expires or has fewer scopes than `dod login` gives). They can only fetch env, and user tokens can't fetch env. Revoke one with `dod node remove <name>`.

| On the node | |
|---|---|
| `RUNTIME_API` | the deploy service, e.g. `https://deploy.example.com` |
| `RUNTIME_NODE_TOKEN` | this node's token |

Limits: someone who can deploy an app can still deploy code that prints its env, so write-only protects against accidents (screenshots, CLI output, logs), not against your own team. Root on the API server can read the master key. Root on a node can read its env key, and with the bucket's keys open every app's secrets; that is no more than it could already see, since a node runs every app. Removing a node revokes its token and replaces the env key: every app's secrets are sealed again with the new one, which the other nodes fetch within seconds (one that's offline fetches it when it's back). The machine still knows the values it had and the bucket's S3 keys: see [Removing a machine you lost](install.md#removing-a-machine-you-lost).

`dod apps`, `versions`, `rollback` and `remove` work the same as before. With the service, they only show and change your teams' apps.
