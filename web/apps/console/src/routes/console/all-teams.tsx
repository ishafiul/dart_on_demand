import { Link, createFileRoute } from "@tanstack/react-router"
import { useListAllTeams } from "@workspace/api/endpoints/teams"
import { useMe } from "@workspace/api/endpoints/users"
import type { TeamOverview } from "@workspace/api/model"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import { Badge } from "@workspace/ui/components/badge"
import { Button } from "@workspace/ui/components/button"
import { Card, CardContent } from "@workspace/ui/components/card"
import { Skeleton } from "@workspace/ui/components/skeleton"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@workspace/ui/components/table"
import { ArrowLeft } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { TeamCard } from "@/components/console/team-card"
import { PageHeader } from "@/components/page-header"
import { ago } from "@/lib/format"

export const Route = createFileRoute("/console/all-teams")({
  // ?team=acme: that one, to manage.
  validateSearch: (s: Record<string, unknown>): { team?: string } =>
    typeof s.team === "string" ? { team: s.team } : {},
  head: () => ({ meta: [{ title: "All teams · Dart on Demand" }] }),
  component: AllTeams,
})

function AllTeams() {
  const { team } = Route.useSearch()
  const me = useMe()
  const admin = me.data?.admin === true
  const teams = useListAllTeams({ query: { enabled: admin } })
  const one = teams.data?.find((t) => t.name === team)

  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        title="All teams"
        description="Every team on this server and its apps, also those you aren't in."
      />
      {me.data && !admin ? (
        <Alert>
          <AlertDescription>
            Only admins see every team. Yours are on the Teams page.
          </AlertDescription>
        </Alert>
      ) : teams.isPending ? (
        <Skeleton className="h-48 w-full" />
      ) : teams.isLoadingError ? (
        <ApiErrorAlert error={teams.error} />
      ) : one ? (
        <>
          <div>
            <Button asChild variant="ghost" size="sm">
              <Link to="/console/all-teams">
                <ArrowLeft />
                All teams
              </Link>
            </Button>
          </div>
          <TeamCard team={{ name: one.name, role: "owner" }} />
        </>
      ) : (
        <Card>
          <CardContent>
            <TeamTable teams={teams.data} />
          </CardContent>
        </Card>
      )}
    </div>
  )
}

function TeamTable({ teams }: { teams: Array<TeamOverview> }) {
  return (
    <Table aria-label="Every team">
      <TableHeader>
        <TableRow>
          <TableHead>Team</TableHead>
          <TableHead>Owners</TableHead>
          <TableHead>People</TableHead>
          <TableHead>Apps</TableHead>
          <TableHead>Created</TableHead>
          <TableHead>
            <span className="sr-only">Actions</span>
          </TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {teams.map((t) => (
          <TableRow key={t.name}>
            <TableHead scope="row">{t.name}</TableHead>
            <TableCell>{t.owners.join(", ") || "Nobody"}</TableCell>
            <TableCell>
              <span className="tabular-nums">{t.members}</span>
            </TableCell>
            <TableCell>
              {t.apps.length === 0 ? (
                <span className="text-muted-foreground">None</span>
              ) : (
                <ul className="flex flex-col gap-1">
                  {t.apps.map((a) => (
                    <li key={a.name}>
                      <Link
                        to="/console/apps/$name"
                        params={{ name: a.name }}
                        className="underline underline-offset-4"
                      >
                        {a.label}
                      </Link>{" "}
                      {!a.live_since && <Badge variant="outline">Offline</Badge>}
                    </li>
                  ))}
                </ul>
              )}
            </TableCell>
            <TableCell>
              <span className="text-muted-foreground">{ago(t.created_at)}</span>
            </TableCell>
            <TableCell className="text-right">
              <Button asChild variant="ghost" size="sm">
                <Link to="/console/all-teams" search={{ team: t.name }} aria-label={`Manage ${t.name}`}>
                  Manage
                </Link>
              </Button>
            </TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  )
}
