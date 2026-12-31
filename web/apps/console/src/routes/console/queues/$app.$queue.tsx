import { useId, useState } from "react"
import { keepPreviousData } from "@tanstack/react-query"
import { Link, createFileRoute } from "@tanstack/react-router"
import {
  getQueuesOverviewQueryOptions,
  useQueueMessages,
  useQueuesOverviewSuspense,
} from "@workspace/api/endpoints/queues"
import type { AppQueue, QueueMessage } from "@workspace/api/model"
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
import { LimitAlert, NO_MESSAGES } from "@/components/console/limit-alert"
import {
  DeleteMessages,
  PauseQueue,
  RetryMessages,
  SendMessage,
} from "@/components/console/queue-changes"
import { queueTitle } from "@/components/console/resource-cells"
import { ResourceHeader } from "@/components/console/resource-header"
import { routeStates } from "@/components/console/route-states"
import { docsUrl } from "@/lib/docs"
import { bytes, count, fromNow, pretty } from "@/lib/format"

export const Route = createFileRoute("/console/queues/$app/$queue")({
  head: ({ params }) => ({ meta: [{ title: `${params.queue} · Dart on Demand` }] }),
  loader: ({ context, params }) => {
    void context.queryClient.prefetchQuery(getQueuesOverviewQueryOptions(params.app))
  },
  ...routeStates,
  component: Queue,
})

const REFRESH = 10_000

function Queue() {
  const { app, queue: wanted } = Route.useParams()
  const data = useQueuesOverviewSuspense(app, { query: { refetchInterval: REFRESH } }).data
  const queue = data.queues.find((q) => q.name === wanted || q.id === wanted)
  if (!queue) {
    return <p className="text-muted-foreground">The app has no queue {wanted}, or it is empty.</p>
  }
  return (
    <div className="flex flex-col gap-6">
      <ResourceHeader
        list={{ to: "/console/queues", label: "Queues" }}
        app={app}
        name={queueTitle(queue)}
        declared={queue.declared}
        paused={queue.paused}
      />
      <LimitAlert
        what="messages"
        used={data.sent}
        limit={data.limit}
        resetsOn={data.resets_on}
        then={NO_MESSAGES}
      />
      <div className="flex flex-col gap-4">
        <Panel>
          <PanelStats>
            <PanelStat label={queue.due_since != null ? `Due, first ${fromNow(queue.due_since)}` : "Due"}>
              <PanelValue>{count(queue.due)}</PanelValue>
            </PanelStat>
            <PanelStat label={queue.next_due != null ? `Later, first ${fromNow(queue.next_due)}` : "Later"}>
              <PanelValue>{count(queue.later)}</PanelValue>
            </PanelStat>
            <PanelStat label="Dead letters">
              <PanelValue tone={queue.dead_letters > 0 ? "warning" : "default"}>
                {count(queue.dead_letters)}
              </PanelValue>
            </PanelStat>
            <PanelStat label="Sent this month">
              <PanelValue>{count(queue.sent)}</PanelValue>
            </PanelStat>
          </PanelStats>
        </Panel>
        <p className="text-sm text-muted-foreground">
          Due messages include those the app is handling right now. <AfterLastTry app={app} queue={queue} />
          {queue.node != null && ` Served by ${queue.node}.`}{" "}
          <a href={docsUrl("queues")} target="_blank" rel="noreferrer" className="underline underline-offset-4">
            About queues
          </a>
        </p>
      </div>
      <Messages key={`${app}/${queue.id}`} app={app} queue={queue} />
    </div>
  )
}

/** What happens to a message that keeps failing. */
function AfterLastTry({ app, queue: q }: { app: string; queue: AppQueue }) {
  if (q.max_retries == null) return null
  const times = q.max_retries === 0 ? "once" : `${q.max_retries + 1} times`
  if (q.dead_letter == null) return <>One that fails {times} is dropped.</>
  return (
    <>
      One that fails {times} moves to{" "}
      <Link
        to="/console/queues/$app/$queue"
        params={{ app, queue: q.dead_letter }}
        className="font-mono underline underline-offset-4"
      >
        {q.dead_letter}
      </Link>
      .
    </>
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
        <CardTitle id={heading}>Waiting messages</CardTitle>
        <CardDescription>
          In the order they're due. A message handled in the last second or two may
          still show.
          {queue.paused && " The queue is paused: the app gets none of them until you resume it."}
          {!queue.declared &&
            " This queue isn't in the live version's settings: its messages wait until it is again, and are dropped after 14 days."}
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-4">
          <div className="flex flex-wrap items-center gap-2">
            {queue.declared && <SendMessage app={app} queue={queue} />}
            <PauseQueue app={app} queue={queue} />
            {queue.dead_letters > 0 && <RetryMessages app={app} queue={queue} />}
            {queue.due + queue.later > 0 && <DeleteMessages app={app} queue={queue} />}
          </div>
          {page.isPending ? (
            <Skeleton className="h-32 w-full" />
          ) : page.isLoadingError ? (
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
        <SheetContent>
          {open && (
            <Message app={app} message={open} queue={queue} onChanged={() => setOpen(undefined)} />
          )}
        </SheetContent>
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

function Message({
  app,
  message: m,
  queue,
  onChanged,
}: {
  app: string
  message: QueueMessage
  queue: AppQueue
  onChanged: () => void
}) {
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
          {bytes(m.size)} in {queueTitle(queue)}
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
        <div className="flex flex-wrap items-center gap-2">
          <RetryMessages app={app} queue={queue} id={m.id} onDone={onChanged} />
          <DeleteMessages app={app} queue={queue} id={m.id} onDone={onChanged} />
        </div>
      </div>
    </>
  )
}
