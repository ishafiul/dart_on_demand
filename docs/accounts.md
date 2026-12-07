# Accounts, teams and the console

`api` (in `crates/api`) is what `dod` talks to once you've signed in:
- It holds the bucket's keys; users get tokens.
- It checks who may deploy what: apps belong to teams, and a team can deploy only builds it uploaded itself.
- It checks every upload's SHA-256, size and format before it reaches the bucket.
- It runs one deploy at a time per app, and keeps an audit log.

Nodes don't change: they keep reading the bucket.

```sh
cargo build --release -p api
./target/release/api user add you@example.com --admin   # on the server: the first admin; prints a link to set a password
./target/release/api user password you@example.com      # or set it here (typed without echo, or from stdin)
./target/release/api app adopt you                      # give a team the apps already in the bucket with no owner
./target/release/api                                    # serve on API_ADDR (127.0.0.1:8100); docs at /docs

dod login --api http://127.0.0.1:8100   # opens the browser: sign in, allow access, done
                                        # (browser on another machine: paste the address it ends on)
dod whoami                              # you, your teams, and what this token may do
dod logout                              # revokes this machine's token
dod user add bob@example.com            # admins: add an account; emails bob a link to set a password (and prints it)
dod user invite bob@example.com         # a new link (forgotten password, or the first expired), emailed too
dod team create acme                    # a team; you're its owner
dod team add acme bob@example.com       # add a member (--owner to let them manage members)
dod deploy --team acme                  # a new app goes to a team (default: your only team)
dod history hello                       # who deployed, rolled back or removed it
dod token create ci --expires 90        # a token for CI: DOD_API=... DOD_TOKEN=... dod deploy
dod token list / dod token revoke 3
dod logout
```

## Signing in

Failed sign-ins are limited, so passwords can't be guessed at speed: 10 per account and 30 per client address in 15 minutes, after which that account or address gets `429 Too Many Requests` (with `Retry-After`) until the 15 minutes are up, even with the right password. Behind a proxy on the same machine (Caddy, nginx, cloudflared), the client's address is the last one in `X-Forwarded-For`. At most half the cores check passwords at once, so a flood of sign-ins can't take the server's CPU.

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

**Browser on another machine** (`dod login` on a server, the browser on your laptop): after **Allow**, the browser goes to `127.0.0.1` on the laptop, where nothing is listening, so the page doesn't load. Its address still holds the code: copy `http://127.0.0.1:<port>/callback?code=...` from the address bar and paste it into the terminal. `dod` checks it belongs to this login (its `state`) and exchanges the code the same way. On the server itself, `dod-server user add` needs no login at all.

**Tokens made in the console** (`dod login --paste`) can't have the `admin` scope, so they can't add users. Sign in with `dod login` for that.

This is OAuth 2 with PKCE and a loopback redirect, which is what `gh`, `gcloud` and Wrangler use. Why it's safe:
- **The code is useless on its own:** it only works with a secret that never leaves `dod`, and only once.
- **The redirect can't leave the machine:** it can only go to `127.0.0.1`.
- **The pages are hardened:** they can't be framed, their forms carry a CSRF token, and the session cookie is `HttpOnly` and `SameSite`.

**Scopes:** every token has scopes, and every route checks the one it needs. A token that lacks one gets a clear error naming it.

| Scope | Allows |
|---|---|
| `apps:read` | apps, versions, history, env names |
| `apps:deploy` | upload, deploy, roll back, remove |
| `env:write` | `dod env set` / `unset` |
| `teams:write` | create teams, manage members |
| `tokens:write` | create and revoke tokens |
| `admin` | accounts and nodes (only offered to admins) |

**Inviting people** (invite-only): an admin's token with the `admin` scope creates the account, and the response has the link to send them:

```sh
curl -X POST https://deploy.example.com/v1/users \
  -H "authorization: Bearer $DOD_TOKEN" -H 'content-type: application/json' \
  -d '{"email": "bob@example.com"}'
# {"user": {...}, "team": "bob", "setup_url": "https://.../setup?code=...", "token": "dod_..."}
```

`setup_url` opens the console's page to set a password (it works once, for 7 days). `POST /v1/users/{email}/invite` makes a new link. `dod user add` does the same from the CLI.

**The console** (`web/apps/console`) signs in with email and password and shows only your teams' apps: versions and roll back, env & secrets, and tokens. It uses a session cookie (HttpOnly, SameSite=Lax, 12 hours) for the API at the same origin. A request that changes something must also carry the `x-dod-console` header, which another site can't send (the API allows no cross-origin requests). The console is a single-page app that ships with the API: build it (`pnpm build` in `web/apps/console`) and set `API_CONSOLE_DIR` to its `dist/client`. The API then serves it at its own origin: `/v1/*`, `/oauth/*`, `/docs` and `/health` are the API, every other path is the console. Set `API_PUBLIC_URL` to that origin, so invite links open the console's `/setup` page and `dod login` signs in on the console's `/login` page. Without `API_CONSOLE_DIR`, the API serves plain sign-in, invite and consent pages of its own instead. In development, `pnpm dev` in `web/apps/console` serves it on port 3000 and passes `/v1` and `/oauth` to the API (`API_URL`). Its links to the docs go to `VITE_DOCS_URL` (the public site) when set at build time, else to these docs on GitHub.

