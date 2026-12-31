import { createFileRoute, Link } from "@tanstack/react-router"
import { useListAlerts } from "@workspace/api/endpoints/alerts"
import { useMe } from "@workspace/api/endpoints/users"
import type { AlertDto } from "@workspace/api/model"
import { Badge } from "@workspace/ui/components/badge"
import { Card, CardContent } from "@workspace/ui/components/card"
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
import { AlertSettings } from "@/components/console/alert-settings"
import { PageHeader } from "@/components/page-header"
import { ago, seconds } from "@/lib/format"
import { useTeam } from "@/lib/team"

export const Route = createFileRoute("/console/alerts")({
  head: () => ({ meta: [{ title: "Alerts · Dart on Demand" }] }),
  component: Alerts,
})

function Alerts() {
  const { team, mixed } = useTeam()
  const me = useMe()
  const alerts = useListAlerts({ team }, { query: { refetchInterval: 30_000 } })
  // Whose it is only matters between several, or beside the server's.
  const whose = mixed || (!team && !!me.data?.admin)

  return (
    <div className="flex flex-col gap-8">
      <PageHeader
        title="Alerts"
        description="Apps that crash or answer with errors, limits that are reached, and domains without a valid certificate."
      />
      {alerts.isPending ? (
        <Skeleton className="h-32 w-full" />
      ) : alerts.isLoadingError ? (
        <ApiErrorAlert error={alerts.error} />
      ) : (
        <>
          <section className="flex flex-col gap-4">
            <h2 className="font-heading text-lg font-semibold">Now</h2>
            <Card>
              <CardContent>
                {alerts.data.now.length === 0 ? (
                  <p className="text-muted-foreground">No problems.</p>
                ) : (
                  <ul className="flex flex-col gap-6">
                    {alerts.data.now.map((a) => (
                      <Problem key={a.id} alert={a} whose={whose} />
                    ))}
                  </ul>
                )}
              </CardContent>
            </Card>
          </section>
          {alerts.data.earlier.length > 0 && (
            <section className="flex flex-col gap-4">
              <h2 className="font-heading text-lg font-semibold">
                Last 30 days
              </h2>
              <Card>
                <CardContent>
                  <Table aria-label="Alerts that are over">
                    <TableHeader>
                      <TableRow>
                        <TableHead>Problem</TableHead>
                        <TableHead>Started</TableHead>
                        <TableHead>Lasted</TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {alerts.data.earlier.map((a) => (
                        <TableRow key={a.id}>
                          <TableCell className="min-w-48 whitespace-normal">
                            <p className="flex flex-wrap items-center gap-2">
                              {a.title}
                              {whose && <Whose alert={a} />}
                            </p>
                            <p className="text-xs break-words text-muted-foreground">
                              {a.detail}
                            </p>
                          </TableCell>
                          <TableCell>
                            <When at={a.started_at} />
                          </TableCell>
                          <TableCell>{lasted(a)}</TableCell>
                        </TableRow>
                      ))}
                    </TableBody>
                  </Table>
                </CardContent>
              </Card>
            </section>
          )}
        </>
      )}
      <AlertSettings />
    </div>
  )
}

function Problem({ alert, whose }: { alert: AlertDto; whose: boolean }) {
  // Looked for every half minute: this one wasn't found the last few times.
  const quiet = Date.now() - new Date(alert.seen_at).getTime() > 2 * 60_000
  return (
    <li className="flex flex-col gap-1">
      <div className="flex flex-wrap items-center gap-2">
        <p className="font-medium">
          {alert.app ? (
            <Link
              to="/console/apps/$name"
              params={{ name: alert.app }}
              className="underline-offset-4 hover:underline"
            >
              {alert.title}
            </Link>
          ) : (
            alert.title
          )}
        </p>
        {whose && <Whose alert={alert} />}
      </div>
      <p className="text-sm break-words">{alert.detail}</p>
      <p className="text-sm text-muted-foreground">
        Started <When at={alert.started_at} />
        {quiet && (
          <>
            , last seen <When at={alert.seen_at} />
          </>
        )}
      </p>
    </li>
  )
}

function Whose({ alert }: { alert: AlertDto }) {
  return <Badge variant="secondary">{alert.team ?? "Server"}</Badge>
}

function When({ at }: { at: string }) {
  return (
    <time dateTime={at} title={new Date(at).toLocaleString()}>
      {ago(at)}
    </time>
  )
}

function lasted(a: AlertDto) {
  if (!a.ended_at) return ""
  return seconds(
    (new Date(a.ended_at).getTime() - new Date(a.started_at).getTime()) / 1000
  )
}
