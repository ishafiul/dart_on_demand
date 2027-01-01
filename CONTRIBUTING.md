# Contributing to Dart on Demand

Thanks for helping. Bug reports, fixes, docs, examples and features are all welcome.

- **A bug:** open an issue with what you ran, what you expected, and what happened. Include `dod --version`, the server's version (the console's Fleet page, or `dod-server --version`), the OS, and the logs (`journalctl -u dod-api -u dod-node -f` on a server).
- **A feature or a big change:** open an issue first, so we can agree on the approach before you spend time on it.
- **A security problem:** don't open a public issue. Report it privately on GitHub (the repository's **Security** tab, **Report a vulnerability**); [SECURITY.md](SECURITY.md) says what counts and what to expect. Apps run other people's code, so sandbox escapes, secrets leaking between apps, and ways around sign-in matter most.

## Getting set up

You need macOS or Linux. Rust, Node and pnpm versions are pinned in `.tool-versions` (`asdf install` once). The Dart SDK is downloaded by `build.sh` into `.cache/`, so you don't need your own.

```sh
./dev.sh    # the deploy service, a node and the console, with no .env: http://localhost:3000
./target/release/dod login && ./target/release/dod deploy examples/hello
```

The first run builds everything and prints a link to create your admin account. Delete `.data` to start over. [Develop locally](docs/development.md) has the details, including running just the node.

## Where things are

| Path | What it is |
|---|---|
| `crates/runtime` | the node: starts apps on their first request, stops them when idle, sandboxes them ([architecture](crates/runtime/ARCHITECTURE.md)) |
| `crates/api` | the deploy service: accounts, teams, deploys, secrets, the fleet, domains, updates |
| `crates/cli` | `dod`, the command line |
| `crates/store` | the bucket: deploys, versions, static files, sealed secrets, on a folder or S3 |
| `crates/platform`, `crates/pgpool`, `crates/nodelog` | KV and durable objects, the Postgres pool, the request log |
| `sdk`, `dod_platform`, `dod_serverpod` | the Dart packages apps use (MIT licensed) |
| `web/apps/console`, `web/apps/site` | the console and the public site ([web/README.md](web/README.md)) |
| `examples` | an app for each framework and feature (MIT licensed) |
| `install.sh` | the server installer |
| `docs` | the user docs |
| `skills/dart-on-demand` | the skill for AI assistants. `dod mcp` has it and `docs` built in |

## Before you open a pull request

Run what CI runs:

```sh
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cd web && pnpm install && pnpm -r typecheck && pnpm -r lint && pnpm -r test && pnpm -r build
```

And for a Dart package (`sdk`, `dod_platform`, `dod_serverpod`), in its folder: `dart analyze --fatal-infos && dart test`.

Some `pgpool` tests need Postgres: set `PG_TEST_URL` to a throwaway database, or they're skipped.

If you change something people see, also:

- **Changed the API** (`crates/api`): run `pnpm gen:api` in `web/` and commit the regenerated client with it.
- **Changed the GitHub Action:** `bash action/test.sh`.
- **Changed the installer:** `bash -n install.sh`, and if you can, run it on a fresh Linux VM (Debian, Ubuntu or Fedora). Say in the PR what you tried.
- **Changed what nodes do together** (`crates/platform`, the node's link to the deploy service): `node tool/fleet_test/run.mjs` runs three nodes, the deploy service and a bucket on your machine. It needs Docker and takes about two and a half minutes; the top of the file says what to build first.
- **Changed the console:** follow the rules in [web/CLAUDE.md](web/CLAUDE.md): components from `@workspace/ui`, design tokens instead of raw colors, and API calls through the generated hooks.
- **Changed behavior:** update the docs in the same pull request, and the skill (`skills/dart-on-demand`) if it says otherwise now.
- **Added a `dod` command:** it becomes a tool of `dod mcp` by itself. Add it to the skill's `references/commands.md` (a test checks), and to `READS` or `ADDS` in `crates/cli/src/mcp.rs` unless it takes something away.

## Style

- **Commits:** one line, [Conventional Commits](https://www.conventionalcommits.org), present tense, capitalized after the type: `feat(runtime): Serve static files without waking the app`. Split a large change into commits that each make sense on their own.
- **Pull requests:** keep them focused. Say why the change is needed, what it does, and how you tested it.
- **Tests:** add one for a fix (it should fail without the fix) and for new behavior. API features get a test in `crates/api/tests/api.rs`.
- **Code:** match the code around it. Comments say why, not what.
- **Errors and docs:** plain words, and say what to do next: "can't reach Caddy at /run/dod-caddy/admin.sock: is dod-caddy running?" rather than "connection error".

## Licensing

The platform (the Rust crates, the web apps and the installer) is licensed under the [GNU AGPL-3.0](LICENSE). The SDK packages (`sdk`, `dod_platform`, `dod_serverpod`) and the examples are [MIT](sdk/LICENSE), so the apps you build and deploy on Dart on Demand can use any license.

By opening a pull request, you agree that your contribution is licensed under the license of the part you change.
