import { createFileRoute } from "@tanstack/react-router"
import { getListAppsQueryOptions } from "@workspace/api/endpoints/apps"
import { getQueuesOverviewQueryOptions } from "@workspace/api/endpoints/queues"
import { Badge } from "@workspace/ui/components/badge"

import {
  DeadLetters,
  NotDeclared,
  QueueLink,
  Waiting,
  queueTitle,
} from "@/components/console/resource-cells"
import { ResourceList } from "@/components/console/resource-list"
import { routeStates } from "@/components/console/route-states"
import { count } from "@/lib/format"

export const Route = createFileRoute("/console/queues/")({
  head: () => ({ meta: [{ title: "Queues · Dart on Demand" }] }),
  loader: ({ context }) => {
    void context.queryClient.prefetchQuery(getListAppsQueryOptions())
  },
  ...routeStates,
  component: Queues,
})

function Queues() {
  return (
    <ResourceList
      title="Queues"
      description="Your apps' queues. Those with dead letters come first."
      kind="queues"
      options={(app) => getQueuesOverviewQueryOptions(app)}
      columns={["Due", "Later", "Failed before", "Dead letters", "Sent this month"]}
      rows={(data, app) =>
        data.queues.map((q) => ({
          name: queueTitle(q),
          title: (
            <span className="flex items-center gap-2">
              <QueueLink app={app} queue={q} />
              {!q.declared && <NotDeclared />}
              {q.paused && <Badge variant="secondary">paused</Badge>}
            </span>
          ),
          urgent: q.dead_letters > 0,
          cells: [
            <Waiting n={q.due} when={q.due_since} />,
            <Waiting n={q.later} when={q.next_due} />,
            <span className="tabular-nums">{count(q.retrying)}</span>,
            <DeadLetters n={q.dead_letters} />,
            <span className="tabular-nums">{count(q.sent)}</span>,
          ],
        }))
      }
      empty={{
        title: "No queues yet",
        text: "Answer a request now and do the slow part later. Give an app a queue in its settings (app.toml), deploy, and use it with the dod_platform package.",
        settings: `[[queue]]\nname = "emails"`,
        docs: "queues",
      }}
    />
  )
}
