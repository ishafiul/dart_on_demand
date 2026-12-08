# Install on a server

You need a Linux server with systemd: Debian, Ubuntu or Fedora (any current release), on x86_64 or arm64. 1 GB of memory is enough to run it; the apps need what they use on top.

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

The installer downloads the latest [release](https://github.com/ishafiul/dart_on_demand/releases): the node, the deploy service, `dod` and the console, built by GitHub Actions. It checks the download against the release's `SHA256SUMS`, and the Dart SDK the node runs apps with against the checksum Dart publishes, so it installs nothing it didn't verify. It takes seconds, and needs no compilers.

Each release also has a build attestation, if you want to check where a file came from:

```sh
gh attestation verify dod-server-linux-x64.tar.gz --repo ishafiul/dart_on_demand
```

`--from-source` builds instead, as before: Rust and Node are downloaded into `/opt/dod/toolchain`, away from the rest of the system, and the first build takes several minutes and about 4 GB of memory.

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
| `--version TAG` | the release to install, like `v0.4.0` | the latest |
| `--from-source` | build from source instead of downloading a release | |
| `--branch NAME` | the git branch to build (implies `--from-source`) | `main` |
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

On your own computer, get `dod` from the latest release (`macos-arm64`, `macos-x64`, `linux-x64` or `linux-arm64`):

```sh
curl -fsSL https://github.com/ishafiul/dart_on_demand/releases/latest/download/dod-cli-macos-arm64.tar.gz \
  | sudo tar -xz -C /usr/local/bin dod
dod --version
```

Or build it from this repository: `cargo install --path crates/cli`. Then:

```sh
dod login --api https://deploy.example.com    # opens the browser to sign in
cd my_server && dod deploy                     # prints the app's address when it's live
```

`dod deploy` builds for the server's platform on its own, so deploying from a Mac to a Linux server works (see [Deploying](deploying.md)). It must compile with the Dart version the server runs (3.14.1 for now), and says so if yours differs. Either have that version on your PATH, or run `./build.sh` once in the repository: it downloads it into `.cache/dart-sdk`, where `dod` finds it.

## Day to day

- **Add people:** `sudo dod-server user add bob@example.com` prints a link for them to set a password. Admins can also run `dod user add`. See [Accounts, teams and the console](accounts.md).
- **Logs:** `journalctl -u dod-api -u dod-node -f`.
- **Change settings:** edit `/etc/dod/dod.env`, then `sudo systemctl restart dod-api dod-node`. Every setting is in [Settings](settings.md).
- **Update:** run the installer again: it installs the latest release. Settings and data stay. `--version v0.4.0` installs a given one, older ones included.
- **Which version:** `dod-server --version`, or `readlink /opt/dod/current`.
- **Roll back the install:** the last three releases are in `/opt/dod/releases`. Point `/opt/dod/current` at an older one and restart the services, or run the installer with `--version`.
- **Moving from a source install:** run the installer without `--from-source`. `/opt/dod/toolchain` and `/opt/dod/src` aren't used after that; remove them to free a few GB.

## What goes where

| Path | |
|---|---|
| `/etc/dod/dod.env` | settings for both services |
| `/etc/dod/node.env` | this machine's node token |
| `/var/lib/dod` | data: accounts (`api.db`), the secrets key (`secret.key`), apps and their stored data. Back up `api.db` and `secret.key` |
| `/opt/dod/current` | the installed release: programs, console, the Dart SDK apps run on |
| `/opt/dod/releases` | it and the two before it |
| `/opt/dod/src` | the source, with `--from-source` |
| `/usr/local/bin/dod-server` | the deploy service's admin commands (`dod-server --help`) |
| `/usr/local/bin/dod` | the CLI |

## Sandbox

Apps run in a [bubblewrap](https://github.com/containers/bubblewrap) sandbox with their own cgroup. On Ubuntu 24.04 and later, the installer adds an AppArmor rule that lets bubblewrap work. If the sandbox still can't start, the installer stops: without it, one app could read another's secrets. Fix the machine (unprivileged user namespaces), or pass `--no-sandbox` if you'll only run apps you trust.

Apps with network access can't reach this machine's own services (the deploy service, other apps' ports, a local database) or the cloud's metadata service: a firewall rule (nftables) blocks those for apps only. Allow a local port with `RUNTIME_APPS_LOCAL_PORTS=6379` in `dod.env`. See [Isolation and limits](isolation.md#the-apps-firewall-servers-installed-with-installsh).
