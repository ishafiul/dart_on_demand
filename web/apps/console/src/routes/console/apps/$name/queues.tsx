import { useId, useState } from "react"
import { keepPreviousData } from "@tanstack/react-query"
import { createFileRoute } from "@tanstack/react-router"
import {
  getQueuesOverviewQueryOptions,
  useQueueMessages,
  useQueuesOverviewSuspense,
} from "@workspace/api/endpoints/queues"
import type { AppQueue, QueueMessage, QueuesOverview } from "@workspace/api/model"
import { Alert, AlertDescription, AlertTitle } from "@workspace/ui/components/alert"
import { Badge } from "@workspace/ui/components/badge"
import { Button } from "@workspace/ui/components/button"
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
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@workspace/ui/components/sheet"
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
import { CircleAlert } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { docsUrl } from "@/lib/docs"
import { bytes, count, fromNow, pretty } from "@/lib/format"

export const Route = createFileRoute("/console/apps/$name/queues")({
  // Starts the request without waiting for it: the page shows its skeleton.
  loader: ({ context, params }) => {
    void context.queryClient.prefetchQuery(getQueuesOverviewQueryOptions(params.name))
  },
  pendingComponent: () => <Skeleton className="h-48 w-full" />,
  errorComponent: ({ error }) => <ApiErrorAlert error={error} />,
  component: Queues,
})

const REFRESH = 10_000

function Queues() {
  const { name } = Route.useParams()
  const { data } = useQueuesOverviewSuspense(name, { query: { refetchInterval: REFRESH } })
  const [picked, setPicked] = useState<string>()
  const queue = data.queues.find((q) => q.id === picked) ?? data.queues.at(0)

  if (!queue) return <NoQueues />
  return (
    <div className="flex flex-col gap-6">
      <Usage data={data} />
      <QueueList queues={data.queues} picked={queue.id} onPick={setPicked} />
      <Messages key={`${name}/${queue.id}`} app={name} queue={queue} />
    </div>
  )
}

/** What a queue is called; one no version declares has only its id. */
function title(q: AppQueue) {
  return q.name ?? q.id.slice(0, 12)
}

/** Messages this month against the limit, and what waits in all queues. */
function Usage({ data }: { data: QueuesOverview }) {
  const { limit, sent } = data
  const used = limit ? sent / limit : 0
  const total = (of: (q: AppQueue) => number) => data.queues.reduce((n, q) => n + of(q), 0)
  const dead = total((q) => q.dead_letters)
  return (
    <div className="flex flex-col gap-4">
      {limit != null && sent >= limit && (
        <Alert variant="destructive">
          <CircleAlert />
          <AlertTitle>No messages left this month</AlertTitle>
          <AlertDescription>
            The app sent its {count(limit)} messages for {data.month}. Until {data.resets_on},
            sending fails with status 429. Messages already sent are still handled.
          </AlertDescription>
        </Alert>
      )}
      <Panel>
        <PanelStats>
          <PanelStat label={limit != null ? `Sent this month, of ${count(limit)}` : "Sent this month"}>
            <PanelValue tone={used >= 0.8 ? "warning" : "default"}>{count(sent)}</PanelValue>
            {limit != null && (
              <Progress value={Math.min(used, 1) * 100} aria-label="Share of the month's messages sent" />
            )}
          </PanelStat>
          <PanelStat label="Count starts again">
            <PanelValue>{data.resets_on}</PanelValue>
          </PanelStat>
          <PanelStat label="Waiting">
            <PanelValue>{count(total((q) => q.due + q.later))}</PanelValue>
          </PanelStat>
          <PanelStat label="Of them, dead letters">
            <PanelValue tone={dead > 0 ? "warning" : "default"}>{count(dead)}</PanelValue>
          </PanelStat>
        </PanelStats>
      </Panel>
      <p className="text-sm text-muted-foreground">
        A message counts once, when it's sent. Retries and dead letters don't.{" "}
        <a href={docsUrl("queuesLimit")} className="underline underline-offset-4">
          About the limit
        </a>
      </p>
    </div>
  )
}

