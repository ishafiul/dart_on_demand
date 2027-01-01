# Previews

A preview is a version of an app at an address of its own, to try it before it goes live. The app stays as it is.

```sh
dod deploy --preview                  # named after the git branch: feat/new-cart -> feat-new-cart
dod deploy --preview pr-12            # or a name of your own; the same name again updates it
dod deploy --preview --share-data     # with the app's env and KV stores
dod deploy --preview --days 30        # deleted 30 days after this deploy (1 to 90; default 7)
dod deploy --preview --json out.json  # also writes its address and version, for scripts
dod env set DB=... --previews         # what previews get instead of the app's own (takes effect at their next deploy)
dod preview list                      # addresses, data, and when each is deleted
dod preview promote pr-12             # make that version live for the app, without building it again
dod preview delete pr-12              # delete it now
```

In the console, an app's **Previews** tab lists them, makes one live, deletes one, and holds the variables they get.

The app must be deployed once before it can have previews. A folder goes before the option: `dod deploy ./site --preview`.

## Which data it uses

| | By default | With `--share-data` |
|---|---|---|
| Env | only what `dod env set --previews` sets, and `[env]` in `app.toml` | the app's, and what `--previews` sets over it |
| KV stores | its own, empty at first | the app's: what it writes or deletes there, the app sees |
| Durable objects | its own | its own |
| Queues | its own | its own: it doesn't get the app's messages |
| Cron jobs | don't run | don't run |

`dod deploy --preview` names the app's variables the preview doesn't have. A database is whatever its variables say: give previews one of their own with `dod env set DB=postgres://... --previews`.

Choose the data with every deploy: one with `--share-data` that is deployed again without it goes back to its own stores and env.

## A preview for every pull request

The repository's GitHub Action deploys a preview for each pull request, says its address in a comment, updates it with every push, and deletes it when the pull request is closed. On your main branch it deploys the app itself.

The quickest way is to [connect the repository](github.md) in the console: it writes the workflow for you, and there's no token to store. Without that, or for a repository the GitHub App can't reach:

1. Deploy the app once, and make a token for only that app, best in the console (**Settings**, **Tokens**): `dod token create ci --app shop --scope "apps:read apps:deploy"`.
2. In the GitHub repository's settings, under **Secrets and variables**, **Actions**, save it as the secret `DOD_TOKEN`.
3. Add `.github/workflows/deploy.yml`:

```yaml
name: Deploy
on:
  pull_request:
    types: [opened, reopened, synchronize, closed]
  push:
    branches: [main]

concurrency:
  group: deploy-${{ github.event.pull_request.number || github.ref }}

permissions:
  contents: read
  pull-requests: write # for the comment

jobs:
  deploy:
    # Pull requests from forks and from Dependabot get no secrets.
    if: >-
      github.event_name == 'push' ||
      (github.event.pull_request.head.repo.full_name == github.repository && github.actor != 'dependabot[bot]')
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dart-lang/setup-dart@v1
        with:
          sdk: 3.14.1 # what the server's nodes run
      - uses: ishafiul/dart_on_demand/action@main
        with:
          api: https://deploy.example.com
          token: ${{ secrets.DOD_TOKEN }}
          name: shop
```

| Input | |
|---|---|
| `api` | the deploy service |
| `token` | the API token; leave it out for an app that is [connected to the repository](github.md) |
| `path` | the project's folder (default: the repository's) |
| `name` | the app's name (default: from the project) |
| `preview` | the preview's name (default: `pr-<number>`; on a push, naming one deploys a preview instead of the app) |
| `share-data`, `days` | as with `dod deploy` |
| `check` | `"true"`: it goes live only if it starts, as with `dod deploy --check` |
| `comment` | `"false"`: no comment |
| `version` | the `dod` release to use (default: the latest) |

With each version it keeps the commit, and the pull request's title as its message: both are in `dod versions` and the console.

Its outputs `url` and `version` are for later steps, such as tests against the preview. Instead of `@main`, name a release's tag or a commit, so it changes only when you say so.

Don't run it on `pull_request_target` with a fork's code: that hands your token to whoever opened the pull request. On a public repository, the comment tells everyone the preview's address.

## Good to know

- **Anyone who knows its address can open it**, like the app. The address has a random part, but don't count on it staying secret.
- It's deleted with its logs and all it stored, up to an hour after its time is over. Every deploy to it starts the time again.
- `dod preview promote` gives the app the preview's build, static files and settings. The app keeps its own env and data, and the preview stays until it's deleted. `dod rollback` goes back, as after any deploy.
- It counts as an app in its team's [quotas](accounts.md#team-quotas), and an app can have at most 50.
- For everything else it's an app: `dod logs`, `dod stats` and `dod kv` take its id (`dod preview list` shows it in the address). It can't be renamed or moved, or have domains of its own, and [alerts](alerts.md) leave it out.
- Deleting an app deletes its previews. An app can't move to another team while it has some.
- An API token for only the app deploys and deletes its previews too, with the `apps:deploy` scope.
- Update the deploy service, every node and `dod` before using this. An older node would run a preview's cron jobs, and give one with `--share-data` stores of its own.