**The public site** (`web/apps/site`: landing page and docs) is separate, server-rendered on Cloudflare Workers (`pnpm deploy:site` there). It calls no API.

**Other ways to sign in:**
- **No browser on the machine** (SSH, CI): `dod login --token dod_…`, `--paste`, or `DOD_API` and `DOD_TOKEN`.
- **A narrower token**, for example for CI: `POST /v1/tokens` with `"scopes": "apps:read apps:deploy"`. A token can never have more scopes than the token that made it.

How it works:
- **Accounts:** an admin adds each account. It gets a personal team and an invite link (good for 7 days) to set a password. The first admin is added on the server with `api user add`, which also prints a token for a machine without a browser.
- **Your apps:** lists (`dod apps`, the console) show your teams' apps only, admins included. Admins can still open any app by name.
- **Tokens:** a token is `dod_` and 48 hex digits. Only its SHA-256 is stored, and the list shows just the first characters. `dod login` saves it in `~/.config/dod/config.toml`, readable only by you.
- **Who can do what:** teams own apps. Members deploy, roll back and remove. Owners also manage members, and the last owner can't leave. Admins act as owners of every team.
- **Claiming a name:** the first deploy of a name gives it to that team. A name already in the bucket with no owner can only be claimed by an admin, or given to a team with `api app adopt`.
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
| `DATABASE_URL` | `sqlite://.data/api.db?mode=rwc` | accounts, teams, tokens, audit log |
| `RUNTIME_BUCKET` and the S3 settings | from `.env` | the bucket the nodes serve |
| `API_MAX_BUILD` | `256MB` | largest build upload |
| `API_TMP` | system temp dir | where uploads are staged |
| `API_SECRET_KEY` | none | the master key for secrets, 64 hex digits (`openssl rand -hex 32`) |
| `API_SECRET_KEY_FILE` | `.data/secret.key` | used when `API_SECRET_KEY` isn't set; created on first start (back it up) |
| `API_CONSOLE_DIR` | none | the console's build (`web/apps/console/dist/client`), served at this origin |
| `API_SMTP_HOST` | none | the SMTP server for email (Resend: `smtp.resend.com`); unset, nothing is emailed |
| `API_SMTP_PORT` | `465` | 465: TLS from the start; other ports: STARTTLS |
| `API_SMTP_USERNAME` | `resend` | |
| `API_SMTP_PASSWORD` | none | for Resend, the API key (`re_...`) |
| `API_MAIL_FROM` | required with a host | `"Dart on Demand <noreply@example.com>"`, on a domain your provider verified. Quote it in `dod.env` |
| `API_NOTIFY_EMAIL` | every admin | who gets invite requests, comma-separated |
| `API_SITE_ORIGINS` | none | other sites whose pages may send invite requests from the browser, comma-separated (`https://example.com`, no path) |

## Email

With `API_SMTP_HOST` set, the deploy service sends three emails:

- **A new account:** `dod user add` (and `dod-server user add` on the server) emails the person the link to set their password. The command still prints the link, and says it was emailed.
- **A new link:** `dod user invite` emails it too.
- **Invite requests:** the console's sign-in page links to **Request an invite** (`/request-invite`), where someone without an account leaves their email, name and a note. The admins (`API_NOTIFY_EMAIL`, else every admin account) get an email saying who asked and the `dod user add` command that lets them in. The answer is the same whether or not the address has an account, so the form can't be used to find accounts. Each client address may send 3 requests an hour, and everyone together 30, so it can't flood your inbox. A line break in the name can't add email headers.

**From a landing page on another domain:** the public site's **Request an invite** page (`web/apps/site`) has the same form and sends to `VITE_DEPLOY_API_URL` (set at build time). The deploy service only lets pages on `API_SITE_ORIGINS` call it from the browser, and only this endpoint; every other site gets no permission.

A failed send never fails the command: the link is still printed, and the log says why the email didn't go. Without `API_SMTP_HOST`, links are only printed, as before, and the request form answers that the server can't pass on requests.

With Resend, the SMTP password is an API key, and `API_MAIL_FROM` must be on a domain you verified in Resend:

```sh
API_SMTP_HOST=smtp.resend.com
API_SMTP_PASSWORD=re_...
API_MAIL_FROM="Dart on Demand <noreply@example.com>"
API_NOTIFY_EMAIL=you@example.com
```

Not done yet: compare-and-swap for two deploys of one app at the same moment, cleaning old builds from the cache, and moving a busy app without a short pause (that needs several instances per app).
