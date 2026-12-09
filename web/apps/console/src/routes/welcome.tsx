import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { Link, createFileRoute, useNavigate } from "@tanstack/react-router"
import { useCreateAdmin, useSetupStatus } from "@workspace/api/endpoints/setup"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import { Button } from "@workspace/ui/components/button"
import { Checkbox } from "@workspace/ui/components/checkbox"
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

// First run: the server has no accounts. The link the server printed has
// the setup code; whoever opens it creates the first admin.
export const Route = createFileRoute("/welcome")({
  validateSearch: (s: Record<string, unknown>) => ({
    code: typeof s.code === "string" ? s.code : "",
  }),
  head: () => ({ meta: [{ title: "Welcome · Dart on Demand" }] }),
  component: Welcome,
})

function Welcome() {
  const { code } = Route.useSearch()
  const status = useSetupStatus({ query: { retry: false } })
  const create = useCreateAdmin()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [show, setShow] = useState(false)

  if (status.isPending) {
    return (
      <AuthPage title="Welcome" description="Checking this server…">
        <Skeleton className="h-40 w-full" />
      </AuthPage>
    )
  }
  if (status.data?.needed === false) {
    return (
      <AuthPage
        title="This server is set up"
        description="It already has an admin. Sign in, or ask an admin to invite you."
        footer={
          <Button asChild>
            <Link to="/login">Sign in</Link>
          </Button>
        }
      >
        {null}
      </AuthPage>
    )
  }

  // Read on submit: password managers can fill fields without change events.
  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget)
    create.mutate(
      {
        data: {
          code: String(form.get("code") ?? code),
          email: String(form.get("email") ?? ""),
          password: String(form.get("password") ?? ""),
        },
      },
      {
        onSuccess: () => {
          queryClient.clear()
          void navigate({ to: "/console", search: { welcome: true } })
        },
      }
    )
  }

  return (
    <AuthPage
      title="Welcome to Dart on Demand"
      description="Create the admin account for this server. You'll invite everyone else from the console."
    >
      <form onSubmit={submit}>
        <FieldGroup>
          {create.isError && (
            <Alert variant="destructive">
              <CircleAlert />
              <AlertDescription>{create.error.message}</AlertDescription>
            </Alert>
          )}
          {code === "" ? (
            <Field>
              <FieldLabel htmlFor="code">Setup code</FieldLabel>
              <FieldDescription>
                The deploy service printed a link with it when it started. It's
                also in the <code className="font-mono">setup-code</code> file
                next to its data.
              </FieldDescription>
              <Input
                id="code"
                name="code"
                font="mono"
                required
                autoComplete="off"
                spellCheck={false}
              />
            </Field>
          ) : (
            <input type="hidden" name="code" value={code} />
          )}
          <Field>
            <FieldLabel htmlFor="email">Your email</FieldLabel>
            <Input
              id="email"
              name="email"
              type="email"
              autoComplete="username"
              spellCheck={false}
              required
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="password">Password</FieldLabel>
            <FieldDescription id="password-hint">
              At least {MIN_PASSWORD} characters.
            </FieldDescription>
            <Input
              id="password"
              name="password"
              type={show ? "text" : "password"}
              autoComplete="new-password"
              aria-describedby="password-hint"
              required
              minLength={MIN_PASSWORD}
            />
          </Field>
          <Field orientation="horizontal">
            <Checkbox
              id="show-password"
              checked={show}
              onCheckedChange={(on) => setShow(on === true)}
            />
            <FieldLabel htmlFor="show-password">Show password</FieldLabel>
          </Field>
          <Button type="submit" disabled={create.isPending}>
            {create.isPending ? "Creating…" : "Create admin account"}
          </Button>
        </FieldGroup>
      </form>
    </AuthPage>
  )
}
