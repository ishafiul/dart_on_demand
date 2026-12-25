import { createFileRoute } from "@tanstack/react-router"

import {
  ClaimDiagram,
  OverviewDiagram,
  TakeoverDiagram,
  TurnsDiagram,
  WriteDiagram,
} from "@/components/docs/kv-diagrams"
import { C, Code, Glossary, H2, H3, List, Note, P, PageTitle } from "@/components/docs/prose"

export const Route = createFileRoute("/docs/kv")({
  head: () => ({ meta: [{ title: "Storing data (KV) · Docs · Dart on Demand" }] }),
  component: KvDocs,
})

function KvDocs() {
  return (
    <>
      <PageTitle lead="Keep data between requests, even though your app stops when it's idle. This page shows how to use it, then explains how it works inside, step by step. If you know what a key-value store and an S3 bucket are, you know enough to follow it.">
        Storing data (KV)
      </PageTitle>

      <H2 id="why">Why you need it</H2>
      <P>
        Your app stops when nobody is using it, and starts again on the next request. When it
        stops, everything in its memory is gone: a logged-in user's session, a cache, a counter.
      </P>
      <P>
        So the platform gives each app <strong>key-value stores</strong>. You put a value under a
        key, and later you get it back, even after your app was stopped and started again, or ran
        on a different server.
      </P>

      <H2 id="use">How to use it</H2>
      <P>
        Give each store a name in your app's settings file (<C>app.toml</C>). This app gets two
        stores, one for notes and one for a cache:
      </P>
      <Code>{`
[[kv]]
binding = "NOTES"

[[kv]]
binding = "CACHE"
`}</Code>
      <P>
        Then use them from Dart with the <C>dod_platform</C> package. It works the same in Shelf,
        Relic, Dart Frog, Serverpod or plain <C>dart:io</C>:
      </P>
      <Code>{`
import 'package:dod_platform/dod_platform.dart';

final notes = Kv('NOTES');

await notes.put('shopping', 'milk, eggs');      // save
await notes.get('shopping');                     // 'milk, eggs' (or null)
await notes.put('code', '1234', ttl: const Duration(minutes: 5)); // gone after 5 minutes
await notes.list(prefix: 'shop');                // keys that start with 'shop'
await notes.delete('shopping');                  // remove
`}</Code>
      <List>
        <li>Keys are up to 512 bytes. Values are up to 1 MB.</li>
        <li>
          Each app can make <strong>30,000 writes a month</strong> (a <C>put</C> or a{" "}
          <C>delete</C> is one write, counted over all its stores). Reads are not limited. See{" "}
          <a href="#limit" className="underline underline-offset-4">
            the write limit
          </a>
          .
        </li>
        <li>
          When <C>put</C> finishes, the value is safe. Even if the server breaks a second later,
          it's not lost.
        </li>
        <li>
          A <C>get</C> always returns the newest value, whichever server your app runs on.
        </li>
        <li>Each app can only see its own stores.</li>
        <li>
          When you run your app on your own computer (<C>dart run</C>), <C>Kv</C> keeps data in
          memory instead, so you can develop without any setup.
        </li>
      </List>
      <Note title="Good for: sessions, caches, settings, small records.">
        Not for counters that must be exact. If two requests both read a number, add one and write
        it back at the same moment, one of the additions can be lost.
      </Note>

      <H2 id="idea">The big idea</H2>
      <P>The rest of this page explains how it works inside. It all comes from two rules:</P>
      <List ordered>
        <li>
          <strong>Every store has exactly one boss.</strong> One server is in charge of a store at
          a time. All reads and writes for that store go through it, so there's never a question
          of which copy is the newest.
        </li>
        <li>
          <strong>The S3 bucket is the notebook everyone trusts.</strong> The boss writes every
          change into the bucket. Servers don't trust each other's memory or disks. They trust the
          bucket. If a server disappears, another one can rebuild the store from the bucket.
        </li>
      </List>
      <OverviewDiagram />

      <H3>Words used on this page</H3>
      <Glossary
        items={[
          ["Store", "One named key-value store of one app, like NOTES.", "cell, binding"],
          ["Server", "A machine that runs apps. There can be one or many.", "node"],
          ["Bucket", "An S3 bucket (RustFS, Cloudflare R2, AWS S3) that all servers share.", "bucket"],
          ["Boss", "The one server in charge of a store right now.", "owner"],
          [
            '"Alive" note',
            "A small file each server rewrites every 2 seconds to say it's still working.",
            "lease",
          ],
          ["Turn number", "Goes up by one each time a store gets a new boss.", "epoch"],
          ["Change file", "A file in the bucket with a few changes to a store, in order.", "log segment"],
          ["Full copy", "A file in the bucket with the whole store at one moment.", "snapshot"],
        ]}
      />

      <H2 id="write">What happens when you save a value</H2>
      <WriteDiagram />
      <List ordered>
        <li>
          Your app calls <C>put</C>. The boss server saves the value in a file on its own disk.
          In the same step it adds the change to a "to upload" list, so a change can never be
          saved without also being queued for the bucket.
        </li>
        <li>An uploader on the server takes everything in the "to upload" list…</li>
        <li>…and writes it to the bucket as one change file.</li>
        <li>
          Only now does your app hear "saved". The value is in the bucket, so it's safe even if
          this server's disk breaks.
        </li>
      </List>
      <P>
        One upload takes a few milliseconds. While it's on its way, other writes wait and go
        together in the next upload. So a single write takes about 5 ms, but thousands of writes
        per second still work, because they share uploads.
      </P>

      <H2 id="read">What happens when you read a value</H2>
      <P>
        The boss reads it straight from its own disk. No trip to the bucket is needed, because
        the boss has every change: they all went through it. That's why reads are fast (well under
        a millisecond) and always up to date.
      </P>

      <H2 id="other-server">When your app runs on a different server</H2>
      <P>
        Your app might run on server B while server A is the boss of its store. Then B passes the
        request on to A and hands back A's answer. Your code doesn't notice. (In the first picture,
        that's the green "ask A" arrow.)
      </P>
      <P>
        To find the boss, B looks at a small file in the bucket, <C>boss.json</C>, which names the
        current boss.
      </P>

      <H2 id="agree">How servers agree on a boss without talking</H2>
      <P>
        What if two servers want to become the boss of the same store at the same moment? They
        don't talk to each other to decide. The bucket decides, using a feature most S3 services
        have: a <strong>conditional write</strong>.
      </P>
      <P>
        A normal S3 write says "save this file." A conditional write says "save this file, but only
        if nobody changed it since I read it." Both servers read <C>boss.json</C> (version 7),
        then both try to write their own name with "only if it's still version 7". The bucket
        accepts the first and refuses the second, because by then it's version 8. The server that
        was refused reads the file again, sees the new boss, and passes its requests there.
      </P>
      <ClaimDiagram />
      <Note title="Your bucket must support conditional writes.">
        RustFS, Cloudflare R2 and AWS S3 do (in S3 terms: <C>If-None-Match</C> and{" "}
        <C>If-Match</C> on PUT). Hetzner Object Storage doesn't, so it can't be used for KV.
      </Note>

      <H2 id="crash">When a server breaks</H2>
      <P>
        Every server writes an "alive" note to the bucket every 2 seconds: "I'm alive until 10
        seconds from now." If a server crashes, its notes stop, and 10 seconds later the last one
        runs out.
      </P>
      <P>
        Once that happens, another server may become the boss of its stores. It reads the change
        files from the bucket, rebuilds the store on its own disk, and makes itself the boss with a
        conditional write. Every saved value is there, because every saved value was in the
        bucket.
      </P>
      <TakeoverDiagram />
      <P>
        There's one more safety rule. What if the server didn't crash but only lost its connection
        to the bucket? It's still running and could still answer requests with old data. So a
        server that couldn't renew its "alive" note for 7 seconds stops answering by itself. That's
        before its note runs out at 10 seconds, so there's never a moment with two bosses.
      </P>
      <P>
        While the boss is being replaced (about 10 seconds), requests for that store get a "try
        again" answer (HTTP 503).
      </P>

      <H2 id="late">The late-upload problem, and turn numbers</H2>
      <P>
        A tricky case: server A is slow, not dead. Server B becomes the boss. Then A wakes up and
        uploads a change file it still had. Now the bucket has a change from a server that isn't the
        boss anymore. Which one counts?
      </P>
      <P>
        Each time a store gets a new boss, its <strong>turn number</strong> goes up by one, and{" "}
        <C>boss.json</C> keeps a short history: which turn wrote which changes. Every change file
        has its turn number in its name. When a server rebuilds a store, it uses only files whose
        turn number matches that history, and skips the rest.
      </P>
      <TurnsDiagram />

      <H2 id="tidy">Keeping the bucket small</H2>
      <P>
        If the bucket only had change files, there would be millions of them after a while, and
        rebuilding a store would mean reading them all. So now and then, the boss writes a{" "}
        <strong>full copy</strong> of the store to the bucket and deletes the change files it
        replaces. To rebuild a store, a server reads the newest full copy, then only the few change
        files after it.
      </P>

      <H2 id="moving">Stores move to where they're used</H2>
      <P>
        If nobody uses a store for 5 minutes, its boss lets it go. All its changes are already in
        the bucket, so this is safe and quick. It writes "no boss" into <C>boss.json</C>. The next
        server that needs the store becomes its boss. Usually that's the server where the app now
        runs, so reads stay local. A server that shuts down normally lets go of all its stores at
        once.
      </P>

      <H2 id="limit">The write limit</H2>
      <P>
        Every write ends up as an upload to the bucket, and uploads are what the bucket charges
        for. Reads cost nothing, because they come from the boss's disk. So the limit is on
        writes only: <strong>30,000 per app per calendar month</strong> (UTC), about 1,000 a day.
      </P>
      <List>
        <li>
          A <C>put</C> or a <C>delete</C> counts as one write. All of an app's stores share the
          same 30,000.
        </li>
        <li>
          Once they're used up, writes fail with status 429 until the 1st of next month. In Dart
          that's a <C>KvException</C> with <C>status</C> 429. Reads keep working, so your app can
          still show what it has.
        </li>
        <li>
          Each store keeps its count in its own history in the bucket, so the count survives
          restarts and moves with the store to another server.
        </li>
      </List>
      <Code>{`
try {
  await notes.put('draft', text);
} on KvException catch (e) {
  if (e.status == 429) {
    // Out of writes this month: tell the user, keep serving reads.
  }
}
`}</Code>
      <P>
        The console shows how many writes an app has used this month, in the app's{" "}
        <strong>Storage</strong> tab. The same tab lists its stores and lets you look through their
        keys and values.
      </P>
      <P>
        A server admin can change the limit with <C>RUNTIME_KV_WRITE_LIMIT</C>, or set it to{" "}
        <C>none</C>.
      </P>
      <P>
        There's also a limit on how much is stored: 256 MB in one store, and 1 GB in all of an app's
        stores, objects and queues. A write that goes over gets a <C>507</C>; reads and deletes keep
        working. A server admin can change these with <C>RUNTIME_KV_STORE_MAX_MB</C> and{" "}
        <C>RUNTIME_KV_APP_MAX_MB</C>.
      </P>

      <H2 id="files">What's in the bucket</H2>
      <P>If you open the bucket, this is what you'll see. Numbers are written in hex, so they sort in order.</P>
      <Code>{`
kv/nodes/<server>.json                        the "alive" note of each server
kv/cells/<app>/<STORE>/owner.json             boss.json: the boss, the turn, the history
kv/cells/<app>/<STORE>/log/<first>-<last>-<turn>   a change file: changes first..last
kv/cells/<app>/<STORE>/snap/<change>-<turn>        a full copy, as of that change
`}</Code>

      <H2 id="faq">Questions</H2>
      <H3>Can I lose data?</H3>
      <P>
        Not a value you were told is saved: it was in the bucket before <C>put</C> returned. A
        server admin can choose faster writes (<C>RUNTIME_KV_DURABILITY=local</C>). Then a write
        counts as saved once it's on the server's disk and reaches the bucket a moment later, so a
        server that dies along with its disk can lose its last second of writes.
      </P>
      <H3>Is it fast?</H3>
      <P>
        Reads come from the boss's disk: well under a millisecond inside the server, about 24,000
        per second through a small app. A write waits for one upload, about 5 ms with a nearby
        bucket. Writes at the same time share uploads: about 6,000 per second with 32 at once,
        12,000 with 128.
      </P>
      <H3>Why one boss? Wouldn't copies on every server be faster?</H3>
      <P>
        Copies on every server can disagree: one might still have an old value. With one boss,
        there's only one answer. The cost is that every write to one store goes through one server,
        and requests from other servers take one extra hop. If one store gets too busy, split the
        data into several stores.
      </P>
      <H3>Do I need a database or a coordinator for this?</H3>
      <P>
        No. The servers and one S3 bucket are all it takes. With a single server, the bucket can
        even be a folder on its disk.
      </P>
    </>
  )
}
