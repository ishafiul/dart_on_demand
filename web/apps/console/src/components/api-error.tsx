import { ApiError } from "@workspace/api/fetcher"
import {
  Alert,
  AlertDescription,
  AlertTitle,
} from "@workspace/ui/components/alert"

/** What went wrong with an API call, and what to do about it. */
export function ApiErrorAlert({ error }: { error: unknown }) {
  const e = error instanceof ApiError ? error : undefined
  const [title, text] =
    e?.code === "unauthorized"
      ? [
          "Signed out",
          "Your session ended. Sign in again to continue.",
        ]
      : e?.code === "network"
        ? [
            "Can't reach the server",
            "It may be restarting, or your connection is down. Try again in a moment.",
          ]
        : ["Something went wrong", error instanceof Error ? error.message : String(error)]
  return (
    <Alert variant={e?.code === "unauthorized" ? "default" : "destructive"}>
      <AlertTitle>{title}</AlertTitle>
      <AlertDescription>{text}</AlertDescription>
    </Alert>
  )
}
