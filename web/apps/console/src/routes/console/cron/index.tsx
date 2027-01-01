import { createFileRoute } from "@tanstack/react-router"
import { getListAppsQueryOptions } from "@workspace/api/endpoints/apps"
import { getListCronJobsQueryOptions } from "@workspace/api/endpoints/cron"
import { Badge } from "@workspace/ui/components/badge"

import { CronJobLink, LastRun, NextRun } from "@/components/console/resource-cells"
import { ResourceList } from "@/components/console/resource-list"
import { routeStates } from "@/components/console/route-states"

export const Route = createFileRoute("/console/cron/")({
  head: () => ({ meta: [{ title: "Cron jobs · Dart on Demand" }] }),
  loader: ({ context }) => {
    void context.queryClient.prefetchQuery(getListAppsQueryOptions())
  },
  ...routeStates,
  component: CronJobs,
})

function CronJobs() {
  return (
    <ResourceList
      title="Cron jobs"
      description="Work your apps do on a schedule. Jobs whose last run failed come first."
      kind="cron"
      options={(app) => getListCronJobsQueryOptions(app)}
      columns={["Schedule", "Next run", "Last run", "Handled by"]}
      rows={(jobs, app) =>
        jobs.map((j) => ({
          name: j.name,
          title: (
            <span className="flex items-center gap-2">
              <CronJobLink app={app} job={j} />
              {j.paused && <Badge variant="secondary">paused</Badge>}
            </span>
          ),
          urgent: j.last_run?.error != null,
          cells: [
            <span className="flex flex-col">
              <code className="font-mono">{j.schedule}</code>
              <span className="text-xs text-muted-foreground">{j.timezone ?? "UTC"}</span>
            </span>,
            <NextRun job={j} />,
            <LastRun job={j} />,
            <span className="block min-w-32 font-mono break-all whitespace-normal text-muted-foreground">{j.path ?? "CronJobs.on"}</span>,
          ],
        }))
      }
      empty={{
        title: "No cron jobs yet",
        text: "Run work on a schedule, such as a nightly cleanup. Give an app a job in its settings (app.toml), deploy, and handle it with the dod_platform package.",
        settings: `[[cron]]\nname = "cleanup"\nschedule = "0 3 * * *"\ntimezone = "Europe/Berlin"`,
        docs: "cron",
      }}
    />
  )
}
