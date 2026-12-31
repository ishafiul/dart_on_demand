import { useCallback, useEffect, useRef, useState } from "react"
import { keepPreviousData, useInfiniteQuery } from "@tanstack/react-query"
import { createFileRoute } from "@tanstack/react-router"
import { appLogHistory, useGetApp } from "@workspace/api/endpoints/apps"
import type { RequestDto } from "@workspace/api/model"
import { Badge } from "@workspace/ui/components/badge"
import { Button } from "@workspace/ui/components/button"
import { Card, CardContent } from "@workspace/ui/components/card"
import { Input } from "@workspace/ui/components/input"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@workspace/ui/components/select"
import { Skeleton } from "@workspace/ui/components/skeleton"
import { Status } from "@workspace/ui/components/status"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@workspace/ui/components/table"
import { ToggleGroup, ToggleGroupItem } from "@workspace/ui/components/toggle-group"
import { RefreshCw, Trash2 } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { AppOutput } from "@/components/console/app-output"
import { RequestDetails, type Shown } from "@/components/console/request-details"
import { bytes, micros } from "@/lib/format"
import { stamp } from "@/lib/output"

type Mode = "history" | "live" | "output"
type LogSearch = { view?: Mode; status?: string; method?: string; path?: string }

const STATUS = ["all", "2xx", "3xx", "4xx", "5xx", "errors"] as const
const METHODS = ["all", "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"] as const

export const Route = createFileRoute("/console/apps/$name/logs")({
  head: ({ params }) => ({ meta: [{ title: `Logs · ${params.name} · Dart on Demand` }] }),
  // In the address, so a reload or a shared link shows the same.
  validateSearch: (s: Record<string, unknown>): LogSearch => ({
    ...(s.view === "live" || s.view === "output" ? { view: s.view } : {}),
    ...(STATUS.some((x) => x === s.status) ? { status: String(s.status) } : {}),
    ...(METHODS.some((x) => x === s.method) ? { method: String(s.method) } : {}),
    ...(typeof s.path === "string" && s.path ? { path: s.path } : {}),
  }),
  component: Logs,
})

const ABOUT: Record<Mode, string> = {
  history: "Every request, kept for some days. Headers aren't stored.",
  live: "Requests as they happen, with headers. Leaving this view stops it.",
  output: "What the app prints, with its starts, stops and crashes.",
}

function Logs() {
  const { name } = Route.useParams()
  const { view: mode = "history" } = Route.useSearch()
  const navigate = Route.useNavigate()
  const label = useGetApp(name).data?.label || name
  const [open, setOpen] = useState<Shown>()
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <ToggleGroup
          type="single"
          variant="outline"
          value={mode}
          aria-label="Kind of log"
          onValueChange={(v) => v && void navigate({ search: { view: v as Mode }, replace: true })}
        >
          <ToggleGroupItem value="history">Request log</ToggleGroupItem>
          <ToggleGroupItem value="live">Live</ToggleGroupItem>
          <ToggleGroupItem value="output">Output</ToggleGroupItem>
        </ToggleGroup>
        <p className="text-sm text-muted-foreground">{ABOUT[mode]}</p>
      </div>
      {mode === "history" && <History name={name} onOpen={setOpen} />}
      {mode === "live" && <Live name={name} label={label} onOpen={setOpen} />}
      {mode === "output" && <AppOutput name={name} label={label} />}
      <RequestDetails app={name} shown={open} onClose={() => setOpen(undefined)} />
    </div>
  )
}

