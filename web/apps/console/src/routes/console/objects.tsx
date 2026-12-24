import { createFileRoute } from "@tanstack/react-router"
import { getListAppsQueryOptions } from "@workspace/api/endpoints/apps"
import { getKvOverviewQueryOptions } from "@workspace/api/endpoints/kv"

import { NotDeclared } from "@/components/console/resource-cells"
import { ResourceList } from "@/components/console/resource-list"
import { routeStates } from "@/components/console/route-states"
import { count, fromNow } from "@/lib/format"

export const Route = createFileRoute("/console/objects")({
  head: () => ({ meta: [{ title: "Durable objects · Dart on Demand" }] }),
  loader: ({ context }) => {
    void context.queryClient.prefetchQuery(getListAppsQueryOptions())
  },
  ...routeStates,
  component: Objects,
})

function Objects() {
  return (
    <ResourceList
      title="Durable objects"
      description="Your apps' namespaces. Each object has its own storage and runs on one node at a time."
      kind="durable_objects"
      options={(app) => getKvOverviewQueryOptions(app)}
      columns={["Objects", "Open WebSockets", "Alarms waiting", "Next alarm"]}
      rows={(kv) =>
        kv.objects.map((n) => ({
          name: n.binding,
          title: (
            <span className="flex items-center gap-2">
              <span className="font-mono font-medium">{n.binding}</span>
              {!n.declared && <NotDeclared />}
            </span>
          ),
          cells: [
            <span className="tabular-nums">{count(n.objects)}</span>,
            <span className="tabular-nums">{count(n.websockets)}</span>,
            <span className="tabular-nums">{count(n.alarms)}</span>,
            <span className="text-muted-foreground">
              {n.next_alarm != null ? fromNow(n.next_alarm) : "-"}
            </span>,
          ],
        }))
      }
      empty={{
        title: "No durable objects yet",
        text: "Give an app a namespace in its settings (app.toml), deploy, and register the class with the dod_platform package.",
        settings: `[[durable_objects]]\nbinding = "ROOMS"`,
        docs: "objects",
      }}
    />
  )
}
