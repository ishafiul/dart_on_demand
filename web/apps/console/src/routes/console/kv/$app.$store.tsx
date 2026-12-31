import { useState } from "react"
import { createFileRoute } from "@tanstack/react-router"
import {
  getKvOverviewQueryOptions,
  useKvKeys,
  useKvOverviewSuspense,
  useKvValue,
} from "@workspace/api/endpoints/kv"
import type { KvStore } from "@workspace/api/model"
import { Button } from "@workspace/ui/components/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"
import { Input } from "@workspace/ui/components/input"
import {
  Panel,
  PanelStat,
  PanelStats,
  PanelValue,
} from "@workspace/ui/components/panel"
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@workspace/ui/components/sheet"
import { Skeleton } from "@workspace/ui/components/skeleton"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@workspace/ui/components/table"
import { Terminal } from "@workspace/ui/components/terminal"
import { Search } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import {
  DeleteKey,
  ExportKeys,
  ImportKeys,
  SetKey,
} from "@/components/console/kv-changes"
import { LimitAlert, NO_WRITES } from "@/components/console/limit-alert"
import { ResourceHeader } from "@/components/console/resource-header"
import { routeStates } from "@/components/console/route-states"
import { bytes, count, pretty } from "@/lib/format"

export const Route = createFileRoute("/console/kv/$app/$store")({
  head: ({ params }) => ({
    meta: [{ title: `${params.store} · Dart on Demand` }],
  }),
  loader: ({ context, params }) => {
    void context.queryClient.prefetchQuery(
      getKvOverviewQueryOptions(params.app)
    )
  },
  ...routeStates,
  component: Store,
})

function Store() {
  const { app, store: binding } = Route.useParams()
  const kv = useKvOverviewSuspense(app, {
    query: { refetchInterval: 10_000 },
  }).data
  const store = kv.stores.find((s) => s.binding === binding)
  if (!store)
    return (
      <p className="text-muted-foreground">The app has no store {binding}.</p>
    )
  return (
    <div className="flex flex-col gap-6">
      <ResourceHeader
        list={{ to: "/console/kv", label: "KV" }}
        app={app}
        name={binding}
        declared={store.declared}
      />
      <LimitAlert
        what="writes"
        used={kv.writes}
        limit={kv.write_limit}
        resetsOn={kv.resets_on}
        then={NO_WRITES}
      />
      <Panel>
        <PanelStats>
          <PanelStat label="Keys">
            <PanelValue>{count(store.keys)}</PanelValue>
          </PanelStat>
          <PanelStat label="Size">
            <PanelValue>{bytes(store.bytes)}</PanelValue>
          </PanelStat>
          <PanelStat label="Writes this month">
            <PanelValue>{count(store.writes)}</PanelValue>
          </PanelStat>
          <PanelStat label="Served by">
            <PanelValue>{store.node ?? "-"}</PanelValue>
          </PanelStat>
        </PanelStats>
      </Panel>
      <Keys key={`${app}/${binding}`} app={app} store={store} />
    </div>
  )
}

const PAGE = 50

