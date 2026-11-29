import { Link, createFileRoute } from "@tanstack/react-router"
import { useListApps } from "@workspace/api/endpoints/apps"
import { Badge } from "@workspace/ui/components/badge"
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

import { ApiErrorAlert } from "@/components/api-error"
import { ago, megabytes } from "@/lib/format"

export const Route = createFileRoute("/console/")({ component: Apps })

function Apps() {
  const apps = useListApps()

  return (
    <div className="flex flex-col gap-6">
      <div>
        <h1 className="font-heading text-2xl font-semibold">Apps</h1>
        <p className="text-muted-foreground">
          Your teams' apps and what's live.
        </p>
      </div>
      {apps.isPending ? (
        <div className="flex flex-col gap-2">
          <Skeleton className="h-10 w-full" />
          <Skeleton className="h-10 w-full" />
        </div>
      ) : apps.isError ? (
        <ApiErrorAlert error={apps.error} />
      ) : apps.data.length === 0 ? (
        <Card>
          <CardHeader>
            <CardTitle>No apps yet</CardTitle>
            <CardDescription>
              Deploy one from a Dart project folder:{" "}
              <code className="font-mono">dod deploy</code>
            </CardDescription>
          </CardHeader>
        </Card>
      ) : (
        <Card>
          <CardContent>
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>App</TableHead>
                  <TableHead>Team</TableHead>
                  <TableHead>Version</TableHead>
                  <TableHead>Size</TableHead>
                  <TableHead>Deployed</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {apps.data.map((a) => (
                  <TableRow key={a.name}>
                    <TableCell>
                      <Link
                        to="/console/apps/$name"
                        params={{ name: a.name }}
                        className="font-medium"
                      >
                        {a.name}
                      </Link>
                    </TableCell>
                    <TableCell>{a.team}</TableCell>
                    <TableCell>
                      {a.live ? (
                        <code className="font-mono">{a.live.version}</code>
                      ) : (
                        <Badge variant="outline">offline</Badge>
                      )}
                    </TableCell>
                    <TableCell>
                      {a.live ? megabytes(a.live.size) : "-"}
                    </TableCell>
                    <TableCell>
                      {a.live ? ago(a.live.deployed_at) : "-"}
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </CardContent>
        </Card>
      )}
    </div>
  )
}
