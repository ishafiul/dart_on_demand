# Accounts, teams and the console

`api` (in `crates/api`) is what `dod` talks to once you've signed in:
- It holds the bucket's keys; users get tokens.
- It checks who may deploy what: apps belong to teams, and a team can deploy only builds it uploaded itself.
- It checks every upload's SHA-256, size and format before it reaches the bucket.
- It runs one deploy at a time per app, and keeps an audit log.

Nodes don't change: they keep reading the bucket.

```sh
cargo build --release -p api
./target/release/api                                    # serve on API_ADDR (127.0.0.1:8100); docs at /docs
                                                        # the first time, it prints a link to create the admin
./target/release/api app adopt you                      # give a team the apps already in the bucket with no owner

dod login --api http://127.0.0.1:8100   # opens the browser: sign in, allow access, done
                                        # (browser on another machine: paste the address it ends on)
dod whoami                              # you, your teams, and what this token may do
dod logout                              # revokes this machine's token
dod team create acme                    # a team; you're its owner (or in the console, under Teams)
dod team add acme bob@example.com       # add a member (--owner to let them manage members)
dod team accept acme                    # join a team that added you (dod team list shows them)
dod team rename acme acme-inc           # its apps keep their addresses
dod team delete acme-inc                # a team without apps (it asks for the name)
dod deploy --team acme                  # a new app goes to a team (default: your only team)
dod history hello                       # who deployed, rolled back or removed it
dod token create ci --expires 90 --app shop --scope "apps:read apps:deploy"   # a token for CI: DOD_API=... DOD_TOKEN=... dod deploy
dod token list / dod token revoke 3
dod logout
```

## The first admin

A new server has no accounts. When the deploy service starts without any, it makes a one-time setup code, saves it in `setup-code` next to its secrets key (`/var/lib/dod/setup-code` on a server from `install.sh`), and prints a link with it:

```
  No accounts yet. Create the first admin in the browser:
    https://deploy.example.com/welcome?code=9432ff18...
```

The installer prints the same link when it's done. Open it, pick your email and password, and you're signed in to the console as the admin. The link works once; the code is deleted when it's used. Anyone who reaches the server before you would need the code too, so they can't take it over. Lost the link? `sudo cat /var/lib/dod/setup-code`, then open `/welcome` and paste it.

## Managing people in the console

Everything about accounts and teams is in the console. There are no CLI commands for it.

