import { useState } from "react"
import { useAuditLog, useTeamAuditLog } from "@workspace/api/endpoints/audit"
import type { About, AuditEntry } from "@workspace/api/model"
import { Button } from "@workspace/ui/components/button"
import { Card, CardContent } from "@workspace/ui/components/card"
import { Field, FieldLabel } from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@workspace/ui/components/select"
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
import { actionName } from "@/lib/audit"
import { ago } from "@/lib/format"

/** As many as the API gives at once: with fewer, there are no older ones. */
const PAGE = 100

const abouts: Array<{ value: About; label: string; server?: true }> = [
  { value: "apps", label: "Deploys and apps" },
  { value: "secrets", label: "Secrets" },
  { value: "data", label: "Stored data" },
  { value: "domains", label: "Domains" },
  { value: "teams", label: "Teams" },
  { value: "tokens", label: "API tokens" },
  { value: "signins", label: "Sign-ins", server: true },
  { value: "people", label: "Accounts", server: true },
  { value: "server", label: "Nodes, updates and backups", server: true },
]

/** Who did what: in `team`, or without one on the whole server. */
export function AuditLog({ team }: { team?: string }) {
  const [about, setAbout] = useState<About | "all">("all")
  const [by, setBy] = useState("")
  // Where each page starts; the first one at the newest entry.
  const [pages, setPages] = useState<Array<number | undefined>>([undefined])
  const again = () => setPages([undefined])

  return (
    <div className="flex flex-col gap-4">
      <form
        className="flex flex-wrap items-end gap-4"
        onSubmit={(e) => {
          e.preventDefault()
          setBy(String(new FormData(e.currentTarget).get("by") ?? "").trim())
          again()
        }}
      >
        <Field className="w-56">
          <FieldLabel htmlFor="audit-about">About</FieldLabel>
          <Select
            value={about}
            onValueChange={(v) => {
              setAbout(v as About | "all")
              again()
            }}
          >
            <SelectTrigger id="audit-about">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="all">Everything</SelectItem>
              {abouts
                .filter((a) => !team || !a.server)
                .map((a) => (
                  <SelectItem key={a.value} value={a.value}>
                    {a.label}
                  </SelectItem>
                ))}
            </SelectContent>
          </Select>
        </Field>
        <Field className="w-72">
          <FieldLabel htmlFor="audit-by">By (email address)</FieldLabel>
          <Input id="audit-by" name="by" type="search" inputMode="email" autoComplete="off" spellCheck={false} />
        </Field>
        <Button type="submit" variant="outline">
          Show
        </Button>
      </form>
      <Card>
        <CardContent>
          <Table aria-label="Audit log">
            <TableHeader>
              <TableRow>
                <TableHead>When</TableHead>
                <TableHead>Who</TableHead>
                <TableHead>What</TableHead>
                <TableHead>{team ? "App" : "Team and app"}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {pages.map((before, i) => (
                <Page
                  key={`${about} ${by} ${before ?? ""}`}
                  team={team}
                  about={about === "all" ? undefined : about}
                  by={by || undefined}
                  before={before}
                  last={i === pages.length - 1}
                  onOlder={(from) => setPages((p) => [...p, from])}
                />
              ))}
            </TableBody>
          </Table>
        </CardContent>
      </Card>
    </div>
  )
}

function Page({
  team,
  about,
  by,
  before,
  last,
  onOlder,
}: {
  team?: string
  about?: About
  by?: string
  before?: number
  last: boolean
  onOlder: (from: number) => void
}) {
  const params = { about, by, before }
  // New entries would push others between two pages: it stays as it was read.
  const query = { refetchOnWindowFocus: false, refetchOnReconnect: false }
  const server = useAuditLog(params, { query: { ...query, enabled: !team } })
  const teams = useTeamAuditLog(team ?? "", params, { query: { ...query, enabled: !!team } })
  const log = team ? teams : server
  const end = log.data?.at(-1)

  if (log.isPending) {
    return (
      <Wide>
        <Skeleton className="h-24 w-full" />
      </Wide>
    )
  }
  if (log.isLoadingError) {
    return (
      <Wide>
        <ApiErrorAlert error={log.error} />
      </Wide>
    )
  }
  return (
    <>
      {log.data.map((e) => (
        <Entry key={e.id} entry={e} team={team} />
      ))}
      {!end && before === undefined && (
        <Wide>
          <p className="text-muted-foreground">Nothing here.</p>
        </Wide>
      )}
      {last && end && log.data.length >= PAGE && (
        <Wide>
          <Button variant="outline" onClick={() => onOlder(end.id)}>
            Show older
          </Button>
        </Wide>
      )}
    </>
  )
}

function Wide({ children }: { children: React.ReactNode }) {
  return (
    <TableRow>
      <TableCell colSpan={4}>{children}</TableCell>
    </TableRow>
  )
}

function Entry({ entry, team }: { entry: AuditEntry; team?: string }) {
  const who = entry.by ?? (entry.by_deleted ? "A deleted account" : "Not signed in")
  const where = [team ? undefined : entry.team, entry.app].filter(Boolean).join(" · ")
  return (
    <TableRow>
      <TableCell>
        <time dateTime={entry.at} title={new Date(entry.at).toLocaleString()}>
          {ago(entry.at)}
        </time>
      </TableCell>
      <TableCell>
        <span className={entry.by ? undefined : "text-muted-foreground"}>{who}</span>
      </TableCell>
      <TableCell className="whitespace-normal">
        <p>{actionName(entry.action)}</p>
        <p className="text-xs break-words text-muted-foreground">{entry.detail}</p>
      </TableCell>
      <TableCell>{where}</TableCell>
    </TableRow>
  )
}
