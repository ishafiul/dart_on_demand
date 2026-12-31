import { Link, createFileRoute } from "@tanstack/react-router"
import { getListCronJobsQueryOptions, useListCronJobsSuspense } from "@workspace/api/endpoints/cron"
import { getKvOverviewQueryOptions, useKvOverviewSuspense } from "@workspace/api/endpoints/kv"
import {
  getQueuesOverviewQueryOptions,
  useQueuesOverviewSuspense,
} from "@workspace/api/endpoints/queues"
import { Badge } from "@workspace/ui/components/badge"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"
import { Panel, PanelStat, PanelStats, PanelValue } from "@workspace/ui/components/panel"
import { Progress } from "@workspace/ui/components/progress"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@workspace/ui/components/table"

import { LimitAlert, NO_MESSAGES, NO_WRITES } from "@/components/console/limit-alert"
import {
  CronJobLink,
  LastRun,
  NextRun,
  NotDeclared,
  QueueLink,
  StoreLink,
  queueTitle,
} from "@/components/console/resource-cells"
import { routeStates } from "@/components/console/route-states"
import { docsUrl } from "@/lib/docs"
import { bytes, count, counted, fromNow } from "@/lib/format"

export const Route = createFileRoute("/console/apps/$name/resources")({
  head: ({ params }) => ({ meta: [{ title: `Resources · ${params.name} · Dart on Demand` }] }),
  loader: ({ context, params }) => {
    void context.queryClient.prefetchQuery(getKvOverviewQueryOptions(params.name))
    void context.queryClient.prefetchQuery(getQueuesOverviewQueryOptions(params.name))
    void context.queryClient.prefetchQuery(getListCronJobsQueryOptions(params.name))
  },
  ...routeStates,
  component: Resources,
})

const REFRESH = { query: { refetchInterval: 10_000 } }

type Row = {
  type: string
  name: string
  title: React.ReactNode
  declared: boolean
  now: React.ReactNode
}

