import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { createFileRoute } from "@tanstack/react-router"
import {
  getListSessionsQueryKey,
  useEndOtherSessions,
  useEndSession,
  useListSessions,
} from "@workspace/api/endpoints/session"
import { useChangeEmail, useChangePassword, useMe } from "@workspace/api/endpoints/users"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import { Badge } from "@workspace/ui/components/badge"
import { Button } from "@workspace/ui/components/button"
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"
import { Checkbox } from "@workspace/ui/components/checkbox"
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
import { Skeleton } from "@workspace/ui/components/skeleton"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@workspace/ui/components/table"
import { CircleAlert, CircleCheck } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { Connections } from "@/components/console/connections"
import { TwoStep } from "@/components/console/two-step"
import { PageHeader } from "@/components/page-header"
import { ago } from "@/lib/format"

const MIN_PASSWORD = 10

export const Route = createFileRoute("/console/account")({
  head: () => ({ meta: [{ title: "Account · Dart on Demand" }] }),
  // ?sso=...: why connecting another service didn't work.
  validateSearch: (s: Record<string, unknown>): { sso?: string } =>
    typeof s.sso === "string" ? { sso: s.sso } : {},
  component: Account,
})

function Account() {
  const me = useMe()
  const { sso } = Route.useSearch()
  return (
    <div className="flex flex-col gap-6">
      <PageHeader title="Account" description="Your sign-in and teams." />
      <Card>
        <CardHeader>
          <CardTitle>You</CardTitle>
          <CardDescription>
            {me.data ? (
              <>
                {me.data.email} {me.data.admin && <Badge>Admin</Badge>}
              </>
            ) : (
              <Skeleton className="h-5 w-48" />
            )}
          </CardDescription>
        </CardHeader>
        <CardContent>
          <p className="text-sm text-muted-foreground">
            Teams:{" "}
            {me.data?.teams.map((t) => `${t.name} (${t.role})`).join(", ") || "none"}
          </p>
        </CardContent>
      </Card>
      <TwoStep email={me.data?.email ?? ""} />
      <Connections problem={sso} />
      <Sessions />
      <ChangeEmail />
      <ChangePassword email={me.data?.email ?? ""} />
    </div>
  )
}

function Sessions() {
  const sessions = useListSessions()
  const queryClient = useQueryClient()
  // Also after an error: it may have ended already.
  const onSettled = () =>
    void queryClient.invalidateQueries({ queryKey: getListSessionsQueryKey() })
  const end = useEndSession({ mutation: { onSettled } })
  const endOthers = useEndOtherSessions({ mutation: { onSettled } })
  const error = end.error ?? endOthers.error

  return (
    <Card>
      <CardHeader>
        <CardTitle>Where you&apos;re signed in</CardTitle>
        <CardDescription>
          Browsers signed in to the console, for 12 hours each. Machines that
          use <code className="font-mono">dod login</code> are under Tokens.
        </CardDescription>
        {sessions.data?.some((s) => !s.current) && (
          <CardAction>
            <Button
              variant="outline"
              disabled={endOthers.isPending}
              onClick={() => endOthers.mutate()}
            >
              Sign out the others
            </Button>
          </CardAction>
        )}
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-4">
          {error && <ApiErrorAlert error={error} />}
          {sessions.isPending ? (
            <Skeleton className="h-24 w-full" />
          ) : sessions.isLoadingError ? (
            <ApiErrorAlert error={sessions.error} />
          ) : (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Browser</TableHead>
                  <TableHead>Address</TableHead>
                  <TableHead>Signed in</TableHead>
                  <TableHead>Last used</TableHead>
                  <TableHead />
                </TableRow>
              </TableHeader>
              <TableBody>
                {sessions.data.map((s) => {
                  const device = s.device ?? "Unknown browser"
                  return (
                    <TableRow key={s.id}>
                      <TableCell>
                        <span className="font-medium">{device}</span>{" "}
                        {s.current && <Badge variant="outline">This one</Badge>}
                      </TableCell>
                      <TableCell>
                        <span className="text-muted-foreground">{s.ip ?? "Unknown"}</span>
                      </TableCell>
                      <TableCell>
                        <span className="text-muted-foreground">{ago(s.created_at)}</span>
                      </TableCell>
                      <TableCell>
                        <span className="text-muted-foreground">
                          {s.current ? "Now" : ago(s.seen_at)}
                        </span>
                      </TableCell>
                      <TableCell className="text-right">
                        {!s.current && (
                          <Button
                            variant="ghost"
                            size="sm"
                            aria-label={`Sign out ${device}`}
                            disabled={end.isPending}
                            onClick={() => end.mutate({ id: s.id })}
                          >
                            Sign out
                          </Button>
                        )}
                      </TableCell>
                    </TableRow>
                  )
                })}
              </TableBody>
            </Table>
          )}
        </div>
      </CardContent>
    </Card>
  )
}

