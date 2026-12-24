import { Alert, AlertDescription, AlertTitle } from "@workspace/ui/components/alert"
import { CircleAlert } from "lucide-react"

import { count } from "@/lib/format"

/** Shown once an app used up its writes or messages for the month. */
export function LimitAlert({
  what,
  used,
  limit,
  resetsOn,
  then,
}: {
  what: "writes" | "messages"
  used: number
  /** None: no limit. */
  limit?: number | null
  resetsOn: string
  /** What fails until then, and what still works. */
  then: string
}) {
  if (limit == null || used < limit) return null
  return (
    <Alert variant="destructive">
      <CircleAlert />
      <AlertTitle>No {what} left this month</AlertTitle>
      <AlertDescription>
        The app used its {count(limit)} {what}. Until {resetsOn}, {then}
      </AlertDescription>
    </Alert>
  )
}

export const NO_WRITES = "saving or deleting a value fails with status 429. Reads still work."
export const NO_MESSAGES =
  "sending fails with status 429. Messages already sent are still handled."