- **Users** (admins only): everyone who can sign in, whether they've set a password yet, and their teams.
  - **Invite someone:** their email, and whether they're an admin. They get an account with a personal team and a link to set their password (emailed when the server sends email, and shown to copy either way). The link works once, for 7 days.
  - **New invite link / Reset password:** a fresh link, for an expired invite or a forgotten password. Using it ends the account's other sessions and links, and revokes its API tokens.
  - **Change email:** gives someone another address to sign in with, at once and without a link. Check that it's theirs: whoever reads its mail can reset the password.
  - **Make admin / Remove admin:** there's always at least one admin. Password links a former admin made for others stop working. The nodes they added keep their tokens, which they have seen: the Fleet page marks those, and **New token** replaces one (run the command it shows on the machine).
  - **Require two-step sign-in:** for nobody, admins or everyone (see [Two-step sign-in](#two-step-sign-in)). **Reset two-step** turns it off for someone who lost their app and their recovery codes.
  - **Remove:** signs them out everywhere and revokes their tokens. It's refused for yourself, for the only owner of a team others are in (make someone else an owner first), and for the only member of a team that still has apps. Their personal team goes too when nothing is left in it.
- **Teams:** your teams and their members. Owners (and admins) add people who have an account, switch them between member and owner, and remove them; anyone can leave. Someone an owner adds is in the team once they accept, on their Teams page or with `dod team accept`; until then nothing they deploy can go to it. Someone an admin adds is in at once. A team always keeps one owner. Owners also rename a team, and delete one that has no apps left: that ends the API tokens for it. Commands and CI jobs with `--team` need a renamed team's new name. The switcher at the top of the sidebar picks whose apps, stores, queues and jobs the console shows: one team's, or all of yours.
- **All teams** (admins only): every team on the server, who owns it and its apps, also those you aren't in. Open an app from there, or manage the team as if you owned it.
- **Account:** the browsers you're signed in with (which browser, from which address, when last used), and a button to sign out one or all the others. Do that if you see one you don't know, and change your password. API tokens are on the Tokens page.
- **Account, two-step sign-in:** set it up, make new recovery codes, or turn it off.
- **Account, email address:** change the address you sign in with. A link goes to the new one, and nothing changes until you open it (within a day). The old address is told, and unused password links stop working. It needs a server that [sends email](#email).
- **Account, password:** change your password. That signs you out everywhere else and cancels unused password links; tick **Also revoke my API tokens** if someone else may know the old one.
- **Account, other ways to sign in:** connect your account at GitHub, Google or your company's sign-in service, or disconnect it (see [Signing in with another service](#signing-in-with-another-service)).
- **Tokens:** tokens for CI and other machines, for all your teams' apps, one team's or one app. Deploys [from GitHub](github.md) need none.

## Audit log

Every change is recorded: who made it, when, and to what.

- **The server's log** (admins, **Audit log** in the console): sign-ins to the console and with `dod login`, accounts, teams, tokens, secrets (their names, never values), changes to stored data (which store, not which keys), domains, nodes, updates, backups, and everything done to apps.
- **A team's log** (its owners, **Audit log** on the Teams page): who changed the team, its members, its apps and their secrets and domains, and the tokens for only that team or its apps. Sign-ins aren't in it, nor are tokens for everything someone can reach: those are in the server's log.
- **An app's history** is on its page and in `dod history`.

Both logs can be narrowed to one kind of change or one person. A sign-in says the browser and the address. A failed sign-in isn't recorded by itself, since anyone can cause as many as they like, but an account or address that gets [locked out](#signing-in) by them is. Entries stay when an account, a team or an app is deleted, for `API_KEEP_EVENTS` days (365).

In the API: `GET /v1/audit-log` and `GET /v1/teams/{team}/audit-log`, 100 entries at a time, with `about`, `by` and `before` (the last entry's `id`, for the next ones).

## Team quotas

An admin can limit what each team uses, all its apps together, so that one team can't fill the server. In the console, under **Quotas**: a default for every team (personal teams too), and per team its own number, or no limit. A new install has none. Members see what their team uses, and its limits, on the Teams page.

| Quota | What counts | When it's reached |
|---|---|---|
| Apps | every app the team has, offline ones too | a new app is refused |
| Memory | the memory limits of its live apps added up, one copy of each, whether they run or sleep. Static sites use none | a deploy or a roll back that needs more is refused |
| Builds | builds, static files and native libraries its versions use, and new uploads | an upload is refused. Deleting versions makes room once the daily cleanup has seen that nothing uses their files |
| Stored data | KV, durable objects and queues | writes that need more room get `507`; reads and deletes keep working |
| KV writes | puts and deletes this calendar month (UTC), durable objects too | writes get `429` until the 1st; reads keep working |

- **Nothing is taken away.** A team over a new limit keeps what it has and what runs; it only can't add more. A new version of an app that asks for no more memory than the live one always deploys.
- **Stored data and KV writes are counted by the nodes**, which tell the deploy service every few seconds, so a team can go a little over before its writes stop. A node of an older version doesn't count them: update every machine. The [limits per app](kv.md) hold too.
- **In the API:** `GET` and `PUT /v1/quotas` (the default, and every team), and `/v1/teams/{team}/quota`. In a quota, leaving a value out means the default, and `-1` no limit.

## Signing in

Failed sign-ins are limited, so passwords can't be guessed at speed: 10 per account and 30 per client address (for IPv6, per /64 network) in 15 minutes, after which that account or address gets `429 Too Many Requests` (with `Retry-After`) until the 15 minutes are up, even with the right password. Behind a proxy on the same machine (Caddy, nginx, cloudflared), the client's address is the last one in `X-Forwarded-For`. At most half the cores check passwords at once, so a flood of sign-ins can't take the server's CPU.

`dod login` works like `wrangler login`:

```
$ dod login
Opened a browser to sign in. If it didn't open, visit:
  https://deploy.example.com/oauth/authorize?...
Waiting for you to allow access…

Successfully logged in as bob@example.com on https://deploy.example.com
Permissions: apps:read, apps:deploy, env:write, teams:write, tokens:write
```

What happens:
1. **Sign in:** you sign in on the service's page with your email and password. The password is set from the invite link and is stored as an Argon2id hash. The CLI never sees it.
2. **Consent:** a page shows which machine is asking ("dod on bobs-laptop") and what it will be able to do. You click **Allow** or **Deny**.
3. **The token:** the browser goes back to `dod` on a random port at `127.0.0.1` with a one-time code. `dod` exchanges the code for a token named after the machine, and only gets the permissions you approved.

**Browser on another machine** (`dod login` on a server, the browser on your laptop): after **Allow**, the browser goes to `127.0.0.1` on the laptop, where nothing is listening, so the page doesn't load. Its address still holds the code: copy `http://127.0.0.1:<port>/callback?code=...` from the address bar and paste it into the terminal. `dod` checks it belongs to this login (its `state`) and exchanges the code the same way.

**Tokens made in the console** (`dod login --paste`) can't have the `admin` scope, so they can't add users. Sign in with `dod login` for that.

This is OAuth 2 with PKCE and a loopback redirect, which is what `gh`, `gcloud` and Wrangler use. Why it's safe:
- **The code is useless on its own:** it only works with a secret that never leaves `dod`, and only once.
- **The redirect can't leave the machine:** it can only go to `127.0.0.1`.
- **The pages are hardened:** they can't be framed, their forms carry a CSRF token, and the session cookie is `HttpOnly` and `SameSite`. Over HTTPS its name starts with `__Host-`, so an app on a sibling domain can't set one. Forms sent from another site are refused.
- **Only known scripts run:** a content security policy allows the console's own scripts only, and `/docs` loads one exact version of its viewer, which the browser checks against a hash.

### Two-step sign-in

With it, signing in takes your password and a code from an authenticator app (any app that does TOTP codes), so a stolen password isn't enough. Set it up on the console's **Account** page: enter your password, scan the QR code, and enter the code the app shows. Your other sessions end.

- **Recovery codes:** you get ten, shown once. Each signs you in once instead of a code from the app. The Account page says how many are left and makes new ones.
- **Where it's asked:** signing in to the console, which `dod login` uses too. API tokens keep working without a code. A new password from a link doesn't sign in by itself any more: that takes a code.
- **Limits:** a code works once. Wrong codes count as failed sign-ins, so guessing them locks the account for a while, like guessing passwords.
- **Requiring it:** an admin picks nobody, admins or everyone on the **Users** page, once they have it on themselves. Until an account it applies to has set it up, the console shows only that and `dod login` is refused. Their API tokens keep working, and they can't turn it off.
- **A lost phone:** use a recovery code. Without one, an admin resets it on the **Users** page. An admin nobody else can help runs `sudo dod-server user recover <email>` on the server: it turns two-step sign-in off for that account and prints a link to set a new password.
- **How it's stored:** the app's secret is sealed with the master key, and recovery codes are stored as hashes.
- **In the API:** `/v1/me/two-step`, `/v1/two-step` (the rule) and `DELETE /v1/users/{email}/two-step`. `POST /v1/session` takes a `code`; without a needed one, it answers `401` with the code `two_step`.

### Signing in with another service

People can sign in with GitHub, Google, or any service that speaks OpenID Connect (Keycloak, Authentik, Okta, Entra ID and others). You register this server there as an app, once. As the callback address, give your console's address and:

| Service | Callback address | Settings |
|---|---|---|
| GitHub (Settings, Developer settings, OAuth Apps) | `https://deploy.example.com/oauth/callback/github` | `API_GITHUB_CLIENT_ID`, `API_GITHUB_CLIENT_SECRET` |
| Google (Cloud Console, an OAuth client for a web application) | `https://deploy.example.com/oauth/callback/google` | `API_GOOGLE_CLIENT_ID`, `API_GOOGLE_CLIENT_SECRET` |
| Any other | `https://deploy.example.com/oauth/callback/oidc` | `API_OIDC_ISSUER`, `API_OIDC_CLIENT_ID`, `API_OIDC_CLIENT_SECRET`, `API_OIDC_NAME` |

Put the settings in `/etc/dod/dod.env` and restart the deploy service. The sign-in page then has a button for each service. If your console's address changes, change the callback address there too.

- **It makes no accounts.** People still need an invite. The first time, someone is matched to the account with the same email address, if the service says that address is checked. After that they're known by their id at the service, so a changed address there or here doesn't matter.
- **Someone invited needs no password:** they can use the service instead of the invite link.
- **A different address there?** Sign in with your password and connect the service on the **Account** page. You can also disconnect it there, unless it's your only way in.
- **Two-step sign-in** still asks for its code.
- **Passwords keep working** next to it.
- **Setting a new password from a link disconnects them all**, so whoever got in through one is out. Connect yours again after.
- **Someone who left:** closing their account at the service stops new sign-ins with it, but not their password, their open sessions or their tokens here. Remove them on the **Users** page.

**Scopes:** every token has scopes, and every route checks the one it needs. A token that lacks one gets a clear error naming it.

| Scope | Allows |
|---|---|
| `apps:read` | apps, versions, history, env names, usage |
| `data:read` | what apps store (KV keys and values, queue messages), their request logs and what they print. `dod login` doesn't ask for it; the console has it |
| `data:write` | change what apps store: `dod kv set`, `delete` and `import`, and `dod queue send`, `retry`, `delete`, `pause` and `resume`; and run or pause their cron jobs. `dod login --data` asks for both; the console has it |
| `apps:deploy` | upload, deploy, roll back, remove |
| `env:write` | `dod env set` / `unset` |
| `teams:write` | create teams, manage members |
| `tokens:write` | create and revoke tokens |
| `admin` | accounts, nodes, and other people's teams and apps (only offered to admins). Adding a node, or giving one a new token, also takes every other scope except `data:read` and `data:write`, and no expiry: a node's token never expires and opens every app |

**Inviting people** (invite-only): an admin's token with the `admin` scope creates the account, and the response has the link to send them. Making someone an admin, or a password link for an admin, takes the console or a token with every scope and no expiry:

```sh
curl -X POST https://deploy.example.com/v1/users \
  -H "authorization: Bearer $DOD_TOKEN" -H 'content-type: application/json' \
  -d '{"email": "bob@example.com"}'
# {"user": {...}, "team": "bob", "setup_url": "https://.../setup?code=..."}
```

`setup_url` opens the console's page to set a password (it works once, for 7 days). `POST /v1/users/{email}/invite` makes a new link, `PATCH /v1/users/{email}` with `{"admin": true}` changes whether they're an admin, and `DELETE /v1/users/{email}` removes the account. The console's Users page does all of this.

**The console** (`web/apps/console`) signs in with email and password and shows only your teams' apps: versions and roll back, env & secrets, and tokens. It uses a session cookie (`dod_session`, or `__Host-dod_session` over HTTPS; HttpOnly, SameSite=Lax, 12 hours) for the API at the same origin. A request that changes something must also carry the `x-dod-console` header, which another site can't send (the API allows no cross-origin requests). The console is a single-page app that ships with the API: build it (`pnpm build` in `web/apps/console`) and set `API_CONSOLE_DIR` to its `dist/client`. The API then serves it at its own origin: `/v1/*`, `/oauth/*`, `/docs` and `/health` are the API, every other path is the console. Set `API_PUBLIC_URL` to that origin, so invite links open the console's `/setup` page and `dod login` signs in on the console's `/login` page. Without `API_CONSOLE_DIR`, the API serves plain sign-in, invite and consent pages of its own instead. In development, `pnpm dev` in `web/apps/console` serves it on port 3000 and passes `/v1` and `/oauth` to the API (`API_URL`). Its links to the docs go to `VITE_DOCS_URL` (the public site) when set at build time, else to these docs on GitHub.

**The public site** (`web/apps/site`: landing page and docs) is separate, server-rendered on Cloudflare Workers (`pnpm deploy:site` there). It calls no API.

**Other ways to sign in:**
- **No browser on the machine** (SSH, CI): `dod login --token dod_…`, `--paste`, or `DOD_API` and `DOD_TOKEN`. Set both in the environment, not in a `.env` file: `dod` ignores them there, and sends a saved token only to the server it was saved for.
- **A narrower token**, for example for CI: `dod token create ci --scope "apps:read apps:deploy"`, or `POST /v1/tokens` with `"scopes"`. With `--team acme` or `--app shop` (`"team"`, `"app"`) it reaches only that team's apps or that one app, whatever you can reach: other apps are "not found" to it, and one for an app can't make new ones. It can't have `teams:write`, `tokens:write` or `admin`, and it ends when the app or team is deleted. Once you leave the team, it reaches nothing. A token can never have more scopes than the token that made it, or outlive it: one made with a token that expires expires with it, unless you ask for sooner, and one made with a token that is revoked (also by `dod logout`) is revoked with it. For CI, make the token in the console, so it doesn't depend on your machine's.

How it works:
- **Accounts:** an admin adds each account in the console. It gets a personal team and an invite link (good for 7 days) to set a password. The first admin is made in the browser with the setup link (see [The first admin](#the-first-admin)).
- **Your apps:** lists (`dod apps`, the console) show your teams' apps only, admins included. Admins can still open any app by its id, with a token that has the `admin` scope.
- **Tokens:** a token is `dod_` and 48 hex digits. Only its SHA-256 is stored, and the list shows just the first characters. `dod login` saves it in `~/.config/dod/config.toml`, readable only by you.
- **Who can do what:** teams own apps. Members deploy, roll back and remove. Owners also manage members and delete apps for good, and the last owner can't leave. Admins act as owners of every team, in the console and with a token that has the `admin` scope; without it, an admin's token reaches only the teams they're in.
- **Names and addresses:** an app's name (`shop`, from `pubspec.yaml` or `--name`) is unique in its team, so two teams can each have a `shop`. The first deploy of a name makes the app and gives it an id: the name and a random suffix, `shop-k3f9x2`. The id is unique on the server and is the app's address (`https://shop-k3f9x2.example.com`), and its name in the bucket, on nodes and in logs. `dod` and the API take either: the name, for your teams' apps, or the id (an exact id wins). When two of your teams have a `shop`, use its id, or `dod deploy --team`. Apps made before ids keep their name as their id, so their addresses don't change. Apps in the bucket with no owner are given to a team with `api app adopt`.
- **What gets refused:**
  - a wrong hash or size
  - a file that isn't an AOT snapshot
  - a build over `API_MAX_BUILD`
  - another team's build, even if you know its hash
  - invalid settings
- **What's hidden:** versions show env variable names, never their values. Errors from the bucket or the database are logged on the server and come back to the client as a short message.
- **API reference:** the OpenAPI document is generated from the handlers. It's served at `/openapi.json`, with reference docs at `/docs`, and `api openapi` prints it.

| Var | Default | |
|---|---|---|
| `API_ADDR` | `127.0.0.1:8100` | where it listens; put it behind HTTPS (a reverse proxy) before exposing it |
| `API_PUBLIC_URL` | `http://<API_ADDR>` | the address people use (`https://deploy.example.com`): used in invite links, and makes cookies `Secure` |
| `API_APP_URL` | none | where apps are reached, with `{app}` (`https://{app}.example.com`), so a deploy prints the app's address |
| `API_CADDY_ADMIN` | none | Caddy's admin socket (the installer sets `/run/dod-caddy/admin.sock`). Set, Caddy serves ports 80 and 443, and admins set the domains in the console (**Domains**): those then replace `API_PUBLIC_URL` and `API_APP_URL`, which stay the addresses without a domain (see [Domains and HTTPS](install.md#domains-and-https)) |
| `API_PUBLIC_IP` | none | the server's public IP, shown on the Domains page for DNS records |
| `API_UPDATE_CHECK` | on | `off` stops checking GitHub for the latest release, which the Fleet page offers to update every machine to |
| `API_RELEASES_REPO` | `ishafiul/dart_on_demand` | the GitHub repository (`owner/name`) whose latest release is checked |
| `API_NODE_ADDR` | `127.0.0.1:8080` | this machine's node, where Caddy sends apps' requests |
| `API_CADDY_LOCAL_CERTS`, `API_CADDY_HTTP_PORT`, `API_CADDY_HTTPS_PORT` | off, 80, 443 | for trying Caddy on a machine the internet can't reach: certificates from Caddy's own authority, and other ports |
| `DATABASE_URL` | `sqlite://.data/api.db?mode=rwc` | accounts, teams, tokens, audit log |
| `RUNTIME_BUCKET` and the S3 settings | `.data/bucket` | the bucket the nodes serve: a directory, or `s3://name` with the S3 settings |
| `API_MAX_BUILD` | `256MB` | largest build upload |
| `API_KEEP_LOGS` | `7` | days the request log and what apps print are kept, 1 to 90. An app's output is also limited to its newest 20 MB |
| `API_KEEP_VERSIONS` | `20` | versions kept of each app, besides the live one. Older ones are deleted once a day; `all` keeps every one |
| `API_KEEP_EVENTS` | `365` | days the [audit log](#audit-log) goes back; older entries are deleted once a day. `forever` keeps all of it |
| `API_TMP` | system temp dir | where uploads are staged |
| `API_SECRET_KEY` | none | the master key for secrets, 64 hex digits (`openssl rand -hex 32`) |
| `API_SECRET_KEY_FILE` | `.data/secret.key` | used when `API_SECRET_KEY` isn't set; created on first start (it's in every [backup](install.md#backups)) |
| `API_BACKUP` | `daily` | an encrypted [backup](install.md#backups) of the database and the secrets key every day, and a copy of the latest changes when backups are off this machine; `off` makes neither |
| `API_BACKUP_BUCKET` | `RUNTIME_BUCKET` | where backups go, under `backups/`: `s3://name` or a directory. Another S3 service's settings are `BACKUP_S3_ENDPOINT`, `BACKUP_AWS_REGION`, `BACKUP_AWS_ACCESS_KEY_ID` and `BACKUP_AWS_SECRET_ACCESS_KEY`; without them, the usual ones are used |
| `API_KEEP_BACKUPS` | `14` | how many backups stay |
| `API_BACKUP_KEY` | none | the recovery key that opens backups, 64 hex digits |
| `API_BACKUP_KEY_FILE` | `backup.key` beside the secrets key | used when `API_BACKUP_KEY` isn't set; created on first start |
| `API_CONSOLE_DIR` | none | the console's build (`web/apps/console/dist/client`), served at this origin |
| `API_SMTP_HOST` | none | the SMTP server for email (Resend: `smtp.resend.com`); unset, nothing is emailed |
| `API_SMTP_PORT` | `465` | 465: TLS from the start; other ports: STARTTLS |
| `API_SMTP_USERNAME` | `resend` | |
| `API_SMTP_PASSWORD` | none | for Resend, the API key (`re_...`) |
| `API_MAIL_FROM` | required with a host | `"Dart on Demand <noreply@example.com>"`, on a domain your provider verified. Quote it in `dod.env` |
| `API_GITHUB_CLIENT_ID`, `API_GITHUB_CLIENT_SECRET` | none | [sign in with GitHub](#signing-in-with-another-service) |
| `API_GOOGLE_CLIENT_ID`, `API_GOOGLE_CLIENT_SECRET` | none | sign in with Google |
| `API_OIDC_ISSUER` | none | sign in with another OpenID Connect service: its address, exactly as in its `/.well-known/openid-configuration` |
| `API_OIDC_CLIENT_ID`, `API_OIDC_CLIENT_SECRET` | required with an issuer | |
| `API_OIDC_NAME` | `SSO` | what its button says: "Sign in with ..." |
| `API_NOTIFY_EMAIL` | every admin | who gets invite requests and the server's [alerts](alerts.md), comma-separated |
| `API_METRICS_TOKEN` | none | opens `/metrics` for Prometheus, at least 16 characters (see [Metrics](metrics.md)); unset, there is none |
| `API_SITE_ORIGINS` | none | other sites whose pages may send invite requests from the browser, comma-separated (`https://example.com`, no path) |

## Email

With `API_SMTP_HOST` set, the deploy service sends these emails:

- **A new account:** inviting someone in the console emails them the link to set their password. The console still shows the link, and says it was emailed.
- **A new link:** a new invite link or password reset is emailed too.
- **A forgotten password:** **Forgot your password?** on the console's sign-in page emails a link to set a new one, good for an hour. The answer is the same whether or not the address has an account. Each address gets at most 3 an hour, and each client address may ask for 10. Using the link signs the account out everywhere and revokes its API tokens. Two-step sign-in stays on.
- **A new address:** a link to the new one to confirm it, and a note to the old one once it's changed.
- **Invite requests:** the console's sign-in page links to **Request an invite** (`/request-invite`), where someone without an account leaves their email, name and a note. The admins (`API_NOTIFY_EMAIL`, else every admin account) get an email saying who asked, with a link that opens the console's invite form for them. The answer is the same whether or not the address has an account, so the form can't be used to find accounts. Each client address may send 3 requests an hour, and everyone together 30, so it can't flood your inbox. A line break in the name can't add email headers.
- **Alerts:** a node is offline, an app keeps crashing, a backup failed: see [Alerts](alerts.md).

**From a landing page on another domain:** the public site's **Request an invite** page (`web/apps/site`) has the same form and sends to `VITE_DEPLOY_API_URL` (set at build time). The deploy service only lets pages on `API_SITE_ORIGINS` call it from the browser, and only this endpoint; every other site gets no permission.

A failed send never fails the invite: the link is still shown, and the log says why the email didn't go. Without `API_SMTP_HOST`, links are only shown in the console, and the request form answers that the server can't pass on requests. An admin then resets forgotten passwords and changes addresses, on the **Users** page.

With Resend, the SMTP password is an API key, and `API_MAIL_FROM` must be on a domain you verified in Resend:

```sh
API_SMTP_HOST=smtp.resend.com
API_SMTP_PASSWORD=re_...
API_MAIL_FROM="Dart on Demand <noreply@example.com>"
API_NOTIFY_EMAIL=you@example.com
```

Not done yet: compare-and-swap for two deploys of one app at the same moment, cleaning old builds from the cache, and moving a busy app without a short pause (that needs several instances per app).
