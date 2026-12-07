import { useState } from "react"
import { Link, createFileRoute } from "@tanstack/react-router"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import { Button } from "@workspace/ui/components/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
import { Textarea } from "@workspace/ui/components/textarea"
import { CircleAlert, MailCheck } from "lucide-react"

import { Logo } from "@/components/site-header"
import { requestInvite } from "@/lib/deploy-api"

export const Route = createFileRoute("/request-invite")({
  head: () => ({ meta: [{ title: "Request an invite · Dart on Demand" }] }),
  component: RequestInvite,
})

type State =
  | { kind: "idle" }
  | { kind: "sending" }
  | { kind: "sent"; email: string }
  | { kind: "failed"; message: string }

function RequestInvite() {
  const [state, setState] = useState<State>({ kind: "idle" })

  // Read the fields on submit: autofill can fill them without the change
  // events a controlled input relies on.
  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget)
    const text = (k: string) => String(form.get(k) ?? "").trim()
    const email = text("email")
    setState({ kind: "sending" })
    requestInvite({
      email,
      name: text("name") || undefined,
      note: text("note") || undefined,
    }).then(
      () => setState({ kind: "sent", email }),
      (err: unknown) =>
        setState({
          kind: "failed",
          message: err instanceof Error ? err.message : String(err),
        })
    )
  }

  return (
    <main className="grid min-h-svh place-items-center bg-muted p-6">
      <Card className="w-full max-w-md">
        <CardHeader>
          <Logo />
          <CardTitle className="mt-4">
            {state.kind === "sent" ? "Request sent" : "Request an invite"}
          </CardTitle>
          <CardDescription>
            {state.kind === "sent"
              ? `Thanks. If you're let in, ${state.email} gets an email with a link to set your password.`
              : "Dart on Demand is invite-only while it's early. Leave your email and we'll send you an invite."}
          </CardDescription>
        </CardHeader>
        {state.kind === "sent" ? (
          <CardContent>
            <p className="flex items-center gap-2 text-sm text-muted-foreground">
              <MailCheck className="size-4" />
              Nothing else to do for now.
            </p>
          </CardContent>
        ) : (
          <CardContent>
            <form onSubmit={submit}>
              <FieldGroup>
                {state.kind === "failed" && (
                  <Alert variant="destructive">
                    <CircleAlert />
                    <AlertDescription>{state.message}</AlertDescription>
                  </Alert>
                )}
                <Field>
                  <FieldLabel htmlFor="email">Email</FieldLabel>
                  <Input
                    id="email"
                    name="email"
                    type="email"
                    autoComplete="email"
                    placeholder="you@example.com"
                    required
                  />
                  <FieldDescription>Your invite goes here.</FieldDescription>
                </Field>
                <Field>
                  <FieldLabel htmlFor="name">Name (optional)</FieldLabel>
                  <Input id="name" name="name" autoComplete="name" maxLength={100} />
                </Field>
                <Field>
                  <FieldLabel htmlFor="note">
                    What you'd run on it (optional)
                  </FieldLabel>
                  <Textarea id="note" name="note" rows={3} maxLength={1000} />
                </Field>
                <Button type="submit" disabled={state.kind === "sending"}>
                  {state.kind === "sending" ? "Sending…" : "Request an invite"}
                </Button>
              </FieldGroup>
            </form>
          </CardContent>
        )}
        <CardFooter>
          <Button asChild variant="outline">
            <Link to="/">Back to the home page</Link>
          </Button>
        </CardFooter>
      </Card>
    </main>
  )
}
