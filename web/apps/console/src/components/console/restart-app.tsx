import { useQueryClient } from "@tanstack/react-query"
import { useRestart } from "@workspace/api/endpoints/apps"
import { Button } from "@workspace/ui/components/button"
import { RotateCw } from "lucide-react"

import { Confirm } from "@/components/console/confirm"

/** A new process with the same version, for an app that is stuck. */
export function RestartApp({ app, label }: { app: string; label: string }) {
  const restart = useRestart()
  const queryClient = useQueryClient()
  return (
    <Confirm
      trigger={
        <Button variant="outline" size="sm">
          <RotateCw />
          Restart
        </Button>
      }
      action="Restart"
      title={`Restart ${label}?`}
      text="It gets a new process with the same version and secrets, once the requests in flight are answered. What it keeps in memory is gone."
      pending={restart.isPending}
      error={restart.error}
      reset={restart.reset}
      run={(done) =>
        restart.mutate(
          { name: app },
          {
            onSuccess: () => {
              done()
              void queryClient.invalidateQueries()
            },
          }
        )
      }
    />
  )
}
