import { useQueryClient } from "@tanstack/react-query"
import { Link, createFileRoute } from "@tanstack/react-router"
import {
  useAppLive,
  useDeleteVersion,
  useGetApp,
  useListEvents,
  useListVersions,
} from "@workspace/api/endpoints/apps"
import { Alert, AlertDescription, AlertTitle } from "@workspace/ui/components/alert"
import { Badge } from "@workspace/ui/components/badge"
import { Button } from "@workspace/ui/components/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"
import {
  Panel,
  PanelStat,
  PanelStats,
  PanelValue,
} from "@workspace/ui/components/panel"
import { Progress } from "@workspace/ui/components/progress"
import { Skeleton } from "@workspace/ui/components/skeleton"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@workspace/ui/components/table"
import { CircleAlert, Trash2, Undo2 } from "lucide-react"

import { Confirm } from "@/components/console/confirm"
import { ApiErrorAlert } from "@/components/api-error"
import { RollbackDialog } from "@/components/console/rollback-dialog"
import { actionName } from "@/lib/audit"
import { ago, count, cpu, megabytes, seconds } from "@/lib/format"
import { sourceText } from "@/lib/source"

export const Route = createFileRoute("/console/apps/$name/")({
  head: ({ params }) => ({ meta: [{ title: `Overview · ${params.name} · Dart on Demand` }] }),
  component: Overview,
})