function ChangeEmail() {
  const change = useChangeEmail()

  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const formEl = e.currentTarget
    const form = new FormData(formEl)
    change.mutate(
      {
        data: {
          email: String(form.get("email") ?? "").trim(),
          password: String(form.get("password") ?? ""),
        },
      },
      { onSuccess: () => formEl.reset() }
    )
  }

  return (
    <Card>
      <CardHeader>
        <CardTitle>Change your email address</CardTitle>
        <CardDescription>
          The address you sign in with. It changes once you open the link we
          send to the new one.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <form onSubmit={submit}>
          <FieldGroup>
            {change.isError && <ApiErrorAlert error={change.error} />}
            {change.isSuccess && (
              <Alert>
                <CircleCheck />
                <AlertDescription>
                  We sent a link to {change.variables.data.email}. Open it
                  within a day to finish.
                </AlertDescription>
              </Alert>
            )}
            <Field>
              <FieldLabel htmlFor="new-email">New address</FieldLabel>
              <Input id="new-email" name="email" type="email" autoComplete="email" spellCheck={false} required />
            </Field>
            <Field>
              <FieldLabel htmlFor="email-password">Your password</FieldLabel>
              <Input
                id="email-password"
                name="password"
                type="password"
                autoComplete="current-password"
                required
              />
            </Field>
            <Button type="submit" className="w-fit" disabled={change.isPending}>
              {change.isPending ? "Sending…" : "Send the link"}
            </Button>
          </FieldGroup>
        </form>
      </CardContent>
    </Card>
  )
}

function ChangePassword({ email }: { email: string }) {
  const change = useChangePassword()
  const [show, setShow] = useState(false)

  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const formEl = e.currentTarget
    const form = new FormData(formEl)
    change.mutate(
      {
        data: {
          current: String(form.get("current") ?? ""),
          new: String(form.get("new") ?? ""),
          revoke_tokens: form.get("revoke") === "on",
        },
      },
      { onSuccess: () => formEl.reset() }
    )
  }

  return (
    <Card>
      <CardHeader>
        <CardTitle>Change your password</CardTitle>
        <CardDescription>
          For the console and <code className="font-mono">dod login</code>.
          Changing it signs you out everywhere else.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <form onSubmit={submit}>
          {/* For password managers: which account this password is for. */}
          <input type="email" name="username" autoComplete="username" value={email} readOnly hidden />
          <FieldGroup>
            {change.isError && (
              <Alert variant="destructive">
                <CircleAlert />
                <AlertDescription>{change.error.message}</AlertDescription>
              </Alert>
            )}
            {change.isSuccess && (
              <Alert>
                <CircleCheck />
                <AlertDescription>Your password is changed.</AlertDescription>
              </Alert>
            )}
            <Field>
              <FieldLabel htmlFor="current">Current password</FieldLabel>
              <Input
                id="current"
                name="current"
                type={show ? "text" : "password"}
                autoComplete="current-password"
                required
              />
            </Field>
            <Field>
              <FieldLabel htmlFor="new">New password</FieldLabel>
              <FieldDescription id="new-hint">At least {MIN_PASSWORD} characters.</FieldDescription>
              <Input
                id="new"
                name="new"
                type={show ? "text" : "password"}
                autoComplete="new-password"
                aria-describedby="new-hint"
                minLength={MIN_PASSWORD}
                required
              />
            </Field>
            <Field orientation="horizontal">
              <Checkbox id="show" checked={show} onCheckedChange={(on) => setShow(on === true)} />
              <FieldLabel htmlFor="show">Show passwords</FieldLabel>
            </Field>
            <Field orientation="horizontal">
              <Checkbox id="revoke" name="revoke" aria-describedby="revoke-hint" />
              <FieldLabel htmlFor="revoke">Also revoke my API tokens</FieldLabel>
            </Field>
            <FieldDescription id="revoke-hint">
              Do this if someone else may know your password. You&apos;ll need to
              run <code className="font-mono">dod login</code> again, and give CI
              a new token.
            </FieldDescription>
            <Button type="submit" className="w-fit" disabled={change.isPending}>
              {change.isPending ? "Changing…" : "Change password"}
            </Button>
          </FieldGroup>
        </form>
      </CardContent>
    </Card>
  )
}
