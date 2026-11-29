import { Link, createFileRoute } from "@tanstack/react-router"
import { Check } from "lucide-react"
import { Badge } from "@workspace/ui/components/badge"
import { Button } from "@workspace/ui/components/button"
import {
  Card,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"
import { Terminal } from "@workspace/ui/components/terminal"

import { AppFleet } from "@/components/landing/app-fleet"
import { DeployDemo } from "@/components/landing/deploy-demo"
import { LiveApp } from "@/components/landing/live-app"
import { SiteHeader } from "@/components/site-header"
import { landingOnly } from "@/lib/site"

export const Route = createFileRoute("/")({ component: Landing })

const frameworks = ["Shelf", "Relic", "Dart Frog", "Serverpod", "dart:io"]

const stats = [
  { value: "~30 ms", label: "cold start" },
  { value: "0 MB", label: "memory while idle" },
  { value: "1 command", label: "to deploy or roll back" },
]

const features = [
  {
    title: "Starts in milliseconds",
    text: "Apps are compiled ahead of time. A cold start is about 30 ms, so nothing has to stay warm.",
  },
  {
    title: "Free while idle",
    text: "An app runs only while it has requests and stops when it's quiet. Hundreds of apps share one server.",
  },
  {
    title: "Deploys that never drop a request",
    text: "A new version takes over after requests in flight finish. Roll back to any version in one command.",
  },
  {
    title: "Secrets done right",
    text: "Env values are encrypted, write-only, and reach only the running app. Change one and the app restarts.",
  },
  {
    title: "Teams and tokens",
    text: "Apps belong to teams. Sign in from the browser; each machine and CI job gets its own scoped token.",
  },
  {
    title: "Your servers or ours",
    text: "Self-host it on any Linux box, or use the managed service. The same CLI works for both.",
  },
]

const cli: Array<{ text: string; tone?: "cmd" | "ok" }> = [
  { text: "dod login", tone: "cmd" },
  { text: "Successfully logged in as you@example.com", tone: "ok" },
  { text: "" },
  { text: "cd my_server && dod deploy", tone: "cmd" },
  { text: "building my_server (bin/server.dart) with Dart 3.14.1" },
  { text: "uploaded build d3feb179e291 (1.6MB)" },
  { text: "my_server: version 3368bf4e09af is live", tone: "ok" },
  { text: "" },
  { text: "dod env set DATABASE_URL", tone: "cmd" },
  { text: "dod rollback my_server", tone: "cmd" },
]

function Landing() {
  return (
    <div className="flex min-h-svh flex-col">
      <SiteHeader />
      <main className="flex-1">
        <section className="mx-auto grid max-w-6xl items-center gap-14 px-6 pt-20 pb-16 lg:grid-cols-5 lg:pt-24">
          <div className="flex flex-col items-start gap-6 lg:col-span-3">
            <Badge variant="outline">
              <span className="size-1.5 rounded-full bg-success" />
              Invite-only early access
            </Badge>
            <h1 className="font-heading text-4xl leading-tight font-semibold tracking-tight text-balance md:text-6xl md:leading-none">
              Deploy Dart servers that start in milliseconds.
            </h1>
            <p className="max-w-xl text-lg text-pretty text-muted-foreground">
              Push a Shelf, Relic, Dart Frog, Serverpod or plain Dart server
              with one command. It runs when requests come in, sleeps when they
              stop, and every deploy and rollback is instant.
            </p>
            <div className="flex flex-wrap gap-3">
              <Button asChild size="lg">
                <Link to="/request-invite">Request an invite</Link>
              </Button>
              <Button asChild size="lg" variant="outline">
                <a href="#how">See how it works</a>
              </Button>
            </div>
            {!landingOnly && (
              <p className="text-xs text-muted-foreground">
                Already invited?{" "}
                <Link to="/console" className="underline underline-offset-4">
                  Sign in
                </Link>
              </p>
            )}
          </div>
          <div className="lg:col-span-2">
            <AppFleet />
          </div>
        </section>

        <section className="mx-auto max-w-6xl px-6 pb-16">
          <dl className="grid overflow-hidden rounded-xl border sm:grid-cols-3">
            {stats.map((s) => (
              <div
                key={s.label}
                className="flex flex-col-reverse gap-1 border-t px-6 py-5 first:border-t-0 sm:border-t-0 sm:border-l sm:first:border-l-0"
              >
                <dt className="text-sm text-muted-foreground">{s.label}</dt>
                <dd className="font-heading text-3xl font-semibold tracking-tight">
                  {s.value}
                </dd>
              </div>
            ))}
          </dl>
          <div className="mt-5 flex flex-wrap items-center gap-2 text-sm text-muted-foreground">
            <span className="mr-1">Works with</span>
            {frameworks.map((f) => (
              <Badge key={f} variant="outline">
                {f}
              </Badge>
            ))}
            <span className="ml-1">and any server that listens on a port.</span>
          </div>
        </section>

        <section id="how" className="mx-auto max-w-6xl scroll-mt-20 px-6 pb-20">
          <h2 className="font-heading text-3xl font-semibold tracking-tight">
            Fast when it's busy. Free when it's not.
          </h2>
          <p className="mt-2 mb-7 max-w-2xl text-muted-foreground">
            The first request starts your app in about 30 ms. After that,
            requests take a couple of milliseconds. When traffic stops, the app
            stops too and gives all its memory back.
          </p>
          <LiveApp />
        </section>

        <section className="mx-auto max-w-6xl px-6 pb-20">
          <h2 className="font-heading text-3xl font-semibold tracking-tight">
            Deploy with zero downtime.
          </h2>
          <p className="mt-2 mb-7 max-w-2xl text-muted-foreground">
            Deploy while traffic is flowing. Requests already running finish on
            the old version, the next one goes to the new version, and none of
            them fail.
          </p>
          <DeployDemo />
        </section>

        <section className="mx-auto grid max-w-6xl gap-4 px-6 pb-24 sm:grid-cols-2 lg:grid-cols-3">
          {features.map((f) => (
            <Card key={f.title}>
              <CardHeader>
                <CardTitle>{f.title}</CardTitle>
                <CardDescription>{f.text}</CardDescription>
              </CardHeader>
            </Card>
          ))}
        </section>

        <section className="mx-auto max-w-6xl px-6 pb-24">
          <div className="grid items-center gap-12 rounded-3xl bg-primary bg-dots p-6 text-primary-foreground sm:p-12 lg:grid-cols-2">
            <div className="flex flex-col items-start gap-4">
              <Badge variant="inverse">
                Invite-only early access
              </Badge>
              <h2 className="font-heading text-3xl leading-tight font-semibold tracking-tight text-balance sm:text-4xl">
                Your Dart server, live in under a minute.
              </h2>
              <p className="max-w-md text-primary-foreground/75">
                Install the CLI, sign in from the browser, and deploy. Every
                version is kept, secrets stay write-only, and a rollback is one
                command.
              </p>
              <ul className="mt-2 flex flex-col gap-2 text-sm">
                {[
                  "Shelf, Relic, Dart Frog, Serverpod or dart:io",
                  "Free while idle, ~30 ms to wake",
                  "Zero-downtime deploys",
                ].map((item) => (
                  <li key={item} className="flex items-center gap-2.5">
                    <Check className="size-4 text-success" />
                    {item}
                  </li>
                ))}
              </ul>
              <div className="mt-4 flex flex-wrap gap-3">
                <Button asChild size="lg" variant="inverse">
                  <Link to="/request-invite">Request an invite</Link>
                </Button>
              </div>
            </div>
            <Terminal size="auto">
              {cli.map((line, i) => (
                <div key={i} className="min-h-6 whitespace-pre">
                  {line.tone === "cmd" && <span className="text-terminal-muted">$ </span>}
                  <span className={line.tone === "ok" ? "text-terminal-success" : undefined}>
                    {line.text}
                  </span>
                </div>
              ))}
            </Terminal>
          </div>
        </section>
      </main>
      <footer className="border-t">
        <div className="mx-auto flex max-w-6xl items-center justify-between px-6 py-6 text-sm text-muted-foreground">
          <span>Dart on Demand · invite-only early access</span>
          {!landingOnly && <Link to="/console">Sign in</Link>}
        </div>
      </footer>
    </div>
  )
}
