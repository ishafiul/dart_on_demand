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
      <Link to="/docs/runner" className="mt-6 block">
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
    </>
  )
}
