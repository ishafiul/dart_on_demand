import { useState } from "react"
import { createFileRoute } from "@tanstack/react-router"
import { useChangePassword, useMe } from "@workspace/api/endpoints/users"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import { Badge } from "@workspace/ui/components/badge"
import { Button } from "@workspace/ui/components/button"
import {
  Card,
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
import { CircleAlert, CircleCheck } from "lucide-react"

import { PageHeader } from "@/components/page-header"

const MIN_PASSWORD = 10

export const Route = createFileRoute("/console/account")({
  head: () => ({ meta: [{ title: "Account · Dart on Demand" }] }),
  component: Account,
})

function Account() {
  const me = useMe()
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
      <ChangePassword email={me.data?.email ?? ""} />
    </div>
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