function QueueList({
  queues,
  picked,
  onPick,
}: {
  queues: Array<AppQueue>
  picked: string
  onPick: (id: string) => void
}) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Queues</CardTitle>
        <CardDescription>
          The app's <code className="font-mono">[[queue]]</code> settings. Pick one to see its
          messages. Due messages include those the app is handling right now.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <Table aria-label="Queues">
          <TableHeader>
            <TableRow>
              <TableHead>Queue</TableHead>
              <TableHead>Due</TableHead>
              <TableHead>Later</TableHead>
              <TableHead>Failed before</TableHead>
              <TableHead>Sent this month</TableHead>
              <TableHead>After the last try</TableHead>
              <TableHead>Served by</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {queues.map((q) => (
              <TableRow key={q.id}>
                <TableCell>
                  <div className="flex items-center gap-2">
                    <Button
                      variant={q.id === picked ? "secondary" : "ghost"}
                      size="sm"
                      aria-pressed={q.id === picked}
                      onClick={() => onPick(q.id)}
                    >
                      <span className="font-mono">{title(q)}</span>
                    </Button>
                    {!q.declared && <Badge variant="outline">not in settings</Badge>}
                    {q.dead_letters > 0 && (
                      <Badge variant="destructive">
                        {count(q.dead_letters)} dead {q.dead_letters === 1 ? "letter" : "letters"}
                      </Badge>
                    )}
                  </div>
                </TableCell>
                <TableCell>
                  <Waiting n={q.due} when={q.due_since} />
                </TableCell>
                <TableCell>
                  <Waiting n={q.later} when={q.next_due} />
                </TableCell>
                <TableCell>
                  <span className="tabular-nums">{count(q.retrying)}</span>
                </TableCell>
                <TableCell>
                  <span className="tabular-nums">{count(q.sent)}</span>
                </TableCell>
                <TableCell>
                  <span className="text-muted-foreground">{afterLastTry(q)}</span>
                </TableCell>
                <TableCell>
                  <span className="text-muted-foreground">
                    {q.node ? <code className="font-mono">{q.node}</code> : "no node"}
                  </span>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </CardContent>
    </Card>
  )
}

function afterLastTry(q: AppQueue) {
  if (!q.declared) return "-"
  return q.dead_letter ? `to ${q.dead_letter}` : "dropped"
}

/** How many wait, and since or until when the first of them. */
function Waiting({ n, when }: { n: number; when?: number | null }) {
  return (
    <span className="tabular-nums">
      {count(n)}
      {when != null && <span className="text-muted-foreground"> · {fromNow(when)}</span>}
    </span>
  )
}

const PAGE = 50

/** The messages waiting in a queue, a page at a time. */
function Messages({ app, queue }: { app: string; queue: AppQueue }) {
  const heading = useId()
  // Cursors of the pages before this one, to go back.
  const [cursors, setCursors] = useState<Array<string | undefined>>([undefined])
  const cursor = cursors[cursors.length - 1]
  const [open, setOpen] = useState<QueueMessage>()
  const page = useQueueMessages(
    app,
    queue.id,
    { cursor, limit: PAGE },
    { query: { refetchInterval: REFRESH, placeholderData: keepPreviousData } }
  )

  return (
    <Card>
      <CardHeader>
        <CardTitle id={heading}>
          Waiting in <span className="font-mono">{title(queue)}</span>
        </CardTitle>
        <CardDescription>
          Read-only, in the order they're due. A message handled in the last second or two may
          still show.
          {!queue.declared &&
            " This queue isn't in the live version's settings: its messages wait until it is again, and are dropped after 14 days."}
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-4">
          {page.isPending ? (
            <Skeleton className="h-32 w-full" />
          ) : page.isError ? (
            <ApiErrorAlert error={page.error} />
          ) : page.data.messages.length === 0 ? (
            <p className="text-sm text-muted-foreground">
              {cursor ? "No messages after these." : "No messages are waiting."}
            </p>
          ) : (
            <Table aria-labelledby={heading}>
              <TableHeader>
                <TableRow>
                  <TableHead>Message</TableHead>
                  <TableHead>Sent</TableHead>
                  <TableHead>Due</TableHead>
                  <TableHead>Failed</TableHead>
                  <TableHead>Dead letter</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {page.data.messages.map((m) => (
                  <TableRow key={m.id}>
                    <TableCell>
                      <Button
                        variant="link"
                        size="sm"
                        aria-label={`Open message ${m.id}`}
                        onClick={() => setOpen(m)}
                      >
                        <span className="max-w-md truncate font-mono">{m.body.slice(0, 200)}</span>
                      </Button>
                    </TableCell>
                    <TableCell>{fromNow(m.sent_at)}</TableCell>
                    <TableCell>{m.due_at <= Date.now() ? "now" : fromNow(m.due_at)}</TableCell>
                    <TableCell>
                      <span className="tabular-nums">{tries(m, queue)}</span>
                    </TableCell>
                    <TableCell>
                      {m.from ? (
                        <div className="flex max-w-xs items-center gap-2">
                          <Badge variant="outline">from {m.from.queue}</Badge>
                          <span className="truncate text-muted-foreground">{m.from.error}</span>
                        </div>
                      ) : (
                        <span className="text-muted-foreground">-</span>
                      )}
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
          {page.data && (cursors.length > 1 || page.data.cursor) && (
            <div className="flex gap-2">
              <Button
                variant="outline"
                size="sm"
                disabled={cursors.length === 1}
                onClick={() => setCursors((c) => c.slice(0, -1))}
              >
                Previous
              </Button>
              <Button
                variant="outline"
                size="sm"
                disabled={!page.data.cursor || page.isPlaceholderData}
                onClick={() => setCursors((c) => [...c, page.data.cursor ?? undefined])}
              >
                Next
              </Button>
            </div>
          )}
        </div>
      </CardContent>
      <Sheet open={open != null} onOpenChange={(o) => !o && setOpen(undefined)}>
        <SheetContent>{open && <Message message={open} queue={queue} />}</SheetContent>
      </Sheet>
    </Card>
  )
}

/** `no`, or `2 of 4 tries`. */
function tries(m: QueueMessage, q: AppQueue) {
  if (m.tries === 0) return "no"
  if (q.max_retries == null) return `${m.tries} times`
  return `${m.tries} of ${q.max_retries + 1} tries`
}

function Message({ message: m, queue }: { message: QueueMessage; queue: AppQueue }) {
  const facts: Array<[string, string]> = [
    ["Sent", new Date(m.sent_at).toLocaleString()],
    ["Due", new Date(m.due_at).toLocaleString()],
    ["Dropped if not handled by", new Date(m.expires_at).toLocaleString()],
    ["Failed", tries(m, queue)],
  ]
  if (m.from) facts.push(["Dead letter from", m.from.queue], ["Its id there", m.from.id])
  return (
    <>
      <SheetHeader>
        <SheetTitle>
          <span className="font-mono break-all">{m.id}</span>
        </SheetTitle>
        <SheetDescription>
          {bytes(m.size)} in {title(queue)}
        </SheetDescription>
      </SheetHeader>
      <div className="flex min-h-0 flex-1 flex-col gap-4 px-4 pb-4">
        <dl className="flex flex-col gap-2 text-sm">
          {facts.map(([label, value]) => (
            <div key={label} className="flex justify-between gap-4">
              <dt className="text-muted-foreground">{label}</dt>
              <dd className="text-right break-all">{value}</dd>
            </div>
          ))}
        </dl>
        {m.from && (
          <Alert variant="destructive">
            <CircleAlert />
            <AlertTitle>Its last try in {m.from.queue} failed</AlertTitle>
            <AlertDescription>
              <span className="break-all">{m.from.error}</span>
            </AlertDescription>
          </Alert>
        )}
        <Terminal size="auto" className="min-h-0 flex-1 overflow-auto">
          <pre className="break-all whitespace-pre-wrap">{pretty(m.body)}</pre>
        </Terminal>
        {m.truncated && (
          <p className="text-xs text-muted-foreground">Only the start of the message is shown.</p>
        )}
      </div>
    </>
  )
}

function NoQueues() {
  return (
    <Card>
      <CardHeader>
        <CardTitle>No queues yet</CardTitle>
        <CardDescription>
          Answer a request now and do the slow part later. Give the app a queue in its settings (
          <code className="font-mono">app.toml</code>), deploy, and use it with the{" "}
          <code className="font-mono">dod_platform</code> package.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-3">
          <Terminal size="auto">
            <pre>{`[[queue]]\nname = "emails"`}</pre>
          </Terminal>
          <a href={docsUrl("queues")} className="text-sm underline underline-offset-4">
            How to use it
          </a>
        </div>
      </CardContent>
    </Card>
  )
}
