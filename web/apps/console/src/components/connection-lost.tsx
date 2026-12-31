import { useEffect, useSyncExternalStore } from "react"
import { useQueryClient, type Query } from "@tanstack/react-query"
import { ApiError } from "@workspace/api/fetcher"
import { Alert, AlertDescription, AlertTitle } from "@workspace/ui/components/alert"
import { CloudOff } from "lucide-react"

/** On the page, loaded before, and now out of reach. */
const stale = (q: Query) =>
  q.isActive() &&
  q.state.data !== undefined &&
  q.state.error instanceof ApiError &&
  q.state.error.code === "network"

/**
 * Shown while the server doesn't answer, as when it restarts for an update.
 * Pages keep what they loaded, so this says that it may be old. It goes by
 * itself: what couldn't be read is asked for until it can.
 */
export function ConnectionLost() {
  const client = useQueryClient()
  const cache = client.getQueryCache()
  const lost = useSyncExternalStore(
    (changed) => cache.subscribe(changed),
    () => cache.getAll().some(stale),
    () => false
  )
  useEffect(() => {
    if (!lost) return
    const t = setInterval(() => void client.refetchQueries({ predicate: stale }), 5_000)
    return () => clearInterval(t)
  }, [lost, client])

  return (
    <div role="status" className="mb-6 empty:hidden">
      {lost && (
        <Alert>
          <CloudOff />
          <AlertTitle>Can't reach the server</AlertTitle>
          <AlertDescription>
            This page shows what was loaded last. It updates by itself once the server is back,
            usually within a minute if it's restarting.
          </AlertDescription>
        </Alert>
      )}
    </div>
  )
}