/** What the app uses, and its month against the limits. */
function Resources() {
  const { name } = Route.useParams()
  const kv = useKvOverviewSuspense(name, REFRESH).data
  const queues = useQueuesOverviewSuspense(name, REFRESH).data
  const cron = useListCronJobsSuspense(name, REFRESH).data

  const rows: Array<Row> = [
    ...kv.stores.map((s) => ({
      type: "KV",
      name: s.binding,
      title: <StoreLink app={name} store={s.binding} />,
      declared: s.declared,
      now: `${counted(s.keys, "key")} · ${bytes(s.bytes)} · ${counted(s.writes, "write")} this month`,
    })),
    ...kv.objects.map((n) => ({
      type: "Durable objects",
      name: n.binding,
      title: <ListLink to="/console/objects">{n.binding}</ListLink>,
      declared: n.declared,
      now: [
        counted(n.objects, "object"),
        counted(n.websockets, "WebSocket"),
        n.next_alarm != null ? `next alarm ${fromNow(n.next_alarm)}` : "no alarms",
      ].join(" · "),
    })),
    ...queues.queues.map((q) => ({
      type: "Queue",
      name: queueTitle(q),
      title: <QueueLink app={name} queue={q} />,
      declared: q.declared,
      now: (
        <span className="flex flex-wrap items-center gap-2">
          {count(q.due)} due · {count(q.later)} later · {count(q.sent)} sent this month
          {q.dead_letters > 0 && (
            <Badge variant="destructive">
              {counted(q.dead_letters, "dead letter")}
            </Badge>
          )}
        </span>
      ),
    })),
    ...cron.map((j) => ({
      type: "Cron job",
      name: j.name,
      title: <CronJobLink app={name} job={j} />,
      declared: true,
      now: (
        <div className="flex flex-col gap-1">
          <span>
            <code className="font-mono">{j.schedule}</code> ·{" "}
            {j.next_run == null ? "paused" : <>next <NextRun job={j} /></>}
          </span>
          <LastRun job={j} />
        </div>
      ),
    })),
  ]
  const own = kv.live.websockets

  return (
    <div className="flex flex-col gap-6">
      <LimitAlert
        what="writes"
        used={kv.writes}
        limit={kv.write_limit}
        resetsOn={kv.resets_on}
        then={NO_WRITES}
      />
      <LimitAlert
        what="messages"
        used={queues.sent}
        limit={queues.limit}
        resetsOn={queues.resets_on}
        then={NO_MESSAGES}
      />
      <div className="flex flex-col gap-4">
        <Panel>
          <PanelStats>
            <Usage label="Writes this month" used={kv.writes} limit={kv.write_limit} />
            <Usage label="Messages this month" used={queues.sent} limit={queues.limit} />
            <PanelStat label="Counts start again">
              <PanelValue>{kv.resets_on}</PanelValue>
            </PanelStat>
            <PanelStat label="Own WebSockets, open now">
              <PanelValue tone={own > 0 ? "warning" : "default"}>{count(own)}</PanelValue>
            </PanelStat>
          </PanelStats>
        </Panel>
        <p className="text-sm text-muted-foreground">
          Writes are to KV stores and durable objects, messages are those sent to queues. WebSockets
          the app serves itself keep it awake; the node holds those of durable objects.{" "}
          <a href={docsUrl("kvLimit")} target="_blank" rel="noreferrer" className="underline underline-offset-4">
            About the limits
          </a>
        </p>
      </div>
      <Card>
        <CardHeader>
          <CardTitle>What this app uses</CardTitle>
          <CardDescription>
            Declared in its settings (<code className="font-mono">app.toml</code>). To add one,
            declare it and deploy.
          </CardDescription>
        </CardHeader>
        <CardContent>
          {rows.length === 0 ? (
            <p className="text-sm text-muted-foreground">
              Nothing yet. It can have{" "}
              <DocsLink topic="kv">key-value stores</DocsLink>,{" "}
              <DocsLink topic="objects">durable objects</DocsLink>,{" "}
              <DocsLink topic="queues">queues</DocsLink> and{" "}
              <DocsLink topic="cron">cron jobs</DocsLink>.
            </p>
          ) : (
            <Table aria-label="What this app uses">
              <TableHeader>
                <TableRow>
                  <TableHead>Name</TableHead>
                  <TableHead>Type</TableHead>
                  <TableHead>Now</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {rows.map((r) => (
                  <TableRow key={`${r.type}/${r.name}`}>
                    <TableCell>
                      <span className="flex items-center gap-2">
                        {r.title}
                        {!r.declared && <NotDeclared />}
                      </span>
                    </TableCell>
                    <TableCell>
                      <span className="text-muted-foreground">{r.type}</span>
                    </TableCell>
                    <TableCell>{r.now}</TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
        </CardContent>
      </Card>
    </div>
  )
}

function Usage({ label, used, limit }: { label: string; used: number; limit?: number | null }) {
  const share = limit ? used / limit : 0
  return (
    <PanelStat label={limit != null ? `${label}, of ${count(limit)}` : label}>
      <PanelValue tone={share >= 0.8 ? "warning" : "default"}>{count(used)}</PanelValue>
      {limit != null && <Progress value={Math.min(share, 1) * 100} aria-label={label} />}
    </PanelStat>
  )
}

function ListLink({
  to,
  children,
}: {
  to: "/console/objects"
  children: string
}) {
  return (
    <Link to={to} className="font-mono font-medium underline-offset-4 hover:underline">
      {children}
    </Link>
  )
}

function DocsLink({
  topic,
  children,
}: {
  topic: Parameters<typeof docsUrl>[0]
  children: string
}) {
  return (
    <a href={docsUrl(topic)} target="_blank" rel="noreferrer" className="underline underline-offset-4">
      {children}
    </a>
  )
}