/** A store's keys, a page at a time, filtered by prefix. */
function Keys({ app, store }: { app: string; store: KvStore }) {
  const [prefix, setPrefix] = useState("")
  // Cursors of the pages before this one, to go back.
  const [cursors, setCursors] = useState<Array<string | undefined>>([undefined])
  const cursor = cursors[cursors.length - 1]
  const [open, setOpen] = useState<string>()
  const page = useKvKeys(app, store.binding, {
    prefix: prefix || undefined,
    cursor,
    limit: PAGE,
  })

  return (
    <Card>
      <CardHeader>
        <CardTitle>Keys</CardTitle>
        <CardDescription>
          As the bucket has them. A write from the last second or two may not
          show yet.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex max-w-sm items-center gap-2">
              <Search className="size-4 shrink-0 text-muted-foreground" />
              <Input
                aria-label="Keys starting with"
                placeholder="Keys starting with…"
                value={prefix}
                onChange={(e) => {
                  setPrefix(e.target.value)
                  setCursors([undefined])
                }}
              />
            </div>
            <div className="flex flex-wrap gap-2">
              <ExportKeys app={app} binding={store.binding} />
              <ImportKeys app={app} binding={store.binding} />
              <SetKey app={app} binding={store.binding} />
            </div>
          </div>
          {page.isPending ? (
            <Skeleton className="h-32 w-full" />
          ) : page.isLoadingError ? (
            <ApiErrorAlert error={page.error} />
          ) : page.data.keys.length === 0 ? (
            <p className="text-sm text-muted-foreground">
              {prefix ? `No keys start with "${prefix}".` : "No keys yet."}
            </p>
          ) : (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Key</TableHead>
                  <TableHead>Size</TableHead>
                  <TableHead>Expires</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {page.data.keys.map((k) => (
                  <TableRow key={k.name}>
                    <TableCell>
                      <Button
                        variant="link"
                        size="sm"
                        onClick={() => setOpen(k.name)}
                      >
                        <span className="max-w-md truncate font-mono">
                          {k.name}
                        </span>
                      </Button>
                    </TableCell>
                    <TableCell>
                      <span className="tabular-nums">{bytes(k.size)}</span>
                    </TableCell>
                    <TableCell>
                      <span className="text-muted-foreground">
                        {k.expires_at
                          ? new Date(k.expires_at).toLocaleString()
                          : "never"}
                      </span>
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
          {page.data && (cursors.length > 1 || page.data.cursor) && (
            <div className="flex gap-2">
              <Button
                variant="outline"
                size="sm"
                disabled={cursors.length === 1}
                onClick={() => setCursors((c) => c.slice(0, -1))}
              >
                Previous
              </Button>
              <Button
                variant="outline"
                size="sm"
                disabled={!page.data.cursor}
                onClick={() =>
                  setCursors((c) => [...c, page.data.cursor ?? undefined])
                }
              >
                Next
              </Button>
            </div>
          )}
        </div>
      </CardContent>
      <Sheet open={open != null} onOpenChange={(o) => !o && setOpen(undefined)}>
        <SheetContent>
          {open != null && (
            <Value
              app={app}
              binding={store.binding}
              keyName={open}
              onDeleted={() => setOpen(undefined)}
            />
          )}
        </SheetContent>
      </Sheet>
    </Card>
  )
}

function Value({
  app,
  binding,
  keyName,
  onDeleted,
}: {
  app: string
  binding: string
  keyName: string
  onDeleted: () => void
}) {
  const v = useKvValue(app, binding, { key: keyName })
  return (
    <>
      <SheetHeader>
        <SheetTitle>
          <span className="font-mono break-all">{keyName}</span>
        </SheetTitle>
        <SheetDescription>
          {v.data
            ? `${bytes(v.data.size)} · ${v.data.expires_at ? `expires ${new Date(v.data.expires_at).toLocaleString()}` : "never expires"}`
            : `In ${binding}`}
        </SheetDescription>
      </SheetHeader>
      <div className="flex min-h-0 flex-1 flex-col gap-2 px-4 pb-4">
        {v.isPending ? (
          <Skeleton className="h-32 w-full" />
        ) : v.isLoadingError ? (
          <ApiErrorAlert error={v.error} />
        ) : (
          <>
            <Terminal size="auto" className="min-h-0 flex-1 overflow-auto">
              <pre className="break-all whitespace-pre-wrap">
                {v.data.text != null ? pretty(v.data.text) : v.data.hex}
              </pre>
            </Terminal>
            <p className="text-xs text-muted-foreground">
              {v.data.text == null
                ? "Not text: its first bytes, in hex."
                : "Text."}
              {v.data.truncated && " Only the start is shown."}
              {(v.data.text == null || v.data.truncated) &&
                " To change it, use dod kv set."}
            </p>
            <div className="flex gap-2">
              {v.data.text != null && !v.data.truncated && (
                <SetKey app={app} binding={binding} value={v.data} />
              )}
              <DeleteKey
                app={app}
                binding={binding}
                keyName={keyName}
                onDeleted={onDeleted}
              />
            </div>
          </>
        )}
      </div>
    </>
  )
}
