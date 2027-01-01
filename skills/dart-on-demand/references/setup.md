# Set up dod

Three things are needed once per computer: the `dod` program, the server's address, and a sign-in.

## Is there a server?

`dod` talks to a Dart on Demand server that the user, or someone on their team, runs. If there's none yet, it goes on a Linux server (Debian, Ubuntu or Fedora) with systemd:

```sh
curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash
```

It prints a link to create the admin account in the browser. HTTPS and domains are set up in the console, under **Domains**. See the full page `install` for more.

## Install dod

Pick the file for the computer: `macos-arm64`, `macos-x64`, `linux-x64` or `linux-arm64`.

```sh
curl -fsSL https://github.com/ishafiul/dart_on_demand/releases/latest/download/dod-cli-macos-arm64.tar.gz \
  | sudo tar -xz -C /usr/local/bin dod
dod --version
```

Later, `dod update` replaces it with the newest release. `dod` says when the server is newer.

Building Dart apps also needs a Dart SDK of **the same version as the server's** (`dod deploy` says which, if it differs). `DART_SDK=/path/to/dart-sdk`, also in a `.env` file in the project, picks one. A Flutter web app needs Flutter instead (`FLUTTER_ROOT`, or on `PATH`).

## Set the address and sign in

The address is where the console opens, like `https://deploy.example.com`. Not an app's address.

**In a terminal**, one command does both:

```sh
dod login --api https://deploy.example.com
dod whoami
```

**With the MCP tools:**

1. `status` says what's missing.
2. `set_server` with the address. It checks that a server answers there before it saves it.
3. `login` opens the user's browser and answers with the link. Give the user the link.
4. `status` with `wait` = 45 until it says who is signed in.

If the browser is on another machine, it ends on an address starting with `http://127.0.0.1` that doesn't load. That address finishes the sign-in: paste it into the terminal, or pass it to `login` as `callback_url`.

**Data access:** reading an app's logs, and reading or changing its KV stores, queues and jobs, needs a sign-in that asked for it: `dod login --data`, or `login` with `data` = true. It isn't on by default because that data can be private to visitors.

To use another server, `logout` first, then set the new address. A token is only ever sent to the server it was made on.

## Connect an assistant (MCP)

`dod mcp` serves the commands as tools over stdin and stdout. For all projects in Claude Code, and in Codex:

```sh
claude mcp add --scope user dod -- dod mcp
codex mcp add dod -- dod mcp
```

Most other apps take this in their MCP settings (Cursor: `~/.cursor/mcp.json`; VS Code: `.vscode/mcp.json`, with `servers` instead of `mcpServers`):

```json
{ "mcpServers": { "dod": { "type": "stdio", "command": "dod", "args": ["mcp"] } } }
```

The assistant sees the tools after a restart. If `dod` doesn't know `mcp`, it's an older release: install the latest.

This skill installs with `npx skills add ishafiul/dart_on_demand -g` (without `-g`: only for this project).

An app started from the desktop may not find `dod` on its `PATH`: give the full path that `which dod` prints. `dod mcp --read-only` leaves out every tool that changes something.

## CI and scripts

From GitHub, no token is needed: in the console, **Import from GitHub** makes an app from a repository, and **GitHub** in an app's **Settings** connects one you have. It opens a pull request with the workflow; after that every push to the branch deploys, and pull requests get previews. Connecting takes a person who signs in with GitHub: ask the user to do it. See [the docs](https://github.com/ishafiul/dart_on_demand/blob/main/docs/github.md).

Elsewhere without a browser, set two variables. They win over the saved sign-in:

```sh
DOD_API=https://deploy.example.com DOD_TOKEN=dod_... dod deploy
```

Make the token in the console (**Settings**, **Tokens**), or with `dod token create ci --expires 90 --app shop --scope "apps:read apps:deploy"`. Give it only what the job needs, for one app. It's shown once: it belongs in the CI's secret store, not in a chat.

The action that deploys on GitHub also takes a token: see the full pages `github` and `previews`.
