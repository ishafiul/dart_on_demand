# Queues

Answer a request now and do the slow part later: send the email, resize the image, call the partner's API. The app sends a message to a queue, the node keeps it safe, and wakes the app to handle it. A message that fails is tried again.

Declare the queue in the app's settings (`app.toml`):

```toml
[[queue]]
name = "emails"
```

and use it with the `dod_platform` package, which works with any framework or none:

```dart
import 'package:dod_platform/dod_platform.dart';

Future<void> main() async {
  Queues.on('emails', (message) async {
    final email = message.body as Map;
    await sendEmail(email['to'], email['text']);
  });
  // ...then start your server as usual
}

// Anywhere in the app:
await Queue('emails').send({'to': 'ada@example.com', 'text': 'Hello'});
```

The message is saved, in the bucket, once `send` returns. It is handled right after, or once the messages before it are.

## Sending

- **A message** is anything `jsonEncode` takes, up to 128 KB. For a file, send its name or address.
- **Later:** `send(body, delay: Duration(minutes: 10))`, up to 7 days. The app can sleep until then.
- **Many:** `sendAll([...])` sends up to 100 messages (1 MB together), all or none.
- **If it fails**, `send` throws a `QueueException` with a `status`: 403 for a queue the settings don't have, 413 for too large, 429 when the month's messages are used up, 503 when the queue can't be reached right now. After a 503 the message may have been saved, so sending it again can deliver it twice.

## Handling

`Queues.on` goes in `main`, before the server starts, once per queue. It gets one message at a time:

- **When the handler returns, the message is done.** Await your work: the app may be stopped after that.
- **When it throws, the message is tried again**, and the others in its batch aren't affected. `message.attempt` counts the attempts.
- `message.retry(delay: ...)` tries it again without an error, for example when a partner's API says to wait.

For work that is cheaper together, such as one insert of many rows, take the whole batch:

```dart
Queues.onBatch('events', (batch) async {
  await insertRows([for (final m in batch.messages) m.body]);
});
```

If that throws, the whole batch is tried again, except messages you called `ack()` on.

## Settings

| Key | |
|---|---|
| `name` | The queue's name, as in `Queue('<name>')`. |
| `max_batch` | Most messages in a batch: 1 to 100, default 10. |
| `max_wait` | How many seconds a message may wait for a fuller batch: 0 to 60, default 0. Messages that arrive while a batch is being handled go out together anyway. |
| `max_retries` | Tries after the first: 0 to 100, default 3. |
| `retry_delay` | Seconds before each retry, up to 86400. Default: 4, then 8, 16 and so on, up to an hour. |
| `max_concurrency` | How many batches the app handles at once: 1 to 20, default 1. |
| `timeout` | How many seconds a batch may take: 1 to 86400, default 900 (15 minutes). |
| `dead_letter` | Another queue of the app, for messages that failed every try. Without it, they are dropped, and the log says so. |

Up to 100 queues per app.

## Messages that keep failing

```toml
[[queue]]
name = "emails"
dead_letter = "failed-emails"

[[queue]]
name = "failed-emails"
```

A message that fails its last retry moves to the other queue. Handle it there like any other. `message.deadLetter` has the queue it came from, its id there, and the last error:

```dart
Queues.on('failed-emails', (message) async {
  await tellSupport(message.body, message.deadLetter!.error);
});
```

## What to expect

- **At least once.** A message can, rarely, be handled twice: a server that dies in the middle of a batch leaves it to another one, which starts it again within about a minute or two. `message.id` is the same both times: use it to make sure work such as charging a card happens once.
- **Roughly in order.** Messages go out in the order they were sent, but retries, delays and `max_concurrency` over 1 change that.
- **A batch shares its fate when the app crashes** or runs over its `timeout`: every message in it counts a failed attempt, also those already handled. Set `max_batch = 1` for work that may do that.
- **An app that doesn't start uses up no retries.** Nor does one without a handler for the queue. The messages wait, tried again after 4 seconds, then 8 and so on up to an hour, and at once after a deploy.
- **A deploy doesn't cut a batch off.** The old version finishes it while the new one takes the requests. When a server stops or is paused, batches get as long as requests do (`RUNTIME_REQUEST_TIMEOUT`, 30 seconds by default); after that, another server starts them again.
- **Messages are kept 14 days**, then dropped. A queue you take out of the settings keeps its messages that long too, and handles them if you put it back.
- **30,000 messages a month per app**, counted when they are sent, in UTC months. Retries and dead letters don't count, and neither do they use up KV writes. `RUNTIME_QUEUE_LIMIT` on the node changes it (`none`: no limit). Each server counts the queues it serves: an app whose queues are spread over several can send somewhat more.
- **Each app has its own queues.** Another app can't send to them; give it an endpoint to call.

## In the console

The Queues page lists the queues of all your apps: how many messages are due, put off or failed before, and dead letters, with queues that have those first. Open a queue to read its messages: the body, how often it failed and, for a dead letter, where it comes from and the last error. An app's Resources tab shows the messages it sent this month against the limit. All of it is read-only, and works while the app sleeps. Messages the app is handling right now are shown as due.

The app's log shows each batch (`queue emails: 3 message(s) handled in 0.4s`), and why messages failed.

## Locally

Under `dart run` and in tests, messages are kept in memory and handled in the same process, in batches of up to 10 and with 3 retries without a wait, whatever the settings say. In a test, wait until they are handled:

```dart
await Queue('emails').send({'to': 'ada@example.com'});
await Queues.idle('emails');
```

## With your framework

Handlers go in the same place as [cron handlers](cron.md#with-your-framework). In Serverpod, use a session for the work:

```dart
Queues.on('emails', (message) => pod.withSession((session) async {
      await sendEmail(session, message.body as Map);
    }));
```

Serverpod's [future calls](cron.md#serverpod-future-calls) are kept in your database and can be scheduled in the same transaction as your data. Queues need no database, and add retries, batches and dead letters.

## Notes

- Update every server to a version with queues before you deploy an app that uses them: an older node refuses settings it doesn't know, and won't start the app.
- A static site can't have queues: it has no server to handle them.
- Without the package, send with `POST /queue/<name>` on `DOD_PLATFORM_SOCKET`: `{"messages": [{"body": "<JSON as a string>", "delay": 0}]}`. Handling messages needs the package.
- Example: [`examples/shelf_queue`](../examples/shelf_queue).
