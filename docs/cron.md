# Cron jobs

Run work on a schedule: a nightly cleanup, a report every Monday, a sync every five minutes. The node wakes the app for each run, so nothing has to stay up in between. Each run happens on one server, however many you have.

Declare the job in the app's settings (`app.toml`):

```toml
[[cron]]
name = "cleanup"
schedule = "0 3 * * *"   # every day at 03:00 UTC
```

and handle it with the `dod_platform` package, which works with any framework or none:

```dart
import 'package:dod_platform/dod_platform.dart';

Future<void> main() async {
  CronJobs.on('cleanup', (run) async {
    await deleteOldRows(before: run.scheduledTime);
  });
  // ...then start your server as usual
}
```

`dod deploy` puts the schedule in place within seconds. A rollback brings back the old version's schedules, and a removed job stops.

## Or a path

With a `path`, the node sends a request to the app's own web server instead. That needs no package:

```toml
[[cron]]
name = "report"
schedule = "0 8 * * MON-FRI"
path = "/jobs/report"
```

It is a `POST` with the header `x-dod-cron: report` and a JSON body:

```json
{"name": "report", "schedule": "0 8 * * MON-FRI", "scheduledTime": 1798185600000, "attempt": 1}
```

Answer with any 2xx status when the work is done: the app may be stopped once it has answered. Any other status, redirects included, is a failed run. **Check the header:** anyone can call the address, but only the node can send `x-dod-cron`, because it removes `x-dod-*` headers from requests that come in.

## Settings

| Key | |
|---|---|
| `name` | The job's name, as in `CronJobs.on('<name>', ...)`. A new name is a new job. |
| `schedule` | Five fields: minute, hour, day of the month, month, day of the week. |
| `timezone` | Optional: the time zone of the schedule, like `"Europe/Berlin"` or `"America/New_York"`. Default: UTC. |
| `path` | Optional: `POST` here instead of calling the handler. |
| `timeout` | How many seconds a run may take: 1 to 86400, default 900 (15 minutes). |

Up to 100 jobs per app. Fields take numbers, names (`JAN`, `MON`), ranges (`1-5`), lists (`0,30`) and steps (`*/5`). Days of the week are numbered as in crontab: 1 is Monday, and both 0 and 7 are Sunday. As in crontab too, if the day of the month and the day of the week are both set, either one matches.

| Schedule | Runs |
|---|---|
| `*/5 * * * *` | every 5 minutes |
| `0 3 * * *` | every day at 03:00 |
| `0 8 * * MON-FRI` | at 08:00 on weekdays |
| `0 0 1 * *` | on the 1st of the month at midnight |

**With a `timezone`**, a job at 08:00 runs at 08:00 there in summer and in winter. On the day clocks go forward, a time that is skipped runs when the clock jumps; on the day they go back, a time that comes twice runs once. Jobs every few minutes or every hour just go on. `run.scheduledTime` is always UTC. Update the deploy service, every node and `dod` before you use it: older ones don't know the key and refuse the settings.

## What to expect

- **One run at a time.** A job never overlaps itself: runs that come due while one is going are skipped.
- **A failed run is tried again.** If the handler throws, the path doesn't answer 2xx, or the app crashes, the node tries again after 4 seconds, then 8, 16 and so on, 6 times in all, but never past the next run. `run.attempt` counts them. Call `run.noRetry()` (or answer with the header `x-dod-cron-no-retry: 1`) when trying again won't help.
- **A run over its `timeout` is given up** and not tried again.
- **A run can, rarely, happen twice.** If a server dies in the middle, another one starts the run again, within about a minute. `run.scheduledTime` is the same both times: use it to make sure work such as sending an invoice happens once.
- **After downtime, one run is made up for.** If every server was off for three hourly runs, the job runs once when one is back.
- **A deploy doesn't cut a run off.** The old version finishes it while the new one takes the requests. When a server stops or is paused, runs get as long as requests do (`RUNTIME_REQUEST_TIMEOUT`, 30 seconds by default); after that, another server starts them again.
- **Await your work.** The app may be stopped when the handler returns. For work you start but don't await, use `run.waitUntil(future)`.
- **No KV writes are used up** by schedules and retries.

