import { useEffect } from "react"
import { useQueryClient } from "@tanstack/react-query"
import {
  Link,
  createFileRoute,
  useRouter,
} from "@tanstack/react-router"
import { useSignIn } from "@workspace/api/endpoints/session"
import { useSetupStatus } from "@workspace/api/endpoints/setup"
import { ApiError } from "@workspace/api/fetcher"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import { Button } from "@workspace/ui/components/button"
import {
  Field,
  FieldGroup,
  FieldLabel,
} from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
import { CircleAlert } from "lucide-react"

import { AuthPage, safeNext } from "@/components/auth-page"

export const Route = createFileRoute("/login")({
  validateSearch: (s: Record<string, unknown>): { next?: string } =>
    typeof s.next === "string" ? { next: s.next } : {},
  head: () => ({ meta: [{ title: "Sign in · Dart on Demand" }] }),
  component: SignIn,
})

function SignIn() {
  const { next } = Route.useSearch()
  const router = useRouter()
  const queryClient = useQueryClient()
  const signIn = useSignIn()
  // A new server has no accounts: its first admin is made on /welcome.
  const setup = useSetupStatus({ query: { retry: false } })
  const needsSetup = setup.data?.needed === true
  useEffect(() => {
    if (needsSetup) void router.navigate({ to: "/welcome", search: { code: "" }, replace: true })
  }, [needsSetup, router])

  // Read the fields on submit rather than tracking them as they change:
  // browser and password-manager autofill can fill them without the change
  // events a controlled input relies on.
  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget)
    const email = String(form.get("email") ?? "")
    const password = String(form.get("password") ?? "")
    signIn.mutate(
      { data: { email, password } },
      {
        onSuccess: () => {
          queryClient.clear()
          const to = safeNext(next)
          // dod login's consent page is the API's, not the console's.
          if (to.startsWith("/oauth/")) window.location.assign(to)
          else void router.navigate({ href: to })
        },
      }
    )
  }

  const wrong =
    signIn.error instanceof ApiError && signIn.error.status === 401
  return (
    <AuthPage
      title="Sign in"
      description="to the Dart on Demand console"
      footer={
        <p className="text-xs text-muted-foreground">
          No account yet?{" "}
          <Link to="/request-invite" className="underline underline-offset-4">
            Request an invite
          </Link>
        </p>
      }
    >
      <form onSubmit={submit}>
        <FieldGroup>
          {signIn.isError && (
            <Alert variant="destructive">
              <CircleAlert />
              <AlertDescription>
                {wrong
                  ? "That email and password don't match."
                  : signIn.error.message}
              </AlertDescription>
            </Alert>
          )}
          <Field>
            <FieldLabel htmlFor="email">Email</FieldLabel>
            <Input id="email" name="email" type="email" autoComplete="email" required />
          </Field>
          <Field>
            <FieldLabel htmlFor="password">Password</FieldLabel>
            <Input
              id="password"
              name="password"
              type="password"
              autoComplete="current-password"
              required
            />
          </Field>
          <Button type="submit" disabled={signIn.isPending}>
            {signIn.isPending ? "Signing in…" : "Sign in"}
          </Button>
        </FieldGroup>
      </form>
    </AuthPage>
  )
}
