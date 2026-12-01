import { Link, createFileRoute } from "@tanstack/react-router"

import {
  DeployDiagram,
  DoorDiagram,
  FenceDiagram,
  LifeDiagram,
  RunnerOverviewDiagram,
} from "@/components/docs/runner-diagrams"
import { C, Code, Glossary, H2, H3, List, Note, P, PageTitle } from "@/components/docs/prose"

export const Route = createFileRoute("/docs/runner")({
  head: () => ({ meta: [{ title: "How the runner works · Docs · Dart on Demand" }] }),
  component: RunnerDocs,
})

function RunnerDocs() {
  return (
    <>
      <PageTitle lead="The runner is the program on each server that runs your apps. It wakes an app up when a request comes in and puts it back to sleep when it's quiet. This page explains how, step by step. If you've written a small web server, you know enough to follow it.">
        How the runner works
      </PageTitle>

      <H2 id="idea">The big idea</H2>
      <P>
        Most servers run your app all day, even when nobody visits. That costs memory, and memory is
        what limits how many apps fit on a server.
      </P>
      <P>The runner works the other way around:</P>
      <List ordered>
        <li>
          <strong>An app only runs while it has visitors.</strong> When a request comes in for an
          app that's asleep, the runner starts it. After 20 quiet seconds, it stops it again. An
          asleep app uses no memory at all.
        </li>
        <li>
          <strong>Starting must be fast enough that nobody notices.</strong> Your app is compiled
          ahead of time to machine code, so it starts in about 30 milliseconds. A visitor can't
          tell an app that was asleep from one that was awake.
        </li>
      </List>
      <P>
        Together, these let hundreds of apps share one server, because only the few that have
        visitors right now use any memory.
      </P>
      <RunnerOverviewDiagram />

      <H3>Words used on this page</H3>
      <Glossary
        items={[
          ["Runner", "The program on a server that runs apps. One per server.", "node, runtime"],
          ["App", "Your Dart server, compiled ahead of time.", "app, .aot snapshot"],
          ["Build", "One compiled copy of your app, stored in the bucket.", "build"],
          ["Front door", "The part of the runner that receives every request.", "proxy"],
          ["Manager", "The part that starts, watches and stops apps.", "supervisor"],
          ["Door counter", "How many requests are inside an app right now.", "gate"],
          ["Bucket", "An S3 bucket that holds every build and which version is live.", "bucket"],
          ["Deploy service", "Checks who you are and writes to the bucket for you.", "api"],
        ]}
      />

      <H2 id="request">What happens to a request</H2>
      <List ordered>
        <li>
          A visitor asks for <C>shop.example.com/cart</C>. The front door reads the address and
          sees the app is called <C>shop</C>.
        </li>
        <li>
          If <C>shop</C> is awake, the request goes straight to it. This is the usual case and takes
          almost no time.
        </li>
        <li>
          If <C>shop</C> is asleep, the manager starts it. It fetches the build (from its own disk if
          it has it, or else from the bucket), starts the app, and waits until the app says
          it's ready. If ten visitors arrive at once, they all wait for that same start. The app
          starts once, not ten times.
        </li>
        <li>
          The request is passed to the app over a <strong>private socket</strong>. That's like a
          network port that only the runner can reach, so nobody can bypass the front door.
        </li>
        <li>The app's answer streams back to the visitor.</li>
      </List>

      <H2 id="sleep">Awake and asleep</H2>
      <LifeDiagram />
      <P>
        Every half second, the manager looks at each awake app. If an app has had no requests for 20
        seconds, it stops it. An app can choose a different wait in its settings (
        <C>idle_timeout</C>, from 5 to 600 seconds).
      </P>
      <P>
        Stopping is gentle: the app gets a signal to finish up, and is only forced to quit if it
        takes longer than a few seconds.
      </P>

      <H2 id="door">Never stopping in the middle of a request</H2>
      <P>
        What if the manager decides to stop an app at the exact moment a new request walks in? To
        make that impossible, every app has a <strong>door counter</strong>. A request adds one when
        it enters and takes one away when it's done.
      </P>
      <DoorDiagram />
      <P>
        The manager only stops an app if the counter is zero. It checks the counter and closes the
        door in one single step, which the computer guarantees can't be interrupted. So either the
        request got in first, and the app keeps running, or the door closed first, and the request
        starts the app again. Nobody gets dropped.
      </P>

      <H2 id="memory">When memory gets tight</H2>
      <P>
        Each app has a memory limit (512 MB unless its settings say otherwise). An app that goes
        over it is stopped, and starts fresh on its next request.
      </P>
      <P>
        All apps together also share a budget: 75% of the server's memory by default. If a new app
        needs to start and the budget is full, the manager stops other apps early. It picks the ones
        that have been quiet the longest, but never one that's busy or that had a request in the
        last second. Since starting is fast, an app stopped early barely notices.
      </P>

      <H2 id="deploy">Deploying a new version</H2>
      <P>
        You run <C>dod deploy</C>. It builds your app and sends it to the deploy service, which
        checks who you are and puts the build into the bucket. Each build is stored by a
        fingerprint of its contents, so uploading the same build twice stores it once.
      </P>
      <P>
        The bucket has one small file per app that says which version is live. Changing that file
        is the switch: the runner sees either the old version or the new one, never half of each.
        Rolling back just points it at an older version.
      </P>
      <DeployDiagram />
      <List ordered>
        <li>The build is uploaded, then the live version is switched to v2.</li>
        <li>
          The runner notices. The deploy service tells it right away, and it also checks the
          bucket now and then in case a message was missed.
        </li>
        <li>Version 1 gets no new requests, and finishes the ones it already has.</li>
        <li>Version 2 starts and takes every new request.</li>
      </List>
      <Note title="Zero downtime, without running two copies.">
        Requests that arrive while version 1 finishes up wait a moment, then go to version 2. Since
        starting takes about 30 ms, the wait is short, and no request fails.
      </Note>

      <H2 id="fence">Keeping apps apart</H2>
      <P>
        Many apps share one server, and they may belong to different people. So each app runs
        inside a fence. It can use what it needs, and nothing else:
      </P>
      <FenceDiagram />
      <List>
        <li>
          <strong>Own folder.</strong> The app's home and temp folder is new each time it starts,
          and deleted when it stops. For data that must last, use{" "}
          <Link to="/docs/kv" className="underline underline-offset-4">
            KV storage
          </Link>
          .
        </li>
        <li>
          <strong>Clean settings.</strong> The app sees only its own environment variables and
          secrets, never the runner's (so never the bucket's keys).
        </li>
        <li>
          <strong>Secrets.</strong> Values you set with <C>dod env set</C> are stored encrypted and
          can't be read back. They are handed to the app only when it starts. Change one and the app
          restarts with the new value.
        </li>
        <li>
          <strong>Walls.</strong> On macOS the runner uses the system sandbox. On Linux it uses
          bubblewrap and the kernel's limits (cgroups) for memory, CPU and the number of processes.
          Network access can be turned off per app, and starting other programs is blocked
          unless the app's settings allow it.
        </li>
      </List>

      <H2 id="crash">When an app crashes</H2>
      <P>
        The manager notices within half a second and logs why it stopped, for example "killed: over
        its memory limit". Requests that were inside get an error. The next request simply starts
        the app again, the same way as waking it from sleep.
      </P>

      <H2 id="your-app">What your app has to do</H2>
      <P>
        Very little. It must answer HTTP. Either it serves on the private socket the runner gives it
        (the SDK's <C>bindApp()</C> does that for Shelf and Relic), or it listens on a normal port
        and you add one line to its settings:
      </P>
      <Code>{`
listen = "port"   # the runner gives the app a free port in PORT
`}</Code>
      <P>
        That covers Shelf, Relic, Dart Frog, Serverpod and plain <C>dart:io</C>. The socket is a bit
        faster and can't be reached from outside the server, so it's the default.
      </P>

      <H2 id="watch">Seeing what happens</H2>
      <P>
        The runner writes one line per event: a start, a stop and why, a crash, every request with
        its time and memory. It also sends each app's state, CPU, memory and request counts to the
        deploy service, and the console shows them live.
      </P>
      <Code>{`
start  shop  pid 65180, ready in 31ms, limits mem 512.0MB
req    shop  200  GET /cart  14ms  cpu 1ms  mem 15.6MB  (cold start)
req    shop  200  GET /cart  1.2ms  cpu <1ms  mem 15.7MB
stop   shop  pid 65180, idle 20s, ran 2m14s, stopped in 3.3ms
`}</Code>

      <H2 id="faq">Questions</H2>
      <H3>Won't the first visitor after a quiet time wait?</H3>
      <P>
        Only about 30 ms, which is less than the time their request spends crossing the internet.
        Apps that do a lot of work at startup, like opening many database connections, take longer.
        Keep startup light.
      </P>
      <H3>Can my app keep things in memory?</H3>
      <P>
        Yes, while it's awake. Memory is a fine cache, but it's gone when the app sleeps. Anything
        that must last goes in{" "}
        <Link to="/docs/kv" className="underline underline-offset-4">
          KV storage
        </Link>{" "}
        or a database.
      </P>
      <H3>Can my app do work in the background?</H3>
      <P>
        Only while it's awake: timers and background jobs stop when the app sleeps. For work at a set
        time, use a{" "}
        <Link to="/docs/objects" hash="alarms" className="underline underline-offset-4">
          durable object's alarm
        </Link>
        : it wakes the app when it's due.
      </P>
      <H3>How many apps fit on one server?</H3>
      <P>
        As many as you can store. What counts is how many are awake at the same moment, and each
        awake app usually uses tens of megabytes.
      </P>
    </>
  )
}
