import { createFileRoute } from "@tanstack/react-router"
import {
  useGetApp,
  useListEvents,
  useListVersions,
} from "@workspace/api/endpoints/apps"
import { Badge } from "@workspace/ui/components/badge"
import {
  Card,
  CardContent,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"
import { Skeleton } from "@workspace/ui/components/skeleton"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@workspace/ui/components/table"

import { ApiErrorAlert } from "@/components/api-error"
import { ago, megabytes } from "@/lib/format"

export const Route = createFileRoute("/console/apps/$name")({
  head: ({ params }) => ({
    meta: [{ title: `${params.name} · Dart on Demand` }],
  }),
  component: AppPage,
})

function AppPage() {
  const { name } = Route.useParams()
  const app = useGetApp(name)
  const versions = useListVersions(name)
  const events = useListEvents(name)

  if (app.isPending) return <Skeleton className="h-24 w-full" />
  if (app.isError) return <ApiErrorAlert error={app.error} />

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-wrap items-center gap-3">
        <h1 className="font-heading text-2xl font-semibold">{app.data.name}</h1>
        <Badge variant="secondary">{app.data.team}</Badge>
        {app.data.live ? (
          <Badge>live</Badge>
        ) : (
          <Badge variant="outline">offline</Badge>
        )}
      </div>

      <Card>
        <CardHeader>
          <CardTitle>Versions</CardTitle>
        </CardHeader>
        <CardContent>
          {versions.isError ? (
            <ApiErrorAlert error={versions.error} />
          ) : (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Version</TableHead>
                  <TableHead>Deployed</TableHead>
                  <TableHead>Size</TableHead>
                  <TableHead>Env</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {(versions.data ?? []).map((v) => (
                  <TableRow key={v.version}>
                    <TableCell>
                      <code className="font-mono">{v.version}</code>{" "}
                      {v.live ? <Badge>live</Badge> : null}
                    </TableCell>
                    <TableCell>{ago(v.deployed_at)}</TableCell>
                    <TableCell>{megabytes(v.size)}</TableCell>
                    <TableCell>{v.settings.env.join(", ") || "-"}</TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>History</CardTitle>
        </CardHeader>
        <CardContent>
          {events.isError ? (
            <ApiErrorAlert error={events.error} />
          ) : (
            <Table>
              <TableBody>
                {(events.data ?? []).map((e, i) => (
                  <TableRow key={i}>
                    <TableCell>{ago(e.at)}</TableCell>
                    <TableCell>{e.action}</TableCell>
                    <TableCell>{e.by ?? "-"}</TableCell>
                    <TableCell>
                      <span className="text-muted-foreground">{e.detail}</span>
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
        </CardContent>
      </Card>
    </div>
  )
}
