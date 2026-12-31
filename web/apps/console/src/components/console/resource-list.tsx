import { useState } from "react"
import { useQueries } from "@tanstack/react-query"
import type { UseQueryOptions } from "@tanstack/react-query"
import { Link } from "@tanstack/react-router"
import { useListAppsSuspense } from "@workspace/api/endpoints/apps"
import type { ErrorType } from "@workspace/api/fetcher"
import type { ErrorBody } from "@workspace/api/model"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"
import { Input } from "@workspace/ui/components/input"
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
import { PageHeader } from "@/components/page-header"
import { docsUrl } from "@/lib/docs"
import { useTeam } from "@/lib/team"

/** One resource of an app, as a row. */
export type ResourceRow = {
  name: string
  /** Its name, as a link if it has a page. */
  title: React.ReactNode
  /** Something is wrong: listed first. */
  urgent?: boolean
  /** Under the page's own columns. */
  cells: Array<React.ReactNode>
}

/**
 * A page with every resource of one kind, over all the apps you can see.
 * Only apps whose live version declares that kind are asked for theirs.
 */
export function ResourceList<T>({
  title,
  description,
  kind,
  options,
  columns,
  rows,
  empty,
}: {
  title: string
  description: string
  kind: "kv" | "durable_objects" | "queues" | "cron"
  /** The query for one app's resources. */
  options: (app: string) => UseQueryOptions<T, ErrorType<ErrorBody>>
  /** After the name and the app. */
  columns: Array<string>
  rows: (data: T, app: string) => Array<ResourceRow>
  /** Shown when no app has any. */
  empty: { title: string; text: string; settings: string; docs: Parameters<typeof docsUrl>[0] }
}) {
  const [filter, setFilter] = useState("")
  const all = useListAppsSuspense({ query: { refetchInterval: 30_000 } }).data
  const { team, mixed } = useTeam()
  const mine = team ? all.filter((a) => a.team === team) : all
  const apps = mine.filter((a) => (a.live?.settings[kind].length ?? 0) > 0)
  const results = useQueries({
    queries: apps.map((a) => ({ ...options(a.name), refetchInterval: 10_000 })),
  })

  const wanted = filter.trim().toLowerCase()
  const listed = apps
    .flatMap((app, i) => {
      const data = results[i].data
      return data === undefined ? [] : rows(data, app.name).map((row) => ({ app, row }))
    })
    .filter(({ app, row }) => `${app.label} ${app.name} ${row.name} ${mixed ? app.team : ""}`.toLowerCase().includes(wanted))
    .sort((a, b) => Number(b.row.urgent ?? false) - Number(a.row.urgent ?? false))
  const pending = results.some((r) => r.isPending)

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={title} description={description} />
      {apps.length === 0 ? (
        <Card>
          <CardHeader>
            <CardTitle>{team ? `${empty.title} in ${team}` : empty.title}</CardTitle>
            <CardDescription>{empty.text}</CardDescription>
          </CardHeader>
          <CardContent>
            <div className="flex flex-col gap-3">
              <Terminal size="auto">
                <pre>{empty.settings}</pre>
              </Terminal>
              <a href={docsUrl(empty.docs)} target="_blank" rel="noreferrer" className="text-sm underline underline-offset-4">
                How to use it
              </a>
            </div>
          </CardContent>
        </Card>
      ) : (
        <Card>
          <CardContent>
            <div className="flex flex-col gap-4">
              <div className="flex max-w-sm items-center gap-2">
                <Search className="size-4 shrink-0 text-muted-foreground" />
                <Input
                  type="search"
                  aria-label="Filter by name or app"
                  placeholder="Filter by name or app…"
                  value={filter}
                  onChange={(e) => setFilter(e.target.value)}
                />
              </div>
              {listed.length > 0 && (
                <Table aria-label={title}>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Name</TableHead>
                      <TableHead>App</TableHead>
                      {columns.map((c) => (
                        <TableHead key={c}>{c}</TableHead>
                      ))}
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {listed.map(({ app, row }) => (
                      <TableRow key={`${app.name}/${row.name}`}>
                        <TableCell>{row.title}</TableCell>
                        <TableCell>
                          <Link
                            to="/console/apps/$name"
                            params={{ name: app.name }}
                            className="underline-offset-4 hover:underline"
                          >
                            {app.label || app.name}
                          </Link>
                          {mixed && (
                            <span className="text-muted-foreground"> · {app.team}</span>
                          )}
                        </TableCell>
                        {row.cells.map((cell, i) => (
                          <TableCell key={columns[i]}>{cell}</TableCell>
                        ))}
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              )}
              {pending && <Skeleton className="h-10 w-full" />}
              {!pending && listed.length === 0 && results.every((r) => !r.isLoadingError) && (
                <p className="text-sm text-muted-foreground">
                  {wanted ? `Nothing matches "${filter.trim()}".` : "Nothing here."}
                </p>
              )}
              {apps.map((a, i) => {
                const error = results[i].isLoadingError ? results[i].error : null
                return (
                  error && (
                    <div key={a.name} className="flex flex-col gap-2">
                      <p className="text-sm">{a.label || a.name} couldn't be read:</p>
                      <ApiErrorAlert error={error} />
                    </div>
                  )
                )
              })}
            </div>
          </CardContent>
        </Card>
      )}
    </div>
  )
}
