import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import {
  Link,
  createFileRoute,
  useNavigate,
} from "@tanstack/react-router"
import {
  useAcceptInvite,
  useGetInvite,
} from "@workspace/api/endpoints/session"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import { Button } from "@workspace/ui/components/button"
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
import { Skeleton } from "@workspace/ui/components/skeleton"
import { CircleAlert } from "lucide-react"

import { AuthPage } from "@/components/auth-page"

const MIN_PASSWORD = 10

export const Route = createFileRoute("/setup")({
  validateSearch: (s: Record<string, unknown>) => ({
    code: typeof s.code === "string" ? s.code : "",
  }),
  head: () => ({ meta: [{ title: "Set your password · Dart on Demand" }] }),
  component: Setup,
})

function Setup() {
  const { code } = Route.useSearch()
  const invite = useGetInvite(code, { query: { enabled: code !== "", retry: false } })
  const accept = useAcceptInvite()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [mismatch, setMismatch] = useState(false)

  if (code === "" || invite.isError) {
    return (
      <AuthPage
        title="This link doesn't work"
        description="It was already used, it expired, or it's incomplete. Ask whoever invited you for a new one."
        footer={
          <Button asChild variant="outline">
            <Link to="/login">
              Sign in instead
            </Link>
          </Button>
        }
      >
        {null}
      </AuthPage>
    )
  }

  // Read on submit: password managers can fill the fields without the
  // change events a controlled input relies on.
  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget)
    const password = String(form.get("password") ?? "")
    const confirm = String(form.get("confirm") ?? "")
    setMismatch(password !== confirm)
    if (password !== confirm) return
    accept.mutate(
      { code, data: { password } },
      {
        onSuccess: () => {
          queryClient.clear()
          // With two-step sign-in, a new password alone doesn't sign in.
          if (invite.data?.two_step) void navigate({ to: "/login" })
          else void navigate({ to: "/console", search: { welcome: true } })
        },
      }
    )
  }

  return (
    <AuthPage
      title="Set your password"
      description="You're invited to Dart on Demand. Choose a password to finish."
      footer={
        <p className="text-xs text-muted-foreground">
          This invite link works once and expires 7 days after it was made.
        </p>
      }
    >
      <form onSubmit={submit}>
        <FieldGroup>
          {(accept.isError || mismatch) && (
            <Alert variant="destructive">
              <CircleAlert />
              <AlertDescription>
                {mismatch ? "The two passwords differ." : accept.error?.message}
              </AlertDescription>
            </Alert>
          )}
          <Field>
            <FieldLabel htmlFor="email">Email</FieldLabel>
            {invite.isPending ? (
              <Skeleton className="h-9 w-full" />
            ) : (
              <Input id="email" type="email" value={invite.data.email} readOnly />
            )}
          </Field>
          <Field>
            <FieldLabel htmlFor="password">Password</FieldLabel>
            <Input
              id="password"
              name="password"
              type="password"
              autoComplete="new-password"
              required
              minLength={MIN_PASSWORD}
            />
            <FieldDescription>
              At least {MIN_PASSWORD} characters.
              {invite.data && invite.data.tokens > 0 &&
                " Setting it also revokes the account's API tokens, so dod and CI need to sign in again."}
            </FieldDescription>
          </Field>
          <Field>
            <FieldLabel htmlFor="confirm">Password again</FieldLabel>
            <Input
              id="confirm"
              name="confirm"
              type="password"
              autoComplete="new-password"
              required
            />
          </Field>
          <Button type="submit" disabled={accept.isPending || invite.isPending}>
            {accept.isPending ? "Setting it…" : invite.data?.two_step ? "Set password" : "Set password and sign in"}
          </Button>
        </FieldGroup>
      </form>
    </AuthPage>
  )
}
