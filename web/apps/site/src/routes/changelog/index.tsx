import { Link, createFileRoute } from "@tanstack/react-router"
import { Badge } from "@workspace/ui/components/badge"
import {
  Card,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"

import { releases } from "@/components/changelog/releases"
import { PageTitle } from "@/components/docs/prose"

export const Route = createFileRoute("/changelog/")({
  component: ChangelogHome,
})

function ChangelogHome() {
  return (
    <>
      <PageTitle lead="What's new in each release of Dart on Demand, in plain words.">
        Changelog
      </PageTitle>
      <ol className="flex flex-col gap-4">
        {releases.map((r, i) => (
          <li key={r.version}>
            <Link to="/changelog/$version" params={{ version: r.version }} className="block">
              <Card>
                <CardHeader>
                  <CardTitle>
                    <span className="flex items-center gap-2">
                      {r.version}
                      {i === 0 && <Badge>Latest</Badge>}
                    </span>
                  </CardTitle>
                  <CardDescription>
                    <time>{r.date}</time>
                    <span aria-hidden="true"> · </span>
                    {r.summary}
                  </CardDescription>
                </CardHeader>
              </Card>
            </Link>
          </li>
        ))}
      </ol>
    </>
  )
}
