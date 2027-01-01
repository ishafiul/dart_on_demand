import { Link, createFileRoute } from "@tanstack/react-router"
import {
  Card,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"

import { P, PageTitle } from "@/components/docs/prose"

export const Route = createFileRoute("/docs/")({
  component: DocsHome,
})

function DocsHome() {
  return (
    <>
      <PageTitle lead="How Dart on Demand works, in plain words.">Docs</PageTitle>
      <P>
        Your app is a Dart server. It starts when a request comes in and stops when it's quiet, so
        it uses no memory while idle. These pages explain the parts around it.
      </P>
      <Link to="/docs/start" className="mt-6 block">
        <Card>
          <CardHeader>
            <CardTitle>Get started</CardTitle>
            <CardDescription>
              Get an account, install the CLI, and deploy your first app. Then keep data with KV
              and count exactly with a durable object.
            </CardDescription>
          </CardHeader>
        </Card>
      </Link>
      <Link to="/docs/cli" className="mt-4 block">
        <Card>
          <CardHeader>
            <CardTitle>CLI</CardTitle>
            <CardDescription>
              Every dod command on one page: deploy, roll back, secrets, teams and tokens.
            </CardDescription>
          </CardHeader>
        </Card>
      </Link>
      <Link to="/docs/runner" className="mt-4 block">
        <Card>
          <CardHeader>
            <CardTitle>How the runner works</CardTitle>
            <CardDescription>
              Apps run only while they have visitors and start in about 30 ms. How requests,
              sleeping, deploys and the walls between apps work.
            </CardDescription>
          </CardHeader>
        </Card>
      </Link>
      <Link to="/docs/kv" className="mt-4 block">
        <Card>
          <CardHeader>
            <CardTitle>Storing data (KV)</CardTitle>
            <CardDescription>
              Keep data between requests, even though your app stops when idle. How the stores are
              kept safe in an S3 bucket and shared by many servers.
            </CardDescription>
          </CardHeader>
        </Card>
      </Link>
      <Link to="/docs/objects" className="mt-4 block">
        <Card>
          <CardHeader>
            <CardTitle>Durable objects</CardTitle>
            <CardDescription>
              A small piece of your app with its own data, like one chat room or one counter. It
              runs in one place at a time, so it can count exactly.
            </CardDescription>
          </CardHeader>
        </Card>
      </Link>
      <Link to="/changelog" className="mt-4 block">
        <Card>
          <CardHeader>
            <CardTitle>Changelog</CardTitle>
            <CardDescription>
              What's new in each release: features, bug fixes and security fixes.
            </CardDescription>
          </CardHeader>
        </Card>
      </Link>
    </>
  )
}
