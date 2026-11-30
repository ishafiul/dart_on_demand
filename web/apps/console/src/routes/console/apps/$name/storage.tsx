import { useState } from "react"
import { Link, createFileRoute } from "@tanstack/react-router"
import { useKvKeys, useKvOverview, useKvValue } from "@workspace/api/endpoints/kv"
import type { KvOverview, KvStore } from "@workspace/api/model"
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
import { Input } from "@workspace/ui/components/input"
import { Panel, PanelStat, PanelStats, PanelValue } from "@workspace/ui/components/panel"
import { Progress } from "@workspace/ui/components/progress"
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
import { CircleAlert, Search } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { bytes, count } from "@/lib/format"

export const Route = createFileRoute("/console/apps/$name/storage")({
  component: Storage,
})

function Storage() {
  const { name } = Route.useParams()
  const kv = useKvOverview(name, { query: { refetchInterval: 10_000 } })
  const [picked, setPicked] = useState<string>()

  if (kv.isPending) return <Skeleton className="h-48 w-full" />
  if (kv.isError) return <ApiErrorAlert error={kv.error} />

  const stores = kv.data.stores
  const store = stores.find((s) => s.binding === picked) ?? stores.at(0)

  return (
    <div className="flex flex-col gap-6">
      <Usage kv={kv.data} />
      {stores.length === 0 ? (
        <NoStores />
      ) : (
        <>
          <Stores stores={stores} picked={store?.binding} onPick={setPicked} />
          {store && <Keys key={store.binding} app={name} store={store} />}
        </>
      )}
    </div>
  )
}

/** Writes this month against the limit, and the stores' totals. */
function Usage({ kv }: { kv: KvOverview }) {
  const limit = kv.write_limit
  const used = limit ? kv.writes / limit : 0
  const keys = kv.stores.reduce((n, s) => n + s.keys, 0)
  const size = kv.stores.reduce((n, s) => n + s.bytes, 0)
  return (
    <div className="flex flex-col gap-4">
      {limit != null && kv.writes >= limit && (
        <Alert variant="destructive">
          <CircleAlert />
          <AlertTitle>No writes left this month</AlertTitle>
          <AlertDescription>
            The app used its {count(limit)} writes for {kv.month}. Until {kv.resets_on}, saving or
            deleting a value fails with status 429. Reads still work.
          </AlertDescription>
        </Alert>
      )}
      <Panel>
        <PanelStats>
          <PanelStat label={limit != null ? `Writes this month, of ${count(limit)}` : "Writes this month"}>
            <PanelValue tone={used >= 0.8 ? "warning" : "default"}>{count(kv.writes)}</PanelValue>
            {limit != null && <Progress value={Math.min(used, 1) * 100} />}
          </PanelStat>
          <PanelStat label="Count starts again">
            <PanelValue>{kv.resets_on}</PanelValue>
          </PanelStat>
          <PanelStat label="Keys">
            <PanelValue>{count(keys)}</PanelValue>
          </PanelStat>
          <PanelStat label="Size">
            <PanelValue>{bytes(size)}</PanelValue>
          </PanelStat>
        </PanelStats>
      </Panel>
      <p className="text-sm text-muted-foreground">
        A save or a delete is one write. Reads are free and not counted.{" "}
        <Link to="/docs/kv" hash="limit" className="underline underline-offset-4">
          About the limit
        </Link>
      </p>
    </div>
  )
}

