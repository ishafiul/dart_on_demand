# Install on a server

You need a Linux server with systemd: Debian, Ubuntu or Fedora (any current release), on x86_64 or arm64. 1 GB of memory is enough to run it; the apps need what they use on top.

**No domain yet?** Start without one (see [No domain yet](#no-domain-yet)):

```sh
curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash -s -- --listen 0.0.0.0
```

**With a domain:**

```sh
curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash -s -- \
  --public-url https://deploy.example.com \
  --apps-url 'https://{app}.example.com'
```

The installer downloads the latest [release](https://github.com/ishafiul/dart_on_demand/releases): the node, the deploy service, `dod` and the console, built by GitHub Actions. It checks the download against the release's `SHA256SUMS`, and the Dart SDK the node runs apps with against the checksum Dart publishes, so it installs nothing it didn't verify. It takes seconds, and needs no compilers.

Each release also has a build attestation, if you want to check where a file came from:

```sh
gh attestation verify dod-server-linux-x64.tar.gz --repo ishafiul/dart_on_demand
```

`--from-source` builds instead, as before: Rust and Node are downloaded into `/opt/dod/toolchain`, away from the rest of the system, and the first build takes several minutes and about 4 GB of memory.

When it's done, two services are running, and it prints a link: open it to create your admin account in the browser (it works once; see [The first admin](accounts.md#the-first-admin)). Then invite everyone else from the console, under **Users**.

| Service | What it does | Port |
|---|---|---|
| `dod-api` | the deploy service and the console | 8100 |
| `dod-node` | runs the apps | 8080 |

## Options

| Option | What it sets | Default |
|---|---|---|
| `--public-url URL` | where people open the console and API | `http://<listen address>:8100` |
| `--apps-url PATTERN` | where apps are reached, with `{app}` for the name | `http://{app}.<ip>.sslip.io:8080` with `--listen 0.0.0.0`, else `http://{app}.localhost:8080` |
| `--listen ADDR` | the address both services listen on | `127.0.0.1` |
| `--public-ip IP` | the server's public IPv4 address, used with `--listen 0.0.0.0` | found by the installer |
| `--version TAG` | the release to install, like `v0.4.0` | the latest |
| `--from-source` | build from source instead of downloading a release | |
| `--branch NAME` | the git branch to build (implies `--from-source`) | `main` |
| `--no-sandbox` | installs even where apps can't be sandboxed (only for apps you trust) | refuses |
| `--bucket s3://NAME` with `--s3-endpoint URL` | keeps apps in an S3 bucket from the start, so more machines can join (see [Start on S3](#start-on-s3)) | a folder, `/var/lib/dod/bucket` |
| `--s3-region REGION` | the bucket's region (R2: `auto`) | `us-east-1` |
| `--join URL` with `--token TOKEN` | installs only a node, which joins the deploy service at URL (see [More machines](#more-machines)) | |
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

## Storage: a folder or S3

A new server keeps apps in a folder, `/var/lib/dod/bucket`. That's all one machine needs. For several machines, the apps must be in a bucket they all reach: any S3-compatible one (RustFS, Cloudflare R2, AWS S3). The console's **Fleet** page shows which one is in use.

The setting lives in `/etc/dod/dod.env`, not the console: both services read it when they start.

### Start on S3

To run on several machines from day one, install the first server with its bucket:

```sh
curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash -s -- \
  --public-url https://deploy.example.com \
  --bucket s3://dod-production --s3-endpoint http://10.0.0.5:9000
```

- **Any bucket name**, following S3's rules: 3-63 lowercase letters, digits, dots and hyphens. Give each setup its own bucket.
- **The keys** are asked for on the terminal, or read from `DOD_S3_ACCESS_KEY_ID` and `DOD_S3_SECRET_ACCESS_KEY`, so they stay out of your shell history.
- **Checked first:** before anything starts, the installer creates the bucket if it doesn't exist, then writes, reads and deletes a test object. Wrong keys or an unreachable endpoint stop it there, with nothing set up. `dod-server bucket check s3://<name>` runs the same check later.
- **The endpoint** must be reachable from every machine you'll add: a RustFS on this server needs its network address (`http://10.0.0.5:9000`), not `127.0.0.1`.
- **Only for a first install.** On an installed server, `--bucket` is refused unless it's the bucket in use: move the apps instead (below).

Each new machine then joins with one command from the Fleet page (see [More machines](#more-machines)).

### Move to S3 later

On a server that keeps its apps in the folder:

```sh
sudo dod-server bucket move s3://apps
```

It asks for the endpoint, region and keys (or reads `TO_S3_ENDPOINT`, `TO_AWS_REGION`, `TO_AWS_ACCESS_KEY_ID` and `TO_AWS_SECRET_ACCESS_KEY`), then:

1. stops `dod-api` and `dod-node`, so nothing changes meanwhile (apps are down while it copies),
2. copies every object, checking each one arrived (the bucket is created if it doesn't exist),
3. writes `RUNTIME_BUCKET` and the S3 settings into `dod.env`,
4. starts both services again.

If the copy fails, the settings stay as they were and the services start on the old folder; run it again to retry. The old folder is kept: delete it once everything works. Accounts and teams are in `api.db`, not the bucket, so they don't move. `dod-server bucket copy <to>` only copies, without changing settings.

## More machines

With the apps in S3, any Linux machine can run them too:

1. On the console's **Fleet** page, **Add a machine** and give it a name. You get one command with its token.
2. Run that command on the new machine, as root. It installs only the node, asks the deploy service for the bucket's settings, and starts. Add `--listen 0.0.0.0` to serve on every interface.
3. Point your load balancer (or DNS) at every node's port 8080.

The node shows up on the Fleet page within seconds, with its version, platform, apps running, CPU and memory. From there:

- **Pause:** the node finishes the requests it's on, stops every app, and answers 503 (with `Retry-After`) until resumed, so a load balancer's health check moves traffic to the others. Use it before maintenance. It follows within a few seconds, and the page shows *Pausing…* until it has. A paused node stays paused when it restarts.
- **Resume:** apps start again on their next request.
- **Remove:** its token stops working at once. Uninstall it on the machine with `install.sh --uninstall`.

The **main** node, the one on the machine with the deploy service and console, can't be paused or removed: the installer marks it. Only machines that joined can be.

**When the main server is down,** joined machines keep serving:

- apps without secrets, as usual; they re-read the bucket every few seconds instead of hearing about changes;
- apps with secrets (`dod env`), with the values they last fetched, kept in memory only (never on disk), as long as the secrets haven't changed since. A machine that restarted during the outage has nothing remembered, so those apps start once the main server is back.

Deploys, rollbacks and pausing wait for it.

`dod node list`, `dod node pause <name>` and `dod node resume <name>` do the same from the CLI.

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

- **Add people:** in the console, under **Users** (admins). Teams are under **Teams**. See [Accounts, teams and the console](accounts.md).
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
| `/var/lib/dod` | data: accounts (`api.db`), the secrets key (`secret.key`), apps and their stored data, and `setup-code` until the first admin exists. Back up `api.db` and `secret.key` |
| `/opt/dod/current` | the installed release: programs, console, the Dart SDK apps run on |
| `/opt/dod/releases` | it and the two before it |
| `/opt/dod/src` | the source, with `--from-source` |
| `/usr/local/bin/dod-server` | the deploy service's server commands: `bucket move`, `node add`, `app adopt` (`dod-server --help`) |
| `/usr/local/bin/dod` | the CLI |

## Sandbox

Apps run in a [bubblewrap](https://github.com/containers/bubblewrap) sandbox with their own cgroup. On Ubuntu 24.04 and later, the installer adds an AppArmor rule that lets bubblewrap work. If the sandbox still can't start, the installer stops: without it, one app could read another's secrets. Fix the machine (unprivileged user namespaces), or pass `--no-sandbox` if you'll only run apps you trust.

Apps with network access can't reach this machine's own services (the deploy service, other apps' ports, a local database) or the cloud's metadata service: a firewall rule (nftables) blocks those for apps only. Allow a local port with `RUNTIME_APPS_LOCAL_PORTS=6379` in `dod.env`. See [Isolation and limits](isolation.md#the-apps-firewall-servers-installed-with-installsh).
