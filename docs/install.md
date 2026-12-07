# Install on a server

You need a Linux server with systemd: Debian, Ubuntu or Fedora, on x86_64 or arm64, with about 4 GB of memory for the build.

**No domain yet?** Start without one (see [No domain yet](#no-domain-yet)):

```sh
curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash -s -- --listen 0.0.0.0
```

**With a domain:**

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
| `--apps-url PATTERN` | where apps are reached, with `{app}` for the name | `http://{app}.<ip>.sslip.io:8080` with `--listen 0.0.0.0`, else `http://{app}.localhost:8080` |
| `--listen ADDR` | the address both services listen on | `127.0.0.1` |
| `--public-ip IP` | the server's public IPv4 address, used with `--listen 0.0.0.0` | found by the installer |
| `--branch NAME` | the git branch to build | `main` |
| `--no-sandbox` | installs even where apps can't be sandboxed (only for apps you trust) | refuses |
| `--uninstall` | removes the services and programs, keeps settings and data | |
| `--uninstall --purge` | removes everything | |

`--public-url` and `--apps-url` apply to the first install. After that, edit `/etc/dod/dod.env`.

## No domain yet

DNS only turns names into IP addresses, so you never need a DNS record per app or per port. Until you have a domain, `--listen 0.0.0.0` with no URLs works out of the box:

- **Console:** `http://<server ip>:8100`
- **Apps:** `http://<app>.<server ip>.sslip.io:8080`, for example `http://shop.203.0.113.5.sslip.io:8080`

[sslip.io](https://sslip.io) is a free service that answers any name ending in an IP address with that IP, so these names reach your server with no setup. The node takes the app's name from the first part of the address. A bare IP can't name an app, which is why apps need a name like this.

The installer finds the server's public IP by itself. If it picks the wrong one (for example a private address), pass `--public-ip`. Open ports 8100 and 8080 in your cloud firewall.

This is plain HTTP, meant for trying it out. Don't use real passwords over the internet without HTTPS.

**Adding a domain later:** point `deploy.example.com` and `*.example.com` at the server (two DNS records, once), set up HTTPS (below), then change `API_PUBLIC_URL`, `API_APP_URL` and `RUNTIME_PUBLIC_URL` in `/etc/dod/dod.env` and run `sudo systemctl restart dod-api dod-node`. Your apps and accounts stay. Invite links you already sent still point to the old address.

## HTTPS

By default both services listen on 127.0.0.1, so nothing is reachable from outside until you put a proxy or tunnel in front. Point:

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

`dod deploy` builds for the server's platform on its own, so deploying from a Mac to a Linux server works (see [Deploying](deploying.md)). It must compile with the Dart version the server runs (3.14.1 for now), and says so if yours differs. Either have that version on your PATH, or run `./build.sh` once in the repository: it downloads it into `.cache/dart-sdk`, where `dod` finds it.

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

Apps run in a [bubblewrap](https://github.com/containers/bubblewrap) sandbox with their own cgroup. On Ubuntu 24.04 and later, the installer adds an AppArmor rule that lets bubblewrap work. If the sandbox still can't start, the installer stops: without it, one app could read another's secrets. Fix the machine (unprivileged user namespaces), or pass `--no-sandbox` if you'll only run apps you trust.

Apps with network access can't reach this machine's own services (the deploy service, other apps' ports, a local database) or the cloud's metadata service: a firewall rule (nftables) blocks those for apps only. Allow a local port with `RUNTIME_APPS_LOCAL_PORTS=6379` in `dod.env`. See [Isolation and limits](isolation.md#the-apps-firewall-servers-installed-with-installsh).