In the console, the Cron jobs page lists the jobs of all your apps: when each runs next, and how its last run went, with the error if it failed. Open a job for its last 20 runs, to [start it now or to pause it](#running-and-pausing-a-job).

The app's log shows each run (`cron cleanup: ran in 1.2s`), and why one failed.

## Running and pausing a job

On the job's page in the console, or with `dod`:

```sh
dod cron list                # when each runs next, and how the last run went
dod cron runs cleanup        # the last 20 runs
dod cron run cleanup         # start it now
dod cron pause cleanup
dod cron resume cleanup
```

They work on the app of the project in this folder; `--app <name>` picks another. The last three need `dod login --data`.

- **A run you start** is like any other, with now as its `scheduledTime`, and is tried again if it fails. The schedule stays as it is. If the job is running you get an error; if a failed run waits to be tried again, you start its next try.
- **A paused job** runs only when you start it, and isn't tried again then. A deploy leaves it paused. Pausing doesn't stop a run that is going on. A time the app asks for with `runAt` is kept until you resume it.
- **A node does the work,** so one must be online, and not paused. Update every node before you use this: one of an older version can't do it, and runs jobs you paused.
- **Who may:** everyone in the app's team, in the console. A token needs the `data:write` scope to start or pause a job, `apps:read` to see its runs. The [audit log](accounts.md#audit-log) says who did it.

In the API: `GET /v1/apps/{app}/cron` and `…/cron/{job}/runs`, `POST …/cron/{job}/run`, and `PATCH …/cron/{job}` with `{"paused": true}`.

## Locally

Under `dart run` and in tests nothing is scheduled. Run a job yourself; it throws what the handler throws:

```dart
await CronJobs.trigger('cleanup');
```

## With your framework

`CronJobs.on` goes in `main`, before the server starts. In Dart Frog that is `run` in a [custom entrypoint](https://dart-frog.dev/advanced/custom-entrypoint), `main.dart`. In Serverpod it goes in `lib/server.dart`, after `Serverpod(...)` is made, with a session for the work:

```dart
CronJobs.on('cleanup', (run) => pod.withSession((session) async {
      session.log('cleaning up');
    }));
```

Serverpod's own future calls, `callRecurring().cron(...)` included, can wake the app too: see below.

## Runs at a time you choose

Work that is due at times only the app knows, such as reminders in its database, can ask for a run besides the schedule:

```dart
await CronJobs.runAt('reminders', nextReminder.dueAt);
```

The app can sleep until then. Each job has one such time: asking again replaces it, and `null` takes it back. So ask for the earliest one, and at the end of each run for the next. A run that starts later than that time covers it, and a time in the past means now. It works for jobs in the live version's settings, and does nothing when DOD doesn't run the app. A job can change its time about once a second.

Keep a schedule as a safety net, such as once an hour: it finds work that was added without asking.

## Serverpod future calls

Serverpod keeps future calls in its database and looks for due ones while it runs, so a sleeping app would miss them. The `dod_serverpod` package has the node wake the app when the next one is due, and keep it up until it's done. Your future calls stay as they are.

Add the package to the server's `pubspec.yaml`:

```yaml
dependencies:
  dod_serverpod:
    git: { url: https://github.com/ishafiul/dart_on_demand.git, path: dod_serverpod }
```

one line to `lib/server.dart`:

```dart
import 'package:dod_serverpod/dod_serverpod.dart';

  await pod.start();
  pod.wakeForFutureCalls();
```

and the job it uses to `app.toml`:

```toml
[[cron]]
name = "future-calls"
schedule = "0 * * * *"   # a safety net: calls wake the app at their own time
timeout = 900            # longer than your longest call
```

- **Calls start within about 5 seconds** of their time, plus the app's start: that's how often Serverpod looks. For less, set `SERVERPOD_FUTURE_CALL_SCAN_INTERVAL = "1000"` (milliseconds) under `[env]`.
- **Each call runs on one server.** Serverpod claims it in the database first.
- **The app tells the node about a new call within 2 seconds.** If it stops before that, or a row is put in the table by something else, the schedule finds it.
- **If a server dies during a call**, another one wakes the app within about a minute and keeps it up, and Serverpod starts the call again 3 minutes after the first one's last sign of life.
- **A call that throws** isn't run again, unless you use Serverpod's own retries (4.2 and later).
- Calls whose method the app no longer has stay in the table. Each run waits about 15 seconds for them and says so in the log: delete the rows, or set `SERVERPOD_FUTURE_CALL_DELETE_BROKEN_CALLS = "true"`.

## Notes

- Update every server to a version with cron before you deploy an app that uses it: an older node refuses settings it doesn't know, and won't start the app.
- A static site can't have cron jobs: it has no server to run them.
- Example: [`examples/shelf_cron`](../examples/shelf_cron), with a handler and a path.
