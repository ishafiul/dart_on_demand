import { useQueryClient } from "@tanstack/react-query"
import { useChangeCronJob, useRunCronJob } from "@workspace/api/endpoints/cron"
import type { AppCronJob } from "@workspace/api/model"
import { Button } from "@workspace/ui/components/button"
import { Pause, Play } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"

interface Of {
  app: string
  job: AppCronJob
}

/** Starts the job, paused or not. */
export function RunJob({ app, job }: Of) {
  const run = useRunCronJob()
  const queryClient = useQueryClient()
  return (
    <>
      <Button
        size="sm"
        disabled={run.isPending}
        onClick={() =>
          run.mutate(
            { name: app, job: job.name },
            { onSuccess: () => queryClient.invalidateQueries() }
          )
        }
      >
        <Play /> {run.isPending ? "Starting…" : "Run now"}
      </Button>
      {run.isError && (
        <div className="order-last w-full">
          <ApiErrorAlert error={run.error} />
        </div>
      )}
    </>
  )
}

export function PauseJob({ app, job }: Of) {
  const change = useChangeCronJob()
  const queryClient = useQueryClient()
  return (
    <>
      <Button
        variant="outline"
        size="sm"
        disabled={change.isPending}
        onClick={() =>
          change.mutate(
            { name: app, job: job.name, data: { paused: !job.paused } },
            { onSuccess: () => queryClient.invalidateQueries() }
          )
        }
      >
        {!job.paused && <Pause />}
        {job.paused ? "Resume" : "Pause"}
      </Button>
      {change.isError && (
        <div className="order-last w-full">
          <ApiErrorAlert error={change.error} />
        </div>
      )}
    </>
  )
}
