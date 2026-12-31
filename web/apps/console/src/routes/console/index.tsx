import { Link, createFileRoute } from "@tanstack/react-router"
import { useListApps } from "@workspace/api/endpoints/apps"
import { Alert, AlertDescription, AlertTitle } from "@workspace/ui/components/alert"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"
import { Skeleton } from "@workspace/ui/components/skeleton"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@workspace/ui/components/table"
import { Terminal, TerminalLine } from "@workspace/ui/components/terminal"
import { CircleCheck } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { AppState } from "@/components/console/app-state"
import { ago, counted, cpu, megabytes } from "@/lib/format"
import { useTeam } from "@/lib/team"

export const Route = createFileRoute("/console/")({
  validateSearch: (s: Record<string, unknown>): { welcome?: boolean } =>
    s.welcome === true || s.welcome === "true" ? { welcome: true } : {},
  component: Apps,
})

function Apps() {
  const { welcome } = Route.useSearch()
  // Live state changes by the second; nodes report every 2 s.
  const apps = useListApps({ query: { refetchInterval: 3000 } })
  const { team, mixed } = useTeam()
  const mine = (apps.data ?? []).filter((a) => !team || a.team === team)
  // Previews are listed with their app. The last deployed app is first, and
  // apps with nothing live are last; ties stay in the API's order, by name.
  const deployedAt = (a: (typeof mine)[number]) => (a.live ? Date.parse(a.live.deployed_at) : 0)
  const shown = mine.filter((a) => !a.preview).sort((a, b) => deployedAt(b) - deployedAt(a))

  return (
    <div className="flex flex-col gap-6">
      {welcome && (
        <Alert>
          <CircleCheck />
          <AlertTitle>Your password is set</AlertTitle>
          <AlertDescription>
            Install the CLI and sign in to deploy your first app.
          </AlertDescription>
        </Alert>
      )}
      <div>
        <h1 className="font-heading text-2xl font-semibold">Apps</h1>
        <p className="text-muted-foreground">{team ? `The apps of ${team}` : "Your teams' apps"} and what's live, last deployed first.</p>
      </div>
      {apps.isPending ? (
        <div className="flex flex-col gap-2">
          <Skeleton className="h-12 w-full" />
          <Skeleton className="h-12 w-full" />
          <Skeleton className="h-12 w-full" />
        </div>
      ) : apps.isError ? (
        <ApiErrorAlert error={apps.error} />
      ) : shown.length === 0 ? (
        <Card>
          <CardHeader>
            <CardTitle>{team ? `No apps in ${team} yet` : "No apps yet"}</CardTitle>
            <CardDescription>
              Deploy your first Dart server from its project folder. It shows
              up here as soon as it's live.
            </CardDescription>
          </CardHeader>
          <CardContent>
            <Terminal size="auto">
              <TerminalLine tone="muted">$ dod login</TerminalLine>
              <TerminalLine tone="muted">
                $ cd my_server && dod deploy{team ? ` --team ${team}` : ""}
              </TerminalLine>
            </Terminal>
          </CardContent>
        </Card>
      ) : (
        <>
          <Card>
            <CardContent>
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>App</TableHead>
                    {mixed && <TableHead>Team</TableHead>}
                    <TableHead>Status</TableHead>
                    <TableHead>CPU</TableHead>
                    <TableHead>Memory</TableHead>
                    <TableHead>Live version</TableHead>
                    <TableHead>Deployed</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {shown.map((a) => (
                    <TableRow key={a.name}>
                      <TableCell>
                        <Link
                          to="/console/apps/$name"
                          params={{ name: a.name }}
                          className="font-medium"
                        >
                          {a.label || a.name}
                        </Link>
                        {a.url && (
                          <p className="text-xs text-muted-foreground">{a.url}</p>
                        )}
                      </TableCell>
                      {mixed && <TableCell>{a.team}</TableCell>}
                      <TableCell>
                        <AppState live={Boolean(a.live)} runtime={a.runtime} size="sm" />
                      </TableCell>
                      <TableCell>
                        {a.runtime?.cpu_percent != null ? cpu(a.runtime.cpu_percent) : "-"}
                      </TableCell>
                      <TableCell>
                        {a.runtime?.mem_bytes != null ? megabytes(a.runtime.mem_bytes) : "-"}
                      </TableCell>
                      <TableCell>
                        <code className="font-mono">{a.live?.version ?? "-"}</code>
                      </TableCell>
                      <TableCell>{a.live ? ago(a.live.deployed_at) : "-"}</TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </CardContent>
          </Card>
          <p className="text-xs text-muted-foreground">
            {shown.length} app{shown.length === 1 ? "" : "s"} ·{" "}
            {shown.filter((a) => a.runtime?.state === "serving" || a.runtime?.state === "idle").length}{" "}
            running now
            {mine.length > shown.length && ` · ${counted(mine.length - shown.length, "preview")}`}
          </p>
        </>
      )}
    </div>
  )
}
