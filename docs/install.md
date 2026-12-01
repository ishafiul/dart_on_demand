# Install on a server

You need a Linux server with systemd: Debian, Ubuntu or Fedora, on x86_64 or arm64, with about 4 GB of memory for the build.

```sh
curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash -s -- \
  --admin-email you@example.com \
  --public-url https://deploy.example.com \
  --apps-url 'https://{app}.example.com'
```

For now the installer builds `main` from source. Rust, Node and Dart are downloaded into `/opt/dod/toolchain`, away from the rest of the system. The first install takes several minutes. Ready-made release builds will replace this step.

When it's done, it prints a link for the admin to set a password, and two services are running:

| Service | What it does | Port |
|---|---|---|
| `dod-api` | the deploy service and the console | 8100 |
| `dod-node` | runs the apps | 8080 |

## Options

| Option | What it sets | Default |
|---|---|---|
| `--admin-email EMAIL` | the first admin account | asked on the terminal |
| `--public-url URL` | where people open the console and API | `http://<listen address>:8100` |
| `--apps-url PATTERN` | where apps are reached, with `{app}` for the name | `http://{app}.localhost:8080` |
| `--listen ADDR` | the address both services listen on | `127.0.0.1` |
| `--branch NAME` | the git branch to build | `main` |
| `--uninstall` | removes the services and programs, keeps settings and data | |
| `--uninstall --purge` | removes everything | |

`--public-url` and `--apps-url` apply to the first install. After that, edit `/etc/dod/dod.env`.

## HTTPS

Both services listen on 127.0.0.1, so nothing is reachable from outside until you put a proxy or tunnel in front. Point:

- your console address (`deploy.example.com`) to `127.0.0.1:8100`
- your apps' addresses (`*.example.com`) to `127.0.0.1:8080`

Caddy, nginx and Cloudflare Tunnel all work. Apps need a wildcard DNS record and certificate. `--listen 0.0.0.0` serves both ports on every interface instead, over plain HTTP, which is fine for a private network.

## Your first deploy

On your own computer, build the CLI from this repository (ready-made builds are planned):

```sh
cargo install --path crates/cli
dod login --api https://deploy.example.com    # opens the browser to sign in
cd my_server && dod deploy                     # prints the app's address when it's live
```

`dod deploy` must compile with the Dart version the server runs (3.14.1 for now). Either have that version on your PATH, or run `./build.sh` once in the repository: it downloads it into `.cache/dart-sdk`, where `dod` finds it.

## Day to day

- **Add people:** `sudo dod-server user add bob@example.com` prints a link for them to set a password. Admins can also run `dod user add`. See [Accounts, teams and the console](accounts.md).
- **Logs:** `journalctl -u dod-api -u dod-node -f`.
- **Change settings:** edit `/etc/dod/dod.env`, then `sudo systemctl restart dod-api dod-node`. Every setting is in [Settings](settings.md).
- **Update:** run the installer again. Settings and data stay.
- **Roll back the install:** the last three releases are in `/opt/dod/releases`. Point `/opt/dod/current` at an older one and restart the services.

## What goes where

| Path | |
|---|---|
| `/etc/dod/dod.env` | settings for both services |
| `/etc/dod/node.env` | this machine's node token |
| `/var/lib/dod` | data: accounts (`api.db`), the secrets key (`secret.key`), apps and their stored data. Back up `api.db` and `secret.key` |
| `/opt/dod/current` | the installed programs and console |
| `/opt/dod/src` | the source they were built from |
| `/usr/local/bin/dod-server` | the deploy service's admin commands (`dod-server --help`) |
| `/usr/local/bin/dod` | the CLI |

## Sandbox

Apps run in a [bubblewrap](https://github.com/containers/bubblewrap) sandbox with their own cgroup. On Ubuntu 24.04 and later, the installer adds an AppArmor rule that lets bubblewrap work. If the sandbox still can't start, the installer says so and runs apps without it (`RUNTIME_SANDBOX=none` in `dod.env`). See [Isolation and limits](isolation.md).
