import { useQueryClient } from "@tanstack/react-query"
import { Link, createFileRoute } from "@tanstack/react-router"
import { useConfirmEmail } from "@workspace/api/endpoints/users"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import { Button } from "@workspace/ui/components/button"
import { CircleAlert } from "lucide-react"

import { AuthPage } from "@/components/auth-page"

export const Route = createFileRoute("/confirm-email")({
  validateSearch: (s: Record<string, unknown>) => ({
    code: typeof s.code === "string" ? s.code : "",
  }),
  head: () => ({ meta: [{ title: "Confirm your email · Dart on Demand" }] }),
  component: ConfirmEmail,
})

/** A button, not on opening the page: mail scanners open links too. */
function ConfirmEmail() {
  const { code } = Route.useSearch()
  const confirm = useConfirmEmail()
  const queryClient = useQueryClient()

  if (confirm.isSuccess) {
    return (
      <AuthPage
        title="Your address is changed"
        description={`From now on, sign in with ${confirm.data.email}. Your password stays the same.`}
      >
        <Button asChild>
          <Link to="/console">Go to the console</Link>
        </Button>
      </AuthPage>
    )
  }

  return (
    <AuthPage
      title="Confirm your new email address"
      description="You then sign in with this address instead of your old one."
    >
      <div className="flex flex-col gap-4">
        {confirm.isError && (
          <Alert variant="destructive">
            <CircleAlert />
            <AlertDescription>{confirm.error.message}</AlertDescription>
          </Alert>
        )}
        <Button
          disabled={confirm.isPending}
          onClick={() =>
            confirm.mutate({ data: { code } }, { onSuccess: () => void queryClient.invalidateQueries() })
          }
        >
          {confirm.isPending ? "Confirming…" : "Confirm"}
        </Button>
      </div>
    </AuthPage>
  )
}
