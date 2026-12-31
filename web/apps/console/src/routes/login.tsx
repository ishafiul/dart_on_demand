import { useEffect, useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import {
  Link,
  createFileRoute,
  useRouter,
} from "@tanstack/react-router"
import { useSecondStep, useSignIn } from "@workspace/api/endpoints/session"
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

import { CodeField } from "@/components/code-field"
import { AuthPage } from "@/components/auth-page"
import { OtherSignIns, ssoProblem } from "@/components/other-sign-ins"
import { safeNext } from "@/lib/safe-next"

export const Route = createFileRoute("/login")({
  // sso: back from another service. `code`: it worked, and the account takes
  // a code too; anything else is why it didn't.
  validateSearch: (s: Record<string, unknown>): { next?: string; sso?: string } => ({
    ...(typeof s.next === "string" ? { next: s.next } : {}),
    ...(typeof s.sso === "string" ? { sso: s.sso } : {}),
  }),
  head: () => ({ meta: [{ title: "Sign in · Dart on Demand" }] }),
  component: Login,
})

function Login() {
  const { sso } = Route.useSearch()
  return sso === "code" ? <SecondStep /> : <SignIn />
}

/** Goes on to `next` once signed in. */
function useGoOn() {
  const { next } = Route.useSearch()
  const router = useRouter()
  const queryClient = useQueryClient()
  return () => {
    queryClient.clear()
    const to = safeNext(next)
    // dod login's consent page is the API's, not the console's.
    if (to.startsWith("/oauth/")) window.location.assign(to)
    else void router.navigate({ href: to })
  }
}

/** The code, after signing in with another service. */
function SecondStep() {
  const { next } = Route.useSearch()
  const second = useSecondStep()
  const goOn = useGoOn()
  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget)
    second.mutate({ data: { code: String(form.get("code") ?? "") } }, { onSuccess: goOn })
  }
  const over = second.error?.code === "unauthorized"
  return (
    <AuthPage
      title="One more step"
      description="Your account has two-step sign-in."
      footer={
        <Link to="/login" search={{ next }} className="text-xs underline underline-offset-4">
          Sign in another way
        </Link>
      }
    >
      <form onSubmit={submit}>
        <FieldGroup>
          {second.isError && (
            <Alert variant="destructive">
              <CircleAlert />
              <AlertDescription>
                {over ? "That took too long. Sign in again." : second.error.message}
              </AlertDescription>
            </Alert>
          )}
          <CodeField autoFocus />
          <Button type="submit" disabled={second.isPending}>
            {second.isPending ? "Signing in…" : "Sign in"}
          </Button>
        </FieldGroup>
      </form>
    </AuthPage>
  )
}

function SignIn() {
  const { next, sso } = Route.useSearch()
  const router = useRouter()
  const goOn = useGoOn()
  const signIn = useSignIn()
  const [twoStep, setTwoStep] = useState(false)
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
    const code = form.get("code")
    signIn.mutate(
      { data: { email, password, code: code === null ? null : String(code) } },
      {
        // The password was right: ask for the code too, from now on.
        onError: (error) => {
          if (error.code === "two_step") setTwoStep(true)
        },
        onSuccess: goOn,
      }
    )
  }

  const problem = ssoProblem(sso)
  const wrong =
    signIn.error instanceof ApiError && signIn.error.code === "unauthorized"
  // Asking for the code the first time isn't a mistake.
  const asking =
    signIn.error?.code === "two_step" && !signIn.variables?.data.code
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
          {signIn.isIdle && problem && (
            <Alert variant="destructive">
              <CircleAlert />
              <AlertDescription>{problem}</AlertDescription>
            </Alert>
          )}
          {signIn.isError && !asking && (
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
            <Input id="email" name="email" type="email" autoComplete="username" spellCheck={false} required />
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
          {twoStep && <CodeField autoFocus />}
          <Link to="/forgot-password" className="w-fit text-sm underline underline-offset-4">
            Forgot your password?
          </Link>
          <Button type="submit" disabled={signIn.isPending}>
            {signIn.isPending ? "Signing in…" : "Sign in"}
          </Button>
        </FieldGroup>
      </form>
      <OtherSignIns next={next} />
    </AuthPage>
  )
}
