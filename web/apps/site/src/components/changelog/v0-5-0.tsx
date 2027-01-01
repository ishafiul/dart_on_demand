import { C, Code, H2, H3, List, Note, P } from "@/components/docs/prose"

export function Release050() {
  return (
    <>
      <H2 id="cron">Cron jobs: work on a schedule</H2>
      <P>
        Run work on a schedule: a nightly cleanup, a report every Monday, a sync every five
        minutes. Your app <strong>doesn't have to stay awake</strong> for it: Dart on Demand wakes
        the app for each run and lets it sleep again afterwards. With many machines, each run still
        happens <strong>only once</strong>.
      </P>
      <P>
        Add the job to your app's <C>app.toml</C>:
      </P>
      <Code>{`
[[cron]]
name = "cleanup"
schedule = "0 3 * * *"   # every day at 03:00 UTC
`}</Code>
      <P>
        and handle it in Dart with the <C>dod_platform</C> package, which works with any framework:
      </P>
      <Code>{`
import 'package:dod_platform/dod_platform.dart';

Future<void> main() async {
  CronJobs.on('cleanup', (run) async {
    await deleteOldRows(before: run.scheduledTime);
  });
  // ...then start your server as usual
}
`}</Code>
      <List>
        <li>
          <strong>No package needed?</strong> Give the job a <C>path</C> instead, and Dart on
          Demand sends a <C>POST</C> to that route of your app.
        </li>
        <li>
          <strong>Failed runs are retried</strong>, and a run can finish even when a new version is
          deployed in the middle of it.
        </li>
        <li>A rollback brings back the old version's schedules, and a removed job stops.</li>
      </List>

      <H3>Runs at a time you choose</H3>
      <P>
        For work only the app knows about, like reminders stored in its database, ask for a run at
        an exact time. The app can sleep until then:
      </P>
      <Code>{`await CronJobs.runAt('reminders', nextReminder.dueAt);`}</Code>

      <H2 id="queues">Queues: do slow work later</H2>
      <P>
        Answer a request right away and do the slow part later: send the email, resize the image,
        call a partner's API. Your app puts a message in a queue, Dart on Demand keeps it safe, and
        wakes the app to handle it. If handling fails, the message is tried again.
      </P>
      <Code>{`
[[queue]]
name = "emails"
`}</Code>
      <Code>{`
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
`}</Code>
      <List>
        <li>
          <strong>Send later:</strong> <C>send(body, delay: Duration(minutes: 10))</C>, up to 7
          days ahead. The app can sleep until then.
        </li>
        <li>
          <strong>Send many at once:</strong> <C>sendAll([...])</C>, up to 100 messages, all or
          none.
        </li>
        <li>
          <strong>Batches:</strong> handle many messages together with <C>Queues.onBatch</C>, for
          example to insert many rows in one go.
        </li>
        <li>
          <strong>Retries:</strong> a failed message is tried again, waiting a little longer each
          time (4 seconds, then 8, 16… up to an hour). You choose how many tries.
        </li>
        <li>
          <strong>Dead letters:</strong> a message that still fails after its last try is kept
          aside, so nothing is silently lost.
        </li>
      </List>

      <H2 id="serverpod">Serverpod: future calls work while the app sleeps</H2>
      <P>
        Serverpod keeps its <strong>future calls</strong> (tasks scheduled to run later) in its
        database, and only checks for due ones while the server is running. On Dart on Demand an app
        sleeps when nobody is using it, so before this release a sleeping Serverpod app would simply
        miss them.
      </P>
      <P>
        The new <C>dod_serverpod</C> package fixes that: Dart on Demand now{" "}
        <strong>wakes your Serverpod app when its next future call is due</strong>, and keeps it
        awake until the call is done. Your future calls stay exactly as they are,{" "}
        <C>callRecurring().cron(...)</C> included.
      </P>
      <P>
        Add the package to your server's <C>pubspec.yaml</C>:
      </P>
      <Code>{`
dependencies:
  dod_serverpod:
    git: { url: https://github.com/ishafiul/dart_on_demand.git, path: dod_serverpod }
`}</Code>
      <P>
        add one line to <C>lib/server.dart</C>:
      </P>
      <Code>{`
import 'package:dod_serverpod/dod_serverpod.dart';

  await pod.start();
  pod.wakeForFutureCalls();
`}</Code>
      <P>
        and add a safety-net job to <C>app.toml</C>:
      </P>
      <Code>{`
[[cron]]
name = "future-calls"
schedule = "0 * * * *"   # a safety net: calls wake the app at their own time
timeout = 900            # longer than your longest call
`}</Code>
      <List>
        <li>
          Calls start within about <strong>5 seconds</strong> of their time.
        </li>
        <li>
          Each call runs on <strong>one machine only</strong>, even when you have several.
        </li>
        <li>If a machine dies during a call, another one wakes the app and the call is started again.</li>
      </List>
      <P>
        A Serverpod app can also use regular cron jobs and queues: put <C>CronJobs.on(...)</C> in{" "}
        <C>lib/server.dart</C> and use <C>pod.withSession(...)</C> inside it.
      </P>

      <H2 id="static">Headers and redirects for static sites</H2>
      <P>
        Static sites and Flutter web apps can set headers and redirects with two plain files, in
        the format Netlify and Cloudflare Pages use. They work without waking your Dart app.
      </P>
      <Code>{`
# _headers
/static/*
  Cache-Control: public, max-age=31536000, immutable
`}</Code>
      <Code>{`
# _redirects
/home            /                               301
/blog/*          https://blog.example.com/:splat 301
/products/:id    /shop?item=:id
`}</Code>
      <P>A ready-made Flutter web example shows how to deploy one as a static site.</P>

      <H2 id="console">In the console</H2>
      <List>
        <li>
          KV stores, durable objects, queues and cron jobs each get their own page, grouped in the
          sidebar, across all your apps.
        </li>
        <li>A Queues tab shows each queue's use, the messages waiting, and its dead letters.</li>
      </List>

      <H2 id="fixes">Bug fixes</H2>
      <List>
        <li>
          Two processes writing to a folder bucket at the same time could overwrite each other's
          changes.
        </li>
      </List>

      <Note title="Before you update">
        Update every machine to 0.5.0 before you deploy an app that uses cron jobs or queues. An
        older machine refuses settings it doesn't know, and won't start the app.
      </Note>
    </>
  )
}
