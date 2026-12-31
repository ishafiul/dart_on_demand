import { useQueryClient } from "@tanstack/react-query"
import { createFileRoute } from "@tanstack/react-router"
import {
  getGetBackupsQueryKey,
  useBackUp,
  useGetBackups,
} from "@workspace/api/endpoints/backups"
import { useMe } from "@workspace/api/endpoints/users"
import type { BackupsDto } from "@workspace/api/model"
import {
  Alert,
  AlertDescription,
  AlertTitle,
} from "@workspace/ui/components/alert"
import { Badge } from "@workspace/ui/components/badge"
import { Button } from "@workspace/ui/components/button"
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
import { CircleAlert } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { BackupAlert } from "@/components/console/backup-alert"
import { CopyField } from "@/components/copy-field"
import { PageHeader } from "@/components/page-header"
import { docsUrl } from "@/lib/docs"
import { ago } from "@/lib/format"

export const Route = createFileRoute("/console/backups")({
  head: () => ({ meta: [{ title: "Backups · Dart on Demand" }] }),
  component: Backups,
})

function Backups() {
  const me = useMe()
  const admin = me.data?.admin === true
  const backups = useGetBackups({ query: { enabled: admin } })

  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        title="Backups"
        description="Accounts, teams, domains, app secrets and the key that opens them. Apps and their data are in the bucket and aren't part of it."
      />
      {me.data && !admin ? (
        <Alert>
          <AlertDescription>Only admins manage backups.</AlertDescription>
        </Alert>
      ) : backups.isPending ? (
        <Skeleton className="h-48 w-full" />
      ) : backups.isLoadingError ? (
        <ApiErrorAlert error={backups.error} />
      ) : (
        <>
          <BackupAlert here />
          <Made b={backups.data} />
          <RecoveryKey b={backups.data} />
        </>
      )}
    </div>
  )
}

function Made({ b }: { b: BackupsDto }) {
  const backUp = useBackUp()
  const queryClient = useQueryClient()
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          {b.last_at ? `Last backup ${ago(b.last_at)}` : "No backup yet"}
        </CardTitle>
        <CardDescription>
          {b.daily
            ? "One is made every day"
            : "Daily backups are off (API_BACKUP=off)"}
          , in <code className="font-mono break-all">{b.place}</code>.
          {b.latest_at &&
            ` What changed since is in a copy from ${ago(b.latest_at)}, for a server that takes over.`}
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-6">
          {b.same_machine && (
            <Alert>
              <CircleAlert />
              <AlertTitle>These backups are on the server itself</AlertTitle>
              <AlertDescription>
                They are lost if the server is. Send them to an S3 bucket with
                API_BACKUP_BUCKET, or copy one to your computer now and then.
              </AlertDescription>
            </Alert>
          )}
          {b.last_error && !backUp.isError && (
            <Alert variant="destructive">
              <CircleAlert />
              <AlertTitle>The latest try failed</AlertTitle>
              <AlertDescription>{b.last_error}</AlertDescription>
            </Alert>
          )}
          {backUp.isError && <ApiErrorAlert error={backUp.error} />}
          <div>
            <Button
              disabled={backUp.isPending}
              onClick={() =>
                backUp.mutate(undefined, {
                  onSettled: () =>
                    void queryClient.invalidateQueries({
                      queryKey: getGetBackupsQueryKey(),
                    }),
                })
              }
            >
              {backUp.isPending ? "Backing up…" : "Back up now"}
            </Button>
          </div>
          {b.backups.length > 0 && (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Made</TableHead>
                  <TableHead>Name</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {b.backups.map((one) => (
                  <TableRow key={one.name}>
                    <TableCell>
                      <time dateTime={one.made_at}>{ago(one.made_at)}</time>
                    </TableCell>
                    <TableCell>
                      <div className="flex items-center gap-2">
                        <code className="font-mono">{one.name}</code>
                        {!one.current_key && (
                          <Badge variant="outline">Another key</Badge>
                        )}
                      </div>
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
        </div>
      </CardContent>
    </Card>
  )
}

function RecoveryKey({ b }: { b: BackupsDto }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Recovery key</CardTitle>
        <CardDescription>
          {b.key_saved
            ? "Someone printed it on the server. Make sure it is kept somewhere else, like a password manager."
            : "Print it on the server, and keep it somewhere else, like a password manager."}{" "}
          It is never shown here.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-4">
          <CopyField
            label="command that prints the recovery key"
            value="sudo dod-server backup key"
          />
          <p className="text-sm text-muted-foreground">
            To put a backup back, here or on a new server, see{" "}
            <a
              href={docsUrl("backups")}
              target="_blank"
              rel="noreferrer"
              className="underline underline-offset-4"
            >
              Restore
            </a>
            .
          </p>
        </div>
      </CardContent>
    </Card>
  )
}
