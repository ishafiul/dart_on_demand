import { Link, createFileRoute } from "@tanstack/react-router"
import { useRequestInvite } from "@workspace/api/endpoints/users"
import { ApiError } from "@workspace/api/fetcher"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import { Button } from "@workspace/ui/components/button"
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
import { Textarea } from "@workspace/ui/components/textarea"
import { CircleAlert, MailCheck } from "lucide-react"

import { AuthPage } from "@/components/auth-page"

export const Route = createFileRoute("/request-invite")({
  head: () => ({ meta: [{ title: "Request an invite · Dart on Demand" }] }),
  component: RequestInvite,
})

function RequestInvite() {
  const request = useRequestInvite()

  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget)
    const text = (k: string) => String(form.get(k) ?? "").trim()
    request.mutate({
      data: {
        email: text("email"),
        name: text("name") || undefined,
        note: text("note") || undefined,
      },
    })
  }

  if (request.isSuccess) {
    return (
      <AuthPage
        title="Request sent"
        description="The admins of this server have your request. If they add you, you'll get an email with a link to set your password."
        footer={
          <Button asChild variant="outline">
            <Link to="/login">Back to sign in</Link>
          </Button>
        }
      >
        <div className="flex items-center gap-2 text-sm text-muted-foreground">
          <MailCheck className="size-4" />
          Nothing else to do for now.
        </div>
      </AuthPage>
    )
  }

  const err = request.error
  const message =
    err instanceof ApiError && err.status === 429
      ? "Too many requests from here lately. Try again in an hour."
      : err?.message
  return (
    <AuthPage
      title="Request an invite"
      description="Accounts on this server are by invite. Ask for one, and its admins get your request by email."
      footer={
        <p className="text-xs text-muted-foreground">
          Have an account?{" "}
          <Link to="/login" className="underline underline-offset-4">
            Sign in
          </Link>
        </p>
      }
    >
      <form onSubmit={submit}>
        <FieldGroup>
          {request.isError && (
            <Alert variant="destructive">
              <CircleAlert />
              <AlertDescription>{message}</AlertDescription>
            </Alert>
          )}
          <Field>
            <FieldLabel htmlFor="email">Email</FieldLabel>
            <Input id="email" name="email" type="email" autoComplete="email" required />
            <FieldDescription>Your invite link goes here.</FieldDescription>
          </Field>
          <Field>
            <FieldLabel htmlFor="name">Name (optional)</FieldLabel>
            <Input id="name" name="name" autoComplete="name" maxLength={100} />
          </Field>
          <Field>
            <FieldLabel htmlFor="note">What it's for (optional)</FieldLabel>
            <Textarea id="note" name="note" rows={3} maxLength={1000} />
          </Field>
          <Button type="submit" disabled={request.isPending}>
            {request.isPending ? "Sending…" : "Request an invite"}
          </Button>
        </FieldGroup>
      </form>
    </AuthPage>
  )
}
