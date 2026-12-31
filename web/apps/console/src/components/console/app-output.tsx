import { useEffect, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { appOutput, useAppOutput } from "@workspace/api/endpoints/apps"
import type { OutputLine, RequestDto } from "@workspace/api/model"
import { Button } from "@workspace/ui/components/button"
import { Input } from "@workspace/ui/components/input"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@workspace/ui/components/select"
import { Skeleton } from "@workspace/ui/components/skeleton"
import { Terminal, TerminalLine } from "@workspace/ui/components/terminal"

import { ApiErrorAlert } from "@/components/api-error"
import { stamp, withNewer, withOlder } from "@/lib/output"
import type { Shown } from "@/lib/output"

const KINDS = {
  all: "Everything",
  problems: "Problems",
  out: "Printed (stdout)",
  err: "Errors (stderr)",
  node: "Starts and stops",
} as const

/** What an app printed, with its starts, stops and crashes: the newest at the
 * end, and new lines as they come. */
export function AppOutput({ name, label }: { name: string; label: string }) {
  const client = useQueryClient()
  const [kind, setKind] = useState<string>("all")
  const [typed, setTyped] = useState("")
  const [search, setSearch] = useState("")
  // Search after typing pauses, not on every key.
  useEffect(() => {
    const t = setTimeout(() => setSearch(typed.trim()), 300)
    return () => clearTimeout(t)
  }, [typed])

  const filters = {
    kind: kind === "all" ? undefined : kind,
    search: search || undefined,
    limit: 500,
  }
  const key = ["app-output", name, filters]
  // The first time the newest page, then only what came after it.
  const output = useQuery({
    queryKey: key,
    queryFn: async ({ signal }): Promise<Shown> => {
      const after = client.getQueryData<Shown>(key)?.lines.at(-1)?.seq
      const page = await appOutput(name, { ...filters, after }, { signal })
      // Read again: older lines may have been loaded meanwhile.
      const shown = client.getQueryData<Shown>(key)
      return after != null && shown ? withNewer(shown, page.lines) : page
    },
    refetchInterval: 2_000,
  })
  const older = useMutation({
    mutationFn: (before?: number) => appOutput(name, { ...filters, before }),
    onSuccess: (page) => client.setQueryData<Shown>(key, (cur) => cur && withOlder(cur, page)),
  })
  const lines = output.data?.lines ?? []

  return (
    <>
      <div className="flex flex-wrap items-center gap-2">
        <Select value={kind} onValueChange={setKind}>
          <SelectTrigger aria-label="Kind of line">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {Object.entries(KINDS).map(([k, text]) => (
              <SelectItem key={k} value={k}>
                {text}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <div className="min-w-48 flex-1">
          <Input
            aria-label="Search the output"
            placeholder="Text contains…"
            value={typed}
            onChange={(e) => setTyped(e.target.value)}
          />
        </div>
        {output.data?.more && (
          <Button variant="outline" onClick={() => older.mutate(lines[0]?.seq)} disabled={older.isPending}>
            {older.isPending ? "Loading…" : "Load older"}
          </Button>
        )}
      </div>
      {output.isLoadingError && <ApiErrorAlert error={output.error} />}
      {older.isError && <ApiErrorAlert error={older.error} />}
      {output.isPending ? (
        <Skeleton className="h-128 w-full" />
      ) : output.data && lines.length === 0 ? (
        <p className="text-sm text-muted-foreground">
          {filters.kind || filters.search
            ? "No lines match these filters."
            : `Nothing yet. What ${label} prints shows here, a few seconds after it does.`}
        </p>
      ) : (
        <Lines label={`Output of ${label}`} lines={lines} size="log" />
      )}
    </>
  )
}

/** What the app printed while it served a request. Nothing ties a line to a
 * request, so it's by time, on the node that served it. */
export function OutputAround({ name, request, node }: { name: string; request: RequestDto; node?: string }) {
  const output = useAppOutput(
    name,
    {
      node,
      from: Math.floor(request.at - request.micros / 1000 - 200),
      to: request.at + 300,
      limit: 200,
    },
    // A live request can be here before its lines are.
    { query: { refetchInterval: 5_000 } }
  )
  if (output.isPending) return <Skeleton className="h-24 w-full" />
  if (output.isLoadingError) return <ApiErrorAlert error={output.error} />
  if (output.data.lines.length === 0) {
    return <p className="text-sm text-muted-foreground">The app printed nothing at that time.</p>
  }
  return <Lines label="Output around this request" lines={output.data.lines} size="auto" />
}

function Lines({ label, lines, size }: { label: string; lines: Array<OutputLine>; size: "log" | "auto" }) {
  return (
    // Not read out as it changes: it can be many lines a second.
    <Terminal size={size} role="log" aria-live="off" aria-label={label} tabIndex={0}>
      <div>
        {lines.map((l) => (
          <TerminalLine key={l.seq} wrap>
            <time
              className="shrink-0 text-terminal-muted tabular-nums"
              dateTime={new Date(l.at).toISOString()}
              title={`${new Date(l.at).toLocaleString("en-GB")} on ${l.node}`}
            >
              {stamp(l.at)}
            </time>
            <span
              data-kind={l.kind}
              className="w-14 shrink-0 text-terminal-muted data-[kind=crash]:text-terminal-warning data-[kind=err]:text-terminal-warning data-[kind=limit]:text-terminal-warning data-[kind=start]:text-terminal-success data-[kind=warn]:text-terminal-warning"
            >
              {l.kind}
            </span>
            <span className="min-w-0 flex-1">{l.text}</span>
          </TerminalLine>
        ))}
      </div>
    </Terminal>
  )
}