function Overview() {
  const { name } = Route.useParams()
  const versions = useListVersions(name)
  const events = useListEvents(name)

  return (
    <div className="flex flex-col gap-6">
      <KeepsCrashing name={name} />
      <LiveStats name={name} />

      <div className="grid gap-6 lg:grid-cols-5">
        <Card id="versions" className="scroll-mt-6 lg:col-span-3">
          <CardHeader>
            <CardTitle>Versions</CardTitle>
            <CardDescription>Newest first. Old ones are deleted by themselves, except the live one.</CardDescription>
          </CardHeader>
          <CardContent>
            {versions.isLoadingError ? (
              <ApiErrorAlert error={versions.error} />
            ) : versions.isPending ? (
              <Skeleton className="h-32 w-full" />
            ) : versions.data.length === 0 ? (
              <p className="text-sm text-muted-foreground">Nothing deployed yet.</p>
            ) : (
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Version</TableHead>
                    <TableHead>Deployed</TableHead>
                    <TableHead>Size</TableHead>
                    <TableHead />
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {versions.data.map((v) => (
                    <TableRow key={v.version}>
                      <TableCell>
                        <div className="flex items-center gap-2">
                          <code className="font-mono">{v.version}</code>
                          {v.live && <Badge variant="secondary">Live</Badge>}
                        </div>
                        <p className="min-w-40 text-xs whitespace-normal text-muted-foreground">
                          {v.build
                            ? `Dart ${v.dart} · ${v.target}`
                            : v.spa
                              ? "Static site · single-page app"
                              : "Static site"}
                          {v.settings.env.length > 0 &&
                            ` · env: ${v.settings.env.join(", ")}`}
                        </p>
                        {sourceText(v.source) && (
                          <p className="min-w-40 text-xs break-words whitespace-normal text-muted-foreground">
                            {sourceText(v.source)}
                          </p>
                        )}
                      </TableCell>
                      <TableCell>
                        {ago(v.deployed_at)}
                        {v.source?.by && (
                          <p className="text-xs text-muted-foreground">{v.source.by}</p>
                        )}
                      </TableCell>
                      <TableCell>{megabytes(v.size)}</TableCell>
                      <TableCell className="text-right">
                        {!v.live && (
                          <div className="flex justify-end gap-1">
                            <RollbackDialog
                              app={name}
                              version={v.version}
                              trigger={
                                <Button variant="outline" size="sm">
                                  <Undo2 />
                                  Roll back
                                </Button>
                              }
                            />
                            <DeleteVersion app={name} version={v.version} />
                          </div>
                        )}
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            )}
          </CardContent>
        </Card>

        <Card className="lg:col-span-2">
          <CardHeader>
            <CardTitle>History</CardTitle>
          </CardHeader>
          <CardContent>
            {events.isLoadingError ? (
              <ApiErrorAlert error={events.error} />
            ) : events.isPending ? (
              <Skeleton className="h-32 w-full" />
            ) : events.data.length === 0 ? (
              <p className="text-sm text-muted-foreground">Nothing yet.</p>
            ) : (
              <ul className="flex flex-col gap-3">
                {events.data.map((e, i) => (
                  <li key={i} className="flex justify-between gap-4 text-sm">
                    <div className="min-w-0">
                      <p>
                        {actionName(e.action)}{" "}
                        <span className="text-muted-foreground">{e.detail}</span>
                      </p>
                      <p className="text-xs text-muted-foreground">{e.by ?? "-"}</p>
                    </div>
                    <span className="shrink-0 text-xs text-muted-foreground">
                      {ago(e.at)}
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </CardContent>
        </Card>
      </div>
    </div>
  )
}

function DeleteVersion({ app, version }: { app: string; version: string }) {
  const remove = useDeleteVersion()
  const queryClient = useQueryClient()
  return (
    <Confirm
      trigger={
        <Button variant="ghost" size="sm" aria-label={`Delete version ${version}`}>
          <Trash2 />
        </Button>
      }
      action="Delete version"
      title={`Delete version ${version}?`}
      text="You can't roll back to it any more. The live version isn't touched."
      pending={remove.isPending}
      error={remove.error}
      reset={remove.reset}
      run={(done) =>
        remove.mutate(
          { name: app, version },
          {
            onSuccess: () => {
              done()
              void queryClient.invalidateQueries()
            },
          }
        )
      }
    />
  )
}

/** Why the app doesn't stay up, and when it is tried again. */
function KeepsCrashing({ name }: { name: string }) {
  const crashing = useAppLive(name, { query: { refetchInterval: 2000 } }).data?.crashing
  if (!crashing) return null
  return (
    <Alert variant="destructive">
      <CircleAlert />
      <AlertTitle>It crashed {crashing.in_a_row} times in a row</AlertTitle>
      <AlertDescription>
        <p>
          The last time: <span className="break-all">{crashing.why}</span>.{" "}
          {crashing.wait_secs > 0
            ? `Requests get an error until it may start again, in ${seconds(crashing.wait_secs)}.`
            : "The next request starts it again."}{" "}
          A new version, or changed secrets, start at once.
        </p>
        <Link to="/console/apps/$name/logs" params={{ name }} className="underline underline-offset-4">
          See what it printed
        </Link>
      </AlertDescription>
    </Alert>
  )
}

/** State, CPU, memory and counts, from the nodes' reports (every 2 s). */
function LiveStats({ name }: { name: string }) {
  const app = useGetApp(name)
  const live = useAppLive(name, { query: { refetchInterval: 2000 } })
  const r = live.data
  if (!r || !app.data?.live) return null
  const running = r.state === "serving" || r.state === "idle"
  const limit = r.mem_limit_bytes ?? undefined
  return (
    <Panel>
      <PanelStats>
        <PanelStat label={running && r.copies > 1 ? `CPU · ${r.copies} copies` : "CPU"}>
          <PanelValue>{running && r.cpu_percent != null ? cpu(r.cpu_percent) : "-"}</PanelValue>
        </PanelStat>
        <PanelStat label={limit ? `Memory of ${megabytes(limit)}` : "Memory"}>
          <PanelValue>{running && r.mem_bytes != null ? megabytes(r.mem_bytes) : "0 MB"}</PanelValue>
          {limit && <Progress value={((running ? r.mem_bytes ?? 0 : 0) / limit) * 100} />}
        </PanelStat>
        <PanelStat label="Last request">
          <PanelValue>
            {r.state === "serving"
              ? `${r.in_flight} in flight`
              : r.idle_secs != null
                ? `${seconds(r.idle_secs)} ago`
                : "-"}
          </PanelValue>
        </PanelStat>
        <PanelStat label="Requests · cold starts">
          <PanelValue>
            {count(r.requests)} · {count(r.starts)}
          </PanelValue>
        </PanelStat>
      </PanelStats>
    </Panel>
  )
}
