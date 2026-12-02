import type { AppLive } from "@workspace/api/model"
import { Badge } from "@workspace/ui/components/badge"
import { Status } from "@workspace/ui/components/status"

import { seconds } from "@/lib/format"

/** An app's state now: serving, idle (stops in …), asleep, offline. */
export function AppState({
  live,
  runtime,
  size,
}: {
  /** Whether a version is live (the app isn't taken offline). */
  live: boolean
  runtime?: AppLive | null
  size?: "default" | "sm"
}) {
  if (!live) return <Badge variant="outline">Offline</Badge>
  switch (runtime?.state) {
    case "serving":
      return (
        <Status state="running" size={size}>
          Serving {runtime.in_flight}
          {runtime.copies > 1 && size !== "sm" ? ` · ${runtime.copies} copies` : ""}
        </Status>
      )
    case "idle":
      return (
        <Status state="running" size={size}>
          Idle
          {runtime.stops_in_secs != null && size !== "sm"
            ? ` · stops in ${seconds(runtime.stops_in_secs)}`
            : ""}
        </Status>
      )
    case "stopped":
      return (
        <Status state="asleep" size={size}>
          Asleep
        </Status>
      )
    default:
      return (
        <Status state="asleep" size={size}>
          No report
        </Status>
      )
  }
}
