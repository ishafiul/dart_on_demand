import { Link, createFileRoute } from "@tanstack/react-router"
import { useRequestReset } from "@workspace/api/endpoints/users"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import { Button } from "@workspace/ui/components/button"
import { Field, FieldGroup, FieldLabel } from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
import { CircleAlert, MailCheck } from "lucide-react"

import { AuthPage } from "@/components/auth-page"

export const Route = createFileRoute("/forgot-password")({
  head: () => ({ meta: [{ title: "Forgot your password? · Dart on Demand" }] }),
  component: ForgotPassword,
})

function ForgotPassword() {
  const reset = useRequestReset()

  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget)
    reset.mutate({ data: { email: String(form.get("email") ?? "").trim() } })
  }

  if (reset.isSuccess) {
    return (
      <AuthPage
        title="Check your email"
        description={`If ${reset.variables.data.email} has an account, a link to set a new password is on its way.`}
        footer={
          <Button asChild variant="outline">
            <Link to="/login">Back to sign in</Link>
          </Button>
        }
      >
        <div className="flex items-center gap-2 text-sm text-muted-foreground">
          <MailCheck className="size-4" />
          The link works once, for an hour.
        </div>
      </AuthPage>
    )
  }

  return (
    <AuthPage
      title="Forgot your password?"
      description="Get a link by email to set a new one. It signs you out everywhere and revokes your API tokens."
      footer={
        <p className="text-xs text-muted-foreground">
          Remember it?{" "}
          <Link to="/login" className="underline underline-offset-4">
            Sign in
          </Link>
        </p>
      }
    >
      <form onSubmit={submit}>
        <FieldGroup>
          {reset.isError && (
            <Alert variant="destructive">
              <CircleAlert />
              <AlertDescription>{reset.error.message}</AlertDescription>
            </Alert>
          )}
          <Field>
            <FieldLabel htmlFor="email">Email</FieldLabel>
            <Input id="email" name="email" type="email" autoComplete="username" spellCheck={false} required />
          </Field>
          <Button type="submit" disabled={reset.isPending}>
            {reset.isPending ? "Sending…" : "Email me a link"}
          </Button>
        </FieldGroup>
      </form>
    </AuthPage>
  )
}
