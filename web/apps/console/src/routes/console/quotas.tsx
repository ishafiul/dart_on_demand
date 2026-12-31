import { createFileRoute } from "@tanstack/react-router"
import { useGetQuotas } from "@workspace/api/endpoints/quotas"
import { useMe } from "@workspace/api/endpoints/users"
import type { QuotasDto } from "@workspace/api/model"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import {
  Card,
  CardAction,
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
import { EditQuota, atLimit, kinds, used } from "@/components/console/quotas"
import { PageHeader } from "@/components/page-header"
import { docsUrl } from "@/lib/docs"

export const Route = createFileRoute("/console/quotas")({
  head: () => ({ meta: [{ title: "Quotas · Dart on Demand" }] }),
  component: Quotas,
})

function Quotas() {
  const me = useMe()
  const admin = me.data?.admin === true
  const quotas = useGetQuotas({ query: { enabled: admin } })

  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        title="Quotas"
        description="How much each team may use, all its apps together, so one can't fill the server."
      />
      {me.data && !admin ? (
        <Alert>
          <AlertDescription>
            Only admins manage quotas. Your teams' are on the Teams page.
          </AlertDescription>
        </Alert>
      ) : quotas.isPending ? (
        <Skeleton className="h-48 w-full" />
      ) : quotas.isLoadingError ? (
        <ApiErrorAlert error={quotas.error} />
      ) : (
        <>
          <DefaultQuota q={quotas.data} />
          <TeamQuotas q={quotas.data} />
        </>
      )}
    </div>
  )
}

function DefaultQuota({ q }: { q: QuotasDto }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Default</CardTitle>
        <CardDescription>
          For each team that has none of its own, personal teams too.
        </CardDescription>
        <CardAction>
          <EditQuota own={q.default} />
        </CardAction>
      </CardHeader>
      <CardContent>
        <dl className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-5">
          {kinds.map((kind) => {
            const max = q.default[kind.key]
            return (
              <div key={kind.key}>
                <dt className="text-sm text-muted-foreground">{kind.label}</dt>
                <dd className="text-sm tabular-nums">
                  {max == null || max < 0
                    ? "No limit"
                    : `${kind.limit(max)}${kind.key === "kv_writes" ? " a month" : ""}`}
                </dd>
              </div>
            )
          })}
        </dl>
      </CardContent>
    </Card>
  )
}

function TeamQuotas({ q }: { q: QuotasDto }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Teams</CardTitle>
        <CardDescription>
          What each uses now, and its limit if it has one.{" "}
          <a
            href={docsUrl("quotas")}
            target="_blank"
            rel="noreferrer"
            className="underline underline-offset-4"
          >
            What counts
          </a>
        </CardDescription>
      </CardHeader>
      <CardContent>
        <Table aria-label="What each team uses">
          <TableHeader>
            <TableRow>
              <TableHead>Team</TableHead>
              {kinds.map((kind) => (
                <TableHead key={kind.key}>{kind.label}</TableHead>
              ))}
              <TableHead>
                <span className="sr-only">Actions</span>
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {q.teams.map((t) => (
              <TableRow key={t.team}>
                <TableHead scope="row">{t.team}</TableHead>
                {kinds.map((kind) => (
                  <TableCell key={kind.key}>
                    <span
                      className={
                        atLimit(kind, t)
                          ? "font-medium text-destructive tabular-nums"
                          : "tabular-nums"
                      }
                    >
                      {used(kind, t)}
                      {atLimit(kind, t) && (
                        <span className="sr-only"> (at the limit)</span>
                      )}
                    </span>
                  </TableCell>
                ))}
                <TableCell>
                  <EditQuota team={t.team} own={t.own} base={q.default} />
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </CardContent>
    </Card>
  )
}