/** The stored request log, newest first, with filters. */
function History({ name, onOpen }: { name: string; onOpen: (s: Shown) => void }) {
  const { status = "all", method = "all", path: search = "" } = Route.useSearch()
  const navigate = Route.useNavigate()
  const [typed, setTyped] = useState(search)
  const change = useCallback(
    (to: LogSearch) => void navigate({ search: (cur) => ({ ...cur, ...to }), replace: true }),
    [navigate]
  )
  // Search after typing pauses, not on every key.
  useEffect(() => {
    const path = typed.trim()
    if (path === search) return
    const t = setTimeout(() => change({ path: path || undefined }), 300)
    return () => clearTimeout(t)
  }, [typed, search, change])

  const filters = {
    status: status === "all" ? undefined : status,
    method: method === "all" ? undefined : method,
    search: search || undefined,
  }
  const log = useInfiniteQuery({
    queryKey: ["request-log", name, filters],
    queryFn: ({ pageParam }) => appLogHistory(name, { ...filters, before: pageParam, limit: 50 }),
    initialPageParam: undefined as number | undefined,
    getNextPageParam: (last) => last.next ?? undefined,
    refetchInterval: 10_000,
    // Other filters: the old rows stay until the new ones are here.
    placeholderData: keepPreviousData,
  })
  const rows = log.data?.pages.flatMap((p) => p.logs) ?? []

  return (
    <>
      <div className="flex flex-wrap items-center gap-2">
        <Select value={status} onValueChange={(v) => change({ status: v === "all" ? undefined : v })}>
          <SelectTrigger aria-label="Status">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {STATUS.map((s) => (
              <SelectItem key={s} value={s}>
                {s === "all" ? "All statuses" : s === "errors" ? "Errors (4xx, 5xx)" : s}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Select value={method} onValueChange={(v) => change({ method: v === "all" ? undefined : v })}>
          <SelectTrigger aria-label="Method">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {METHODS.map((m) => (
              <SelectItem key={m} value={m}>
                {m === "all" ? "All methods" : m}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <div className="min-w-48 flex-1">
          <Input type="search" aria-label="Search paths" placeholder="Path contains…" value={typed} onChange={(e) => setTyped(e.target.value)} />
        </div>
        <Button variant="outline" onClick={() => void log.refetch()} disabled={log.isFetching}>
          <RefreshCw />
          Refresh
        </Button>
      </div>
      {log.isPending ? (
        <Skeleton className="h-48 w-full" />
      ) : log.isLoadingError ? (
        <ApiErrorAlert error={log.error} />
      ) : (
        <Card>
          <CardContent>
            {rows.length === 0 ? (
              <p className="text-sm text-muted-foreground">
                No requests{filters.status || filters.method || filters.search ? " match these filters" : " yet"}.
              </p>
            ) : (
              <RequestTable
                rows={rows.map((r) => ({ key: r.log_id, request: r, node: r.node }))}
                onOpen={onOpen}
              />
            )}
          </CardContent>
        </Card>
      )}
      {log.hasNextPage && (
        <Button variant="outline" onClick={() => void log.fetchNextPage()} disabled={log.isFetchingNextPage}>
          {log.isFetchingNextPage ? "Loading…" : "Load older"}
        </Button>
      )}
    </>
  )
}

/** Lines kept on the page. */
const KEEP = 500

/** Live logs: only while this view is open; closing the stream tells the
 * nodes to stop sending this app's requests. */
function Live({ name, label, onOpen }: { name: string; label: string; onOpen: (s: Shown) => void }) {
  const [state, setState] = useState<"connecting" | "live" | "retrying">("connecting")
  const [lines, setLines] = useState<Array<{ key: number; request: RequestDto }>>([])
  const [skipped, setSkipped] = useState(0)
  const seq = useRef(0)

  useEffect(() => {
    const es = new EventSource(`/v1/apps/${encodeURIComponent(name)}/logs/live`)
    es.onopen = () => setState("live")
    es.onerror = () => setState("retrying")
    es.addEventListener("request", (e) => {
      const request = JSON.parse((e as MessageEvent<string>).data) as RequestDto
      seq.current += 1
      const line = { key: seq.current, request }
      setLines((cur) => [line, ...cur].slice(0, KEEP))
    })
    es.addEventListener("skipped", (e) => setSkipped((n) => n + Number((e as MessageEvent<string>).data)))
    return () => es.close()
  }, [name])

  return (
    <>
      <div className="flex items-center justify-between gap-4">
        <Status state={state === "live" ? "running" : "starting"}>
          {state === "live" ? "Live" : state === "connecting" ? "Connecting" : "Reconnecting"}
        </Status>
        {lines.length > 0 && (
          <Button variant="ghost" onClick={() => setLines([])}>
            <Trash2 />
            Clear
          </Button>
        )}
      </div>
      {skipped > 0 && (
        <p className="text-xs text-muted-foreground">
          {skipped} request{skipped === 1 ? "" : "s"} skipped: they came faster than this page could show them.
        </p>
      )}
      <Card>
        <CardContent>
          {lines.length === 0 ? (
            <p className="text-sm text-muted-foreground">Waiting for requests to {label}…</p>
          ) : (
            <RequestTable rows={lines} onOpen={onOpen} />
          )}
        </CardContent>
      </Card>
    </>
  )
}

function RequestTable({
  rows,
  onOpen,
}: {
  rows: Array<{ key: number; request: RequestDto; node?: string }>
  onOpen: (s: Shown) => void
}) {
  return (
    <Table>
      <TableHeader>
        <TableRow>
          <TableHead>Time</TableHead>
          <TableHead>Request</TableHead>
          <TableHead>Status</TableHead>
          <TableHead>Took</TableHead>
          <TableHead>Size</TableHead>
          <TableHead>Client</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {rows.map(({ key, request: q, node }) => (
          <TableRow key={key}>
            <TableCell>
              <span className="font-mono text-muted-foreground">{stamp(q.at)}</span>
            </TableCell>
            <TableCell>
              <button
                type="button"
                onClick={() => onOpen({ request: q, node })}
                className="min-w-48 text-left whitespace-normal underline-offset-4 hover:underline"
                title="Show details"
              >
                <code className="font-mono break-all">
                  {q.method} {q.path}
                </code>
              </button>
              {q.note && <p className="text-xs text-muted-foreground">{q.note}</p>}
            </TableCell>
            <TableCell>
              <Badge variant={q.status >= 500 ? "destructive" : q.status >= 400 ? "outline" : "secondary"}>
                {q.status}
              </Badge>
            </TableCell>
            <TableCell>{micros(q.micros)}</TableCell>
            <TableCell>{q.response_bytes ? bytes(q.response_bytes) : "-"}</TableCell>
            <TableCell>
              <span className="font-mono text-muted-foreground">
                {q.client_ip ?? "-"}
                {q.country ? ` · ${q.country}` : ""}
              </span>
            </TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  )
}