function Stores({
  stores,
  picked,
  onPick,
}: {
  stores: Array<KvStore>
  picked?: string
  onPick: (binding: string) => void
}) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Stores</CardTitle>
        <CardDescription>
          The app's <code className="font-mono">[[kv]]</code> bindings. Pick one to see its keys.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Store</TableHead>
              <TableHead>Keys</TableHead>
              <TableHead>Size</TableHead>
              <TableHead>Writes this month</TableHead>
              <TableHead>Served by</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {stores.map((s) => (
              <TableRow key={s.binding}>
                <TableCell>
                  <div className="flex items-center gap-2">
                    <Button
                      variant={s.binding === picked ? "secondary" : "ghost"}
                      size="sm"
                      onClick={() => onPick(s.binding)}
                    >
                      <span className="font-mono">{s.binding}</span>
                    </Button>
                    {!s.declared && <Badge variant="outline">not in settings</Badge>}
                  </div>
                </TableCell>
                <TableCell>
                  <span className="tabular-nums">{count(s.keys)}</span>
                </TableCell>
                <TableCell>
                  <span className="tabular-nums">{bytes(s.bytes)}</span>
                </TableCell>
                <TableCell>
                  <span className="tabular-nums">{count(s.writes)}</span>
                </TableCell>
                <TableCell>
                  <span className="text-muted-foreground">
                    {s.node ? <code className="font-mono">{s.node}</code> : "no node (asleep)"}
                  </span>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </CardContent>
    </Card>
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
  const page = useKvKeys(app, store.binding, { prefix: prefix || undefined, cursor, limit: PAGE })

  return (
    <Card>
      <CardHeader>
        <CardTitle>
          Keys in <span className="font-mono">{store.binding}</span>
        </CardTitle>
        <CardDescription>
          Read-only, as the bucket has it. A write from the last second or two may not show yet.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-4">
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
          {page.isPending ? (
            <Skeleton className="h-32 w-full" />
          ) : page.isError ? (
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
                      <Button variant="link" size="sm" onClick={() => setOpen(k.name)}>
                        <span className="max-w-md truncate font-mono">{k.name}</span>
                      </Button>
                    </TableCell>
                    <TableCell>
                      <span className="tabular-nums">{bytes(k.size)}</span>
                    </TableCell>
                    <TableCell>
                      <span className="text-muted-foreground">
                        {k.expires_at ? new Date(k.expires_at).toLocaleString() : "never"}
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
                onClick={() => setCursors((c) => [...c, page.data.cursor ?? undefined])}
              >
                Next
              </Button>
            </div>
          )}
        </div>
      </CardContent>
      <Sheet open={open != null} onOpenChange={(o) => !o && setOpen(undefined)}>
        <SheetContent>
          {open != null && <Value app={app} binding={store.binding} keyName={open} />}
        </SheetContent>
      </Sheet>
    </Card>
  )
}

function Value({ app, binding, keyName }: { app: string; binding: string; keyName: string }) {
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
        ) : v.isError ? (
          <ApiErrorAlert error={v.error} />
        ) : (
          <>
            <Terminal size="auto" className="min-h-0 flex-1 overflow-auto">
              <pre className="break-all whitespace-pre-wrap">
                {v.data.text != null ? pretty(v.data.text) : v.data.hex}
              </pre>
            </Terminal>
            <p className="text-xs text-muted-foreground">
              {v.data.text == null ? "Not text: its first bytes, in hex." : "Text."}
              {v.data.truncated && " Only the start is shown."}
            </p>
          </>
        )}
      </div>
    </>
  )
}

/** JSON indented, anything else as it is. */
function pretty(text: string) {
  try {
    return JSON.stringify(JSON.parse(text), null, 2)
  } catch {
    return text
  }
}

function NoStores() {
  return (
    <Card>
      <CardHeader>
        <CardTitle>No stores yet</CardTitle>
        <CardDescription>
          Give the app a key-value store in its settings (<code className="font-mono">app.toml</code>
          ), deploy, and use it with the <code className="font-mono">dod_platform</code> package.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-3">
          <Terminal size="auto">
            <pre>{`[[kv]]\nbinding = "CACHE"`}</pre>
          </Terminal>
          <Link to="/docs/kv" className="text-sm underline underline-offset-4">
            How to use it
          </Link>
        </div>
      </CardContent>
    </Card>
  )
}
