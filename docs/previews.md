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

## Good to know

- **Anyone who knows its address can open it**, like the app. The address has a random part, but don't count on it staying secret.
- It's deleted with its logs and all it stored, up to an hour after its time is over. Every deploy to it starts the time again.
- `dod preview promote` gives the app the preview's build, static files and settings. The app keeps its own env and data, and the preview stays until it's deleted. `dod rollback` goes back, as after any deploy.
- It counts as an app in its team's [quotas](accounts.md#team-quotas), and an app can have at most 50.
- For everything else it's an app: `dod logs`, `dod stats` and `dod kv` take its id (`dod preview list` shows it in the address). It can't be renamed or moved, or have domains of its own, and [alerts](alerts.md) leave it out.
- Deleting an app deletes its previews. An app can't move to another team while it has some.
- An API token for only the app deploys and deletes its previews too, with the `apps:deploy` scope.
- Update the deploy service, every node and `dod` before using this. An older node would run a preview's cron jobs, and give one with `--share-data` stores of its own.
