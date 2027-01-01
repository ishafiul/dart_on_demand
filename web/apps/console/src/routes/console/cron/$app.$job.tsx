import { useId } from "react"
import { createFileRoute } from "@tanstack/react-router"
import {
  getListCronJobsQueryOptions,
  useCronRuns,
  useListCronJobsSuspense,
} from "@workspace/api/endpoints/cron"
import type { AppCronJob, CronLastRun } from "@workspace/api/model"
import { Badge } from "@workspace/ui/components/badge"
import {
  Card,
  CardContent,
  CardDescription,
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
import { PauseJob, RunJob } from "@/components/console/cron-changes"
import { NextRun } from "@/components/console/resource-cells"
import { ResourceHeader } from "@/components/console/resource-header"
import { routeStates } from "@/components/console/route-states"
import { docsUrl } from "@/lib/docs"
import { fromNow } from "@/lib/format"

export const Route = createFileRoute("/console/cron/$app/$job")({
  head: ({ params }) => ({
    meta: [{ title: `${params.job} · Dart on Demand` }],
  }),
  loader: ({ context, params }) => {
    void context.queryClient.prefetchQuery(
      getListCronJobsQueryOptions(params.app)
    )
  },
  ...routeStates,
  component: Job,
})

const REFRESH = 5_000

function Job() {
  const { app, job: wanted } = Route.useParams()
  const jobs = useListCronJobsSuspense(app, {
    query: { refetchInterval: REFRESH },
  }).data
  const job = jobs.find((j) => j.name === wanted)
  if (!job) {
    return (
      <p className="text-muted-foreground">
        The app's live version has no cron job {wanted}.
      </p>
    )
  }
  return (
    <div className="flex flex-col gap-6">
      <ResourceHeader
        list={{ to: "/console/cron", label: "Cron jobs" }}
        app={app}
        name={job.name}
        declared
        paused={job.paused}
      />
      <Card>
        <CardHeader>
          <CardTitle>Schedule</CardTitle>
          <CardDescription>
            <code className="font-mono">{job.schedule}</code> in {job.timezone ?? "UTC"}, handled by{" "}
            <code className="font-mono">{job.path ?? "CronJobs.on"}</code>.{" "}
            {job.next_run != null ? (
              <>
                Next run: <NextRun job={job} />.
              </>
            ) : (
              "It runs only when you start it, until you resume it."
            )}{" "}
            <a href={docsUrl("cron")} target="_blank" rel="noreferrer" className="underline underline-offset-4">
              About cron jobs
            </a>
          </CardDescription>
        </CardHeader>
        <CardContent>
          <div className="flex flex-wrap items-center gap-2">
            <RunJob app={app} job={job} />
            <PauseJob app={app} job={job} />
          </div>
        </CardContent>
      </Card>
      <Runs app={app} job={job} />
    </div>
  )
}

/** The runs the job's node keeps: the last 20. */
function Runs({ app, job }: { app: string; job: AppCronJob }) {
  const heading = useId()
  const runs = useCronRuns(app, job.name, {
    query: { refetchInterval: REFRESH },
  })
  return (
    <Card>
      <CardHeader>
        <CardTitle id={heading}>Last runs</CardTitle>
        <CardDescription>
          The last 20, with each try of a run that failed. What the app printed
          is in its logs.
        </CardDescription>
      </CardHeader>
      <CardContent>
        {runs.isPending ? (
          <Skeleton className="h-32 w-full" />
        ) : runs.isLoadingError ? (
          <ApiErrorAlert error={runs.error} />
        ) : runs.data.length === 0 ? (
          <p className="text-sm text-muted-foreground">No runs yet.</p>
        ) : (
          <Table aria-labelledby={heading}>
            <TableHeader>
              <TableRow>
                <TableHead>Started</TableHead>
                <TableHead>Result</TableHead>
                <TableHead>Took</TableHead>
                <TableHead>Started by</TableHead>
                <TableHead>Error</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {runs.data.map((r) => (
                <TableRow key={r.started_at}>
                  <TableCell>
                    <span title={new Date(r.started_at).toLocaleString()}>
                      {fromNow(r.started_at)}
                    </span>
                  </TableCell>
                  <TableCell>
                    <Badge
                      variant={r.error == null ? "secondary" : "destructive"}
                    >
                      {r.error == null ? "ok" : "failed"}
                    </Badge>
                  </TableCell>
                  <TableCell>
                    <span className="tabular-nums">
                      {(r.took_ms / 1000).toFixed(1)} s
                    </span>
                  </TableCell>
                  <TableCell>{startedBy(r)}</TableCell>
                  <TableCell>
                    <span className="block max-w-md min-w-48 break-words whitespace-normal text-muted-foreground">
                      {r.error ?? "-"}
                    </span>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
      </CardContent>
    </Card>
  )
}

function startedBy(r: CronLastRun) {
  const who = r.manual ? "hand" : "schedule or app"
  return r.attempt > 1 ? `${who}, try ${r.attempt}` : who
}
