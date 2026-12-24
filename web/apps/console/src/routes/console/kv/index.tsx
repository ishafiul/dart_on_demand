import { createFileRoute } from "@tanstack/react-router"
import { getListAppsQueryOptions } from "@workspace/api/endpoints/apps"
import { getKvOverviewQueryOptions } from "@workspace/api/endpoints/kv"

import { NotDeclared, StoreLink } from "@/components/console/resource-cells"
import { ResourceList } from "@/components/console/resource-list"
import { routeStates } from "@/components/console/route-states"
import { bytes, count } from "@/lib/format"

export const Route = createFileRoute("/console/kv/")({
  head: () => ({ meta: [{ title: "KV · Dart on Demand" }] }),
  loader: ({ context }) => {
    void context.queryClient.prefetchQuery(getListAppsQueryOptions())
  },
  ...routeStates,
  component: Stores,
})

function Stores() {
  return (
    <ResourceList
      title="KV"
      description="Your apps' key-value stores."
      kind="kv"
      options={(app) => getKvOverviewQueryOptions(app)}
      columns={["Keys", "Size", "Writes this month", "Served by"]}
      rows={(kv, app) =>
        kv.stores.map((s) => ({
          name: s.binding,
          title: (
            <span className="flex items-center gap-2">
              <StoreLink app={app} store={s.binding} />
              {!s.declared && <NotDeclared />}
            </span>
          ),
          cells: [
            <span className="tabular-nums">{count(s.keys)}</span>,
            <span className="tabular-nums">{bytes(s.bytes)}</span>,
            <span className="tabular-nums">{count(s.writes)}</span>,
            <span className="font-mono text-muted-foreground">{s.node ?? "-"}</span>,
          ],
        }))
      }
      empty={{
        title: "No stores yet",
        text: "Give an app a key-value store in its settings (app.toml), deploy, and use it with the dod_platform package.",
        settings: `[[kv]]\nbinding = "CACHE"`,
        docs: "kv",
      }}
    />
  )
}
