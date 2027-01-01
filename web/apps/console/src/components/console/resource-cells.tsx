import { Link } from "@tanstack/react-router"
import type { AppCronJob, AppQueue } from "@workspace/api/model"
import { Badge } from "@workspace/ui/components/badge"

import { count, fromNow, timeIn } from "@/lib/format"

const link = "font-mono font-medium underline-offset-4 hover:underline"

/** What a queue is called; one no version declares has only its id. */
export function queueTitle(q: AppQueue) {
  return q.name ?? q.id.slice(0, 12)
}

export function StoreLink({ app, store }: { app: string; store: string }) {
  return (
    <Link to="/console/kv/$app/$store" params={{ app, store }} className={link}>
      {store}
    </Link>
  )
}

export function QueueLink({ app, queue }: { app: string; queue: AppQueue }) {
  return (
    <Link
      to="/console/queues/$app/$queue"
      params={{ app, queue: queue.name ?? queue.id }}
      className={link}
    >
      {queueTitle(queue)}
    </Link>
  )
}

export function NotDeclared() {
  return <Badge variant="outline">not in settings</Badge>
}

export function DeadLetters({ n }: { n: number }) {
  if (n === 0) return <span className="text-muted-foreground">0</span>
  return <Badge variant="destructive">{count(n)}</Badge>
}

/** How many messages wait, and since or until when the first of them. */
export function Waiting({ n, when }: { n: number; when?: number | null }) {
  return (
    <span className="tabular-nums">
      {count(n)}
      {when != null && <span className="text-muted-foreground"> · {fromNow(when)}</span>}
    </span>
  )
}

export function CronJobLink({ app, job }: { app: string; job: AppCronJob }) {
  return (
    <Link to="/console/cron/$app/$job" params={{ app, job: job.name }} className={link}>
      {job.name}
    </Link>
  )
}

/** When a job runs next; a time that has come is a run going on. */
export function NextRun({ job }: { job: AppCronJob }) {
  if (job.next_run == null) return <span className="text-muted-foreground">-</span>
  const when = job.next_run <= Date.now() ? "running or due" : fromNow(job.next_run)
  return (
    <span title={timeIn(job.next_run, job.timezone ?? "UTC")}>
      {when}
      {job.retry && (
        <span className="text-muted-foreground"> · retry after {job.retry.tries} failed</span>
      )}
    </span>
  )
}

/** How a job's last run went. */
export function LastRun({ job }: { job: AppCronJob }) {
  const last = job.last_run
  if (!last) return <span className="text-muted-foreground">no runs yet</span>
  return (
    <div className="flex max-w-md flex-col gap-1">
      <span
        className="flex items-center gap-2"
        title={new Date(last.started_at).toLocaleString()}
      >
        <Badge variant={last.error == null ? "secondary" : "destructive"}>
          {last.error == null ? "ok" : "failed"}
        </Badge>
        <span className="text-muted-foreground">
          {fromNow(last.started_at)} · took {(last.took_ms / 1000).toFixed(1)} s
        </span>
      </span>
      {last.error != null && (
        <span className="text-xs break-words whitespace-normal text-muted-foreground">
          {last.error}
        </span>
      )}
    </div>
  )
}
