# shelf_cron

A Shelf app with two cron jobs, declared in `app.toml`. `heartbeat` runs every 5 minutes through a handler (`CronJobs.on`), and `daily` runs at 03:00 UTC on weekdays through a path (`POST /jobs/daily`). Each notes its last run in KV, and the app sleeps in between. See [Cron jobs](../../docs/cron.md).

## Endpoints

| Method | Path | What it does |
|---|---|---|
| GET | `/` | Each job's last run: when it was due, when it ran, and which attempt it was |
| POST | `/jobs/daily` | The `daily` job. Only the node can call it: anyone else gets 403 |

## Deploy

```sh
dod deploy examples/shelf_cron
```

Then, with the address `dod deploy` prints, and after the next multiple of 5 minutes:

```sh
curl $URL/
curl -X POST -H 'x-dod-cron: daily' $URL/jobs/daily   # 403: the node drops the header
```

## Run it alone

```sh
dart run bin/server.dart   # on PORT, default 8080
```

Nothing is scheduled then: call `CronJobs.trigger('heartbeat')` to run a job.
