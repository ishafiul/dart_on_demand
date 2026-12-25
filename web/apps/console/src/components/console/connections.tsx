import { useQueryClient } from "@tanstack/react-query"
import {
  getListConnectionsQueryKey,
  useConnect,
  useDisconnect,
  useListConnections,
} from "@workspace/api/endpoints/session"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import { Button } from "@workspace/ui/components/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"

import { ApiErrorAlert } from "@/components/api-error"
import { ssoProblem } from "@/components/other-sign-ins"
import { ago } from "@/lib/format"

/** The services you can sign in with; nothing on a server without any. */
export function Connections({ problem }: { problem: string | undefined }) {
  const list = useListConnections()
  const queryClient = useQueryClient()
  const connect = useConnect({
    mutation: { onSuccess: ({ url }) => window.location.assign(url) },
  })
  const disconnect = useDisconnect({
    mutation: {
      onSuccess: () =>
        void queryClient.invalidateQueries({ queryKey: getListConnectionsQueryKey() }),
    },
  })
  if (!list.data?.length) return null
  const error = connect.error ?? disconnect.error
  const why = ssoProblem(problem)

  return (
    <Card>
      <CardHeader>
        <CardTitle>Other ways to sign in</CardTitle>
        <CardDescription>
          Whoever can sign in to a connected account there can sign in here.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-4">
          {why && !error && (
            <Alert variant="destructive">
              <AlertDescription>{why}</AlertDescription>
            </Alert>
          )}
          {error && <ApiErrorAlert error={error} />}
          <ul className="flex flex-col gap-3">
            {list.data.map((c) => (
              <li key={c.id} className="flex flex-wrap items-center justify-between gap-2">
                <div>
                  <p className="font-medium">{c.name}</p>
                  <p className="text-sm text-muted-foreground">
                    {c.connected
                      ? `${c.connected.label}, connected ${ago(c.connected.since)}`
                      : "Not connected"}
                  </p>
                </div>
                {c.connected ? (
                  <Button
                    variant="outline"
                    aria-label={`Disconnect ${c.name}`}
                    disabled={disconnect.isPending}
                    onClick={() => disconnect.mutate({ provider: c.id })}
                  >
                    Disconnect
                  </Button>
                ) : (
                  <Button
                    variant="outline"
                    aria-label={`Connect ${c.name}`}
                    disabled={connect.isPending || connect.isSuccess}
                    onClick={() => connect.mutate({ provider: c.id })}
                  >
                    Connect
                  </Button>
                )}
              </li>
            ))}
          </ul>
        </div>
      </CardContent>
    </Card>
  )
}
