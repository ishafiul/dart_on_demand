# Install on a server

You need a Linux server with systemd: Debian, Ubuntu or Fedora (any current release), on x86_64 or arm64. 1 GB of memory is enough to run it; the apps need what they use on top.

```sh
curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash
```

That's all: no domain needed to start. Add your domains later in the console, under **Domains**, and HTTPS follows on its own (see [Domains and HTTPS](#domains-and-https)).

The installer downloads the latest [release](https://github.com/ishafiul/dart_on_demand/releases): the node, the deploy service, `dod` and the console, built by GitHub Actions. It checks the download against the release's `SHA256SUMS`, and the Dart SDK the node runs apps with against the checksum Dart publishes, so it installs nothing it didn't verify. It takes seconds, and needs no compilers.

Each release also has a build attestation, which says that this repository's release workflow built the file. If the GitHub CLI (`gh`) is installed and signed in for root, the installer checks it too, and stops if it doesn't hold. To check a file yourself:

```sh
gh attestation verify dod-server-linux-x64.tar.gz --repo ishafiul/dart_on_demand
```

`--from-source` builds instead, as before: Rust and Node are downloaded into `/opt/dod/toolchain`, away from the rest of the system, and the first build takes several minutes and about 4 GB of memory.

When it's done, three services are running, and it prints a link to `http://<server ip>/welcome?code=...`: open it to create your admin account in the browser (it works once; see [The first admin](accounts.md#the-first-admin)). Then add your domains under **Domains**, and invite everyone else under **Users**.

| Service | What it does | Port |
|---|---|---|
| `dod-caddy` | [Caddy](https://caddyserver.com): serves the web, gets and renews certificates | 80, 443 |
| `dod-api` | the deploy service and the console | 8100, on 127.0.0.1 |
| `dod-node` | runs the apps | 8080, on 127.0.0.1 |

Allow ports 80 and 443 in your cloud provider's firewall (a security group), if it has one. The installer opens them in `ufw` or `firewalld` when those are on. If something else already listens on port 80 or 443 (nginx, Apache), the installer stops and says so: stop it, or install with `--no-caddy` and keep it (see [Your own proxy](#your-own-proxy)).

## Options

| Option | What it sets | Default |
|---|---|---|
| `--public-ip IP` | the server's public IPv4 address, for the first address and the DNS records the console shows | found by the installer |
| `--no-caddy` | no Caddy: your own proxy or tunnel serves the web (see [Your own proxy](#your-own-proxy)) | Caddy |
| `--caddy` | adds Caddy to a server installed without it, so its domains are set in the console | |
| `--public-url URL`, `--apps-url PATTERN`, `--listen ADDR` | without Caddy: where the console and apps are reached, and the address both services listen on | |
| `--version TAG` | the release to install, like `v0.4.0` | the latest |
| `--from-source` | build from source instead of downloading a release | |
| `--branch NAME` | the git branch to build (implies `--from-source`) | `main` |
| `--no-sandbox` | installs even where apps can't be sandboxed (only for apps you trust) | refuses |
| `--bucket s3://NAME` with `--s3-endpoint URL` | keeps apps in an S3 bucket from the start, so more machines can join (see [Start on S3](#start-on-s3)) | a folder, `/var/lib/dod/bucket` |
| `--s3-region REGION` | the bucket's region (R2: `auto`) | `us-east-1` |
| `--join URL` with `--token TOKEN` | installs only a node, which joins the deploy service at URL (see [More machines](#more-machines)) | |
| `--peer-address ADDR` | how your other machines reach this one, like `10.0.0.5` or `node.example.com:9091` (see [below](#how-the-machines-reach-each-other)) | its public address, port 8091 |
| `--allow-http` | with `--join`: joins over plain HTTP, only for a private network | refuses |
| `--uninstall` | removes the services and programs, keeps settings and data | |
| `--uninstall --purge` | removes everything | |

With Caddy, domains are set in the console, not with options.

## Domains and HTTPS

Until you add a domain, everything is plain HTTP at the server's IP:

- **Console:** `http://<server ip>`
- **Apps:** `http://<app>.<server ip>.sslip.io`, for example `http://shop.203.0.113.5.sslip.io`

[sslip.io](https://sslip.io) is a free service that answers any name ending in an IP address with that IP, so these names reach your server with no setup. The node takes the app's name from the first part of the address. That's fine for trying it out, but don't use real passwords over the internet without HTTPS.

**Adding your domains** (admins), in the console under **Domains**:

1. Type the console's domain, like `deploy.example.com`, and the apps' domain, like `example.com` (each app is then `<app>.example.com`). If people you don't fully trust deploy apps, give the apps a domain of their own, like `example-apps.com`: browsers treat names under one domain as one site, so an app next to the console gets some of the trust they give it. The page shows the two DNS records to add, both pointing at the server's IP:

   | Type | Name | Points to |
   |---|---|---|
   | A | `deploy.example.com` | the server's IP |
   | A | `*.example.com` | the server's IP |

2. Add them at your DNS provider, wait a minute, and press **Save domains**. Each new name is checked first: the server asks for a one-time page through it, so a name that doesn't point here yet is refused with what it points to instead, and nothing changes.
3. Caddy gets a certificate for the console from [Let's Encrypt](https://letsencrypt.org), usually within a minute. The page shows *Getting certificate…* meanwhile, with the last error if a try failed. The deploy service keeps checking until it works, so a certificate that takes longer needs nothing from you.
4. Once HTTPS works, the console moves to `https://deploy.example.com`: invite links, `dod login`, the Fleet page's join command and cookies (now `Secure`) use it, and the server's IP sends visitors there. Sign in again at the new address, and run `dod login --api https://deploy.example.com` on your computer once.

Apps get their certificate the first time someone visits them, so a new app's first request takes a second or two longer. Before getting one, Caddy asks the deploy service whether that app exists, so nobody can make your server request certificates for made-up names. Certificates renew on their own, 30 days before they expire. To be told if one can't be renewed, give an email on the same page.

Apps learn their new address too: those started after the change get it in `APP_URL`. A running app gets it when it next starts.

Changing a domain later works the same way. Clearing the console's domain puts the console back at the server's IP.

Nodes that joined using the server's IP move to the new address by themselves within a minute; until then the Fleet page marks them **Plain HTTP**. Over plain HTTP the server then only answers their reports, nothing with keys or secrets in it. What they sent and got before that could be read on the way: on a network you don't trust, remove and add them again, and [change the bucket's keys](#removing-a-machine-you-lost).

**What it writes:** the domains are kept in the deploy service's database, and it gives Caddy its whole configuration through Caddy's admin socket (`/run/dod-caddy/admin.sock`, readable only by the `dod` user). Caddy keeps the last one it got, and its certificates, in `/var/lib/dod/caddy`. Don't edit `/etc/dod/Caddyfile`: it's only Caddy's very first configuration.

### Domains for single apps

An app can also have domains of its own, like `www.shop.com`: see [Your own domain](deploying.md#your-own-domain). Its team adds them, no admin needed. Caddy gets a certificate only for those that were checked.

### Your own proxy

With `--no-caddy`, the installer adds no Caddy, and both services listen on 127.0.0.1 (or `--listen`). Put your own proxy or tunnel in front, and point:

- your console address (`deploy.example.com`) to `127.0.0.1:8100`
- your apps' addresses (`*.example.com`) to `127.0.0.1:8080`

Then set `API_PUBLIC_URL`, `API_APP_URL` and `RUNTIME_PUBLIC_URL` in `/etc/dod/dod.env` (or `--public-url` and `--apps-url` on the first install) and run `sudo systemctl restart dod-api dod-node`. nginx and Cloudflare Tunnel both work; apps need a wildcard DNS record and certificate. For [an app's own domain](deploying.md#your-own-domain), pass that name to the node as well, with its `Host` header unchanged and a certificate for it. `--listen 0.0.0.0` serves both ports on every interface instead, over plain HTTP, which is fine for a private network.

A server installed before Caddy came with dod keeps its own proxy on updates. To switch, stop that proxy and run the installer with `--caddy`, then add your domains in the console.

## Storage: a folder or S3

A new server keeps apps in a folder, `/var/lib/dod/bucket`. That's all one machine needs. For several machines, the apps must be in a bucket they all reach: any S3-compatible one (RustFS, Cloudflare R2, AWS S3). The console's **Fleet** page shows which one is in use.

The setting lives in `/etc/dod/dod.env`, not the console: both services read it when they start.

### Start on S3

To run on several machines from day one, install the first server with its bucket:

```sh
curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash -s -- \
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
   It needs the console's domain and HTTPS first: joining sends the bucket's S3 keys, the key for app secrets and the node's token. On a private network you can allow plain HTTP instead.
2. Run that command on the new machine, as root. It installs only the node, asks the deploy service for the bucket's settings, and starts.
3. Allow TCP port 8091 in your cloud provider's firewall, on every machine: [they talk to each other there](#how-the-machines-reach-each-other). The installer opens it in `ufw` and `firewalld`.
4. Turn on **Share requests between machines** on the Fleet page: your main server then [sends the new machine visitors](#sharing-requests). Nothing changes in DNS. Until then a machine that joined runs only cron jobs, queues and durable objects.

The node shows up on the Fleet page within seconds, with its version, platform, apps running, CPU and memory. From there:

- **Pause:** the node finishes the requests it's on, stops every app, and takes no more until resumed: the others get them. One that is reached directly answers 503 (with `Retry-After`). Use it before maintenance. It follows within a few seconds, and the page shows *Pausing…* until it has. Its [durable objects](durable-objects.md) move to another node when they are next needed, and their WebSockets reconnect there. A paused node stays paused when it restarts.
- **Resume:** apps start again on their next request.
- **Remove:** its token stops working at once, the other machines cut their connections with it, and the key that opens app secrets in the bucket is replaced. It stops its apps, and the others take over its data. Uninstall it on the machine with `install.sh --uninstall`.

The **main** node, the one on the machine with the deploy service and console, can't be paused or removed: the installer marks it. Only machines that joined can be.

### Sharing requests

With **Share requests between machines** on, visitors still reach your main server, and its node picks the machine for each request. Caddy, certificates and your apps' domains stay as they are. The switch is off until an admin turns it on, also after an update.

| The app | Its requests go to |
|---|---|
| runs on a machine | that machine |
| runs nowhere | the least busy machine, by CPU and memory, which starts it. That's the main server unless another has at least 10 percentage points more free |
| is more than its machines can take | one machine more, up to [`max_nodes`](isolation.md#more-machines-for-one-app) in its `app.toml`. Without it, an app stays on one machine at a time |
| would do with one machine fewer for 30 seconds | the others. The machine added last stops its copies once they're idle |

Only machines that can run the app's build take part: same platform and Dart version, running a release that knows how to share.

**When something fails,** a request is never sent twice once an app may have seen it:

| | What visitors notice |
|---|---|
| A machine is full, paused, updating or restarting | Nothing: the request goes to another one |
| The app doesn't start there | It's tried on one other machine, then the error is shown |
| A machine can't be reached | Nothing, for new requests: they go to another one |
| A connection breaks after the request was sent | `502` for that request |
| A machine dies or goes silent | No new requests go there after 3 seconds, or at once when it refuses connections. Those it was working on end after 10 seconds at most |
| No machine has room | `503` with `Retry-After` |
| The deploy service is down | Nothing: the machines go on with the list they have |
| The main server is down | Everything [that comes through it](#when-the-main-server-is-down) fails |

WebSockets stay on the machine they were opened on, and count as load there. A socket of a [durable object](durable-objects.md) still reaches the machine that owns the object.

**What it costs:** see [Performance](performance.md#requests-shared-between-machines). Traffic of apps on other machines goes through the main server, so count it in that server's bandwidth.

**Close the apps' port on machines that joined.** With `--listen 0.0.0.0` they take requests on port 8080 from anyone, as plain HTTP. That was needed for a load balancer of your own. Once requests come through the main server it isn't, and the Fleet page warns about such machines: replace `RUNTIME_LISTEN=0.0.0.0:8080` with `RUNTIME_PORT=8080` in their `/etc/dod/dod.env` and run `sudo systemctl restart dod-node`.

**With a load balancer of your own** in front of every machine, leave the switch off: each machine serves what it gets. Install the machines with `--listen 0.0.0.0`, and keep port 8080 closed to everyone but the load balancer.

### How the machines reach each other

An app's KV stores, queues, cron jobs and durable objects are each on one machine at a time. When another one needs them, it asks that machine, on TCP port 8091. [Shared requests](#sharing-requests) take the same way. This sets itself up, on servers installed before it existed too, once every machine is updated:

- **Encrypted, with a key per machine:** each machine makes its own key, and the deploy service gives every machine the list of the others. Both sides of a connection (TLS 1.3) must be on it, so the machines can be at different providers, over the internet.
- **Open only when needed:** a machine on its own doesn't listen on the port. Anyone who isn't on the list is turned away before a request is read.
- **A removed machine** is off the list at once, and its open connections are cut. Replacing a machine's token takes it off too, until it joins again with the new one.
- **The list is kept on each machine,** so they still reach each other while the main server is down.

The **Fleet** page shows for each machine whether it reaches the others, and what to do if not:

| It says | What to do |
|---|---|
| `no connection to 203.0.113.7:8091 ...` | Allow TCP port 8091 on that machine: in its own firewall, and in the provider's (a security group) |
| its public address isn't known | On that machine, run the installer again with `--peer-address` and the address the others reach it at |
| `... didn't prove it is eu-1` | Something else answers at that address. Two machines behind one router need a port each: `RUNTIME_PEER_PORT=8092` in one's `dod.env`, and that port forwarded to it |
| its disk is a copy of another's | On the copy: `systemctl stop dod-node`, delete `/var/lib/dod/node`, start it again |
| Connected by hand | `RUNTIME_PEER_LISTEN` or `RUNTIME_PEER_TOKEN` is set in its `dod.env`. That link keeps working, but it's plain HTTP and only reaches machines set up the same way. Remove the `RUNTIME_PEER_*` lines on every machine and restart `dod-node` to use the encrypted one |

An address is taken from where a machine's reports come from. Use `--peer-address` when that's wrong: on a private network, behind NAT, or when the console's domain goes through a proxy like Cloudflare's.

When the main server is down, joined machines keep serving: see [When the main server is down](#when-the-main-server-is-down).

`dod node list`, `dod node pause <name>` and `dod node resume <name>` do the same from the CLI.

### Removing a machine you lost

A machine that joined holds the bucket's S3 keys, and could read the secrets of every app. If it was stolen, broken into, or isn't yours any more:

1. **Remove** it on the Fleet page.
2. At your storage provider, make new S3 keys for the bucket. Keep the old ones for now.
3. On the main server, `sudo dod-server bucket keys`: it asks for the new keys, checks them, saves them and restarts the services.
4. On each machine that joined, get them too: `curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash -s -- --join https://deploy.example.com`. It uses the token it has.
5. Delete the old keys at the provider. Only now is the machine cut off from the bucket.
6. Change the secrets themselves (`dod env set`), such as database passwords: the machine may have read the old values. If you connected the machines by hand with `RUNTIME_PEER_TOKEN`, change it on every one too.

## When the main server is down

The deploy service, the console and Caddy run on one machine, the main server. The machines that joined need it for changes, not for serving:

| | On machines that joined, while the main server is down |
|---|---|
| Requests to apps | Work, also for apps that must be started first |
| KV, durable objects, queues, cron jobs | Work: they are in the bucket. What the main server was working on moves to another machine once its claim on it runs out |
| Apps with secrets (`dod env`) | Work: the values are in the bucket, sealed, and each machine keeps the key ([secrets](secrets.md)) |
| A machine that restarts | Comes back with all of the above |
| Deploys, rollbacks, `dod env`, sign-in, the console | Wait |
| Adding, pausing or updating machines | Wait |
| Alerts and log drains | Nothing is sent, also not about the outage: watch `https://<your console>/health` from elsewhere |
| Logs and numbers of apps | Kept in each node's memory and sent when it's back. A long outage loses some of them |

There is no time limit: nothing a node needs to serve expires. Without the service it reads the bucket every 30 seconds.

**What makes requests reach them:** a load balancer or DNS of your own that knows every machine. If your apps' domain leads only to the main server, its Caddy and the router are down too, also with [shared requests](#sharing-requests), and visitors get nothing until you point it elsewhere or [take over](#take-over-from-a-lost-main-server). With one machine, everything is down with it.

### Take over from a lost main server

A machine that joined can become the main server in a few minutes, with the accounts, tokens, domains and secrets of the old one. You need the **recovery key**, so [save it](#backups) before you need it.

On that machine:

```sh
curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash -s -- --take-over
```

It asks for the recovery key, puts back the newest backup from the bucket, and starts the deploy service, the console and Caddy. Its node goes on serving. Then:

1. Point the console's domain at this machine, and the apps' domain if it led to the old one. Certificates come by themselves once DNS has changed. A low TTL on these records (such as 5 minutes) makes that quick.
2. The other machines find it through the console's domain. If they joined by IP address, run the join command from the Fleet page on them again.
3. Copy your own changes in `/etc/dod/dod.env` from the old server, like the email settings, if you have them: they aren't in the backup.

With your own proxy instead of Caddy, add `--no-caddy --public-url https://deploy.example.com --apps-url 'https://{app}.example.com'`. If your backups go to another bucket, put the `API_BACKUP_BUCKET` settings into this machine's `dod.env` first.

**What you lose:** with S3, changes from the last minute or so. The deploy service copies its data to the bucket within a minute of a change (less often when its database is large), beside the daily backups. A deploy from that last minute still runs, as the apps themselves are in the bucket; a new app from then belongs to no team until `sudo dod-server app adopt <team>`.

**If the old server comes back,** its deploy service sees in the bucket that another one took over, and stops within a minute, so the two never work on the same apps for long. `journalctl -u dod-api` says so. To use the machine again, uninstall (`install.sh --uninstall --purge`) and join it like any other. To go back to it instead, stop the new one (`sudo systemctl disable --now dod-api`), then on the old one `sudo dod-server take-over` and `sudo systemctl restart dod-api`: changes made meanwhile are lost, unless you run `sudo dod-server restore latest --replace` there instead.

**Why no automatic takeover?** One machine can't tell a server that is down from one it can't reach, and two deploy services at once do more harm than a few minutes without deploys. Your apps don't wait for it either way.

## Updates

The **Fleet** page shows the release this server runs and, when there's a newer one, **Update every machine to v…**. The deploy service checks GitHub for the latest release every hour, and **Check now** on that page does it at once. For admins, **Fleet** in the menu is marked when there is one.

When you start an update:

1. Each machine that joined hears about it within seconds, in the answer to its regular report. Its node writes the release into `/var/lib/dod/node/update-request`.
2. A root-owned systemd unit watching that file (`dod-update.path`, from the installer) runs that release's own installer with `--version`. That's the same as running it by hand, with the same checks against the release's checksums. The machine restarts its node, so its apps restart once. Machines take turns: the next one starts when this one is back with the new release, when it failed, or after 10 minutes. With [shared requests](#sharing-requests), the others take its visitors meanwhile.
3. Once every other online machine runs the new release, this server's machine goes last. That restarts the deploy service and the console, which reconnects by itself.

Each app's request count, cold starts, last request, analytics and logs go on where they were: a node that stops first sends the deploy service what it has left, and the counts of all machines are kept in its database. If the deploy service doesn't answer for 5 seconds at that moment, the requests, logs and output that the node hadn't sent yet are lost.

Each machine shows its state on the page: *Update queued*, *Updating…*, or the reason it failed (for example, it couldn't download the release). The update ends by itself once every machine runs the release. Machines that are offline update when they're back. **Stop updating** stops telling machines to start; one already updating finishes. To retry failed machines, start the update again.

The unit only installs an official release (`vX.Y.Z`) newer than the one installed, from this project's GitHub repository. So the request file, which the `dod` user writes, can't make it install anything else or go back to an older release. To roll back, use the installer with `--version` by hand. Logs: `journalctl -u dod-update`.

Machines installed before this feature have no update unit, and show *Update by hand*: run the installer on them once, and from then on they update from the console. `API_UPDATE_CHECK=off` turns the check off, and `API_RELEASES_REPO=owner/name` checks a fork's releases instead.

## Backups

The deploy service has data that is nowhere else: accounts, teams, tokens, domains, the encrypted app secrets, and the key that opens those. It makes a backup of all that every day, in `backups/` in the bucket, and keeps the last 14. With S3 it also keeps a copy of the latest changes there, at most a minute or so old, which `restore latest` uses when it's newer. Apps and their stored data aren't part of it, as they are in the bucket itself. What apps logged isn't either.

Each backup is encrypted with this server's **recovery key**. Print it once and keep it somewhere else, like a password manager:

```sh
sudo dod-server backup key
```

Without that key, no backup can be opened, by you or by anyone who gets into the bucket. The console's **Backups** page (admins) lists the backups, and every console page warns admins when the last one is over two days old or nobody has printed the key yet.

If your apps are in a folder on the server and not on S3, the backups are in that folder too, and are lost with the machine. Send them to a bucket with `API_BACKUP_BUCKET` in `dod.env` (see [the settings](accounts.md)), or copy one off the server now and then:

```sh
ssh my-server sudo dod-server backup --to - > dod.backup
```

### Restore

```sh
sudo dod-server restore latest               # the newest one this recovery key opens
sudo dod-server restore ./dod.backup         # a file
sudo dod-server backup list                  # their names, to restore an older one
```

It asks for the recovery key and stops the services meanwhile. On a server that has accounts, add `--replace`. The files that were there stay beside the new ones, with `.before-` and the time in their names. A backup that can't be opened or is damaged changes nothing.

Everything is as it was when the backup was made: a password changed, a token revoked or a person removed after that is back, so check **Users** and **Tokens**. Everyone has to sign in again. Apps deployed since keep running. If one of them was new, give it back to its team with `sudo dod-server app adopt <team>`.

### Move to a new server

1. Stop the old server if it still runs, so that the two don't work on the same apps: `sudo systemctl disable --now dod-api dod-node`. That also saves what apps stored last to the bucket.
2. Install on the new server with the same `--bucket` and S3 settings, and with a release at least as new as the old one's. If the apps are in a folder, copy it over first: `/var/lib/dod/bucket`, owned by the `dod` user.
3. Don't create an account there. Run `sudo dod-server restore latest`. The new machine takes the old one's place on the Fleet page.
4. Point your domains' DNS records at the new server's address. Certificates come by themselves.
5. Copy any changes you made in `/etc/dod/dod.env`, like the email settings. They aren't in the backup.

Machines that joined find the new server through its domain. If they joined by IP address, run the join command from the Fleet page on them again.

If the new server is a machine that joined already, [one command](#take-over-from-a-lost-main-server) does steps 2 and 3.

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

### With an AI assistant

An assistant can do the login, the app and the deploy. Give it `dod` as tools, and the skill that explains them (Claude Code here; [others](ai.md#set-it-up)):

```sh
claude mcp add --scope user dod -- dod mcp
npx skills add ishafiul/dart_on_demand -g
```

Then ask: *"Set up dod for https://deploy.example.com and deploy this project"*.

## Day to day

- **Add people:** in the console, under **Users** (admins). Teams are under **Teams**. See [Accounts, teams and the console](accounts.md).
- **Logs:** `journalctl -u dod-api -u dod-node -u dod-caddy -f`.
- **Change settings:** edit `/etc/dod/dod.env`, then `sudo systemctl restart dod-api dod-node`. Every setting is in [Settings](settings.md).
- **Update:** from the console's **Fleet** page, or run the installer again on each machine (see [Updates](#updates)). Settings and data stay. `--version v0.4.0` installs a given release, older ones included.
- **Which version:** `dod-server --version`, or `readlink /opt/dod/current`.
- **Roll back the install:** the last three releases are in `/opt/dod/releases`. Point `/opt/dod/current` at an older one and restart the services, or run the installer with `--version`.
- **Moving from a source install:** run the installer without `--from-source`. `/opt/dod/toolchain` and `/opt/dod/src` aren't used after that; remove them to free a few GB.

## What goes where

| Path | |
|---|---|
| `/etc/dod/dod.env` | settings for both services |
| `/etc/dod/node.env` | this machine's node token |
| `/etc/dod/Caddyfile` | Caddy's first configuration only; the deploy service gives it the real one |
| `/var/lib/dod` | data: accounts and domains (`api.db`), the secrets key (`secret.key`), apps and their stored data, Caddy's certificates (`caddy/`), the key for [backups](#backups) (`backup.key`), and `setup-code` until the first admin exists |
| `/opt/dod/current` | the installed release: programs, console, the Dart SDK apps run on |
| `/opt/dod/releases` | it and the two before it |
| `/opt/dod/caddy` | Caddy, downloaded from its releases and checked against their SHA-512 |
| `/opt/dod/src` | the source, with `--from-source` |
| `/usr/local/bin/dod-server` | the deploy service's server commands: `bucket move`, `bucket keys`, `backup`, `restore`, `node add`, `app adopt`, `user recover`, `take-over` (`dod-server --help`) |
| `/usr/local/bin/dod` | the CLI |
| `/usr/local/lib/dod/update` | run by `dod-update.service` when the console asks this machine to update |

## Sandbox

Apps run in a [bubblewrap](https://github.com/containers/bubblewrap) sandbox with their own cgroup. On Ubuntu 24.04 and later, the installer adds an AppArmor rule that lets bubblewrap work. If the sandbox still can't start, the installer stops: without it, one app could read another's secrets. Fix the machine (unprivileged user namespaces), or pass `--no-sandbox` if you'll only run apps you trust.

Apps with network access can't reach this machine's own services (the deploy service, other apps' ports, a local database) or the cloud's metadata service: a firewall rule (nftables) blocks those for apps only. Allow a local port with `RUNTIME_APPS_LOCAL_PORTS=6379` in `dod.env`. On new installs they can't reach other machines on private networks either, such as a database at `10.0.0.5`, until you list them in `RUNTIME_APPS_PRIVATE_ALLOW`. See [Isolation and limits](isolation.md#the-apps-firewall-servers-installed-with-installsh).
