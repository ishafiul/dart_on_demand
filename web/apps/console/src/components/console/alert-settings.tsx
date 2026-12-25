import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import {
  useAddAlertWebhook,
  useAlertSettings,
  useChangeAlertSettings,
  useRemoveAlertWebhook,
  useTestAlertWebhook,
} from "@workspace/api/endpoints/alerts"
import { useMe } from "@workspace/api/endpoints/users"
import type { AlertWebhook } from "@workspace/api/model"
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@workspace/ui/components/alert-dialog"
import { Button } from "@workspace/ui/components/button"
import { Card, CardContent } from "@workspace/ui/components/card"
import { Checkbox } from "@workspace/ui/components/checkbox"
import {
  Field,
  FieldContent,
  FieldDescription,
  FieldLabel,
} from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@workspace/ui/components/select"
import { Skeleton } from "@workspace/ui/components/skeleton"

import { ApiErrorAlert } from "@/components/api-error"
import { ago } from "@/lib/format"
import { useTeam } from "@/lib/team"

// Not a name a team can have.
const SERVER = "*"

/** Who is told: for each team you own, and for admins the server. */
export function AlertSettings() {
  const me = useMe()
  const { team } = useTeam()
  const [picked, setPicked] = useState<string>()
  const owned =
    me.data?.teams.filter((t) => t.role === "owner").map((t) => t.name) ?? []
  const places = [...owned, ...(me.data?.admin ? [SERVER] : [])]
  const place = [picked, team, places[0]].find((p) => p && places.includes(p))
  if (!place) return null

  return (
    <section className="flex flex-col gap-4">
      <h2 className="font-heading text-lg font-semibold">Who is told</h2>
      <p className="max-w-xl text-sm text-muted-foreground">
        A message when a problem starts, and one when it has been over for ten
        minutes. A team's owners hear about its apps, admins about the server.
      </p>
      {places.length > 1 && (
        <Field className="w-72">
          <FieldLabel htmlFor="alerts-of">Alerts of</FieldLabel>
          <Select value={place} onValueChange={setPicked}>
            <SelectTrigger id="alerts-of">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {places.map((p) => (
                <SelectItem key={p} value={p}>
                  {p === SERVER ? "The server: nodes, HTTPS and backups" : p}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </Field>
      )}
      <Card>
        <CardContent>
          <Settings key={place} team={place === SERVER ? undefined : place} />
        </CardContent>
      </Card>
    </section>
  )
}

function Settings({ team }: { team?: string }) {
  const settings = useAlertSettings({ team })
  const change = useChangeAlertSettings()
  const queryClient = useQueryClient()
  if (settings.isPending) return <Skeleton className="h-24 w-full" />
  if (settings.isError) return <ApiErrorAlert error={settings.error} />
  const { email, can_email, to, webhooks } = settings.data
  return (
    <div className="flex flex-col gap-6">
      <Field orientation="horizontal">
        <Checkbox
          id="alerts-email"
          checked={email}
          disabled={!can_email || change.isPending}
          onCheckedChange={(on) =>
            change.mutate(
              { params: { team }, data: { email: on === true } },
              { onSuccess: () => queryClient.invalidateQueries() }
            )
          }
        />
        <FieldContent>
          <FieldLabel htmlFor="alerts-email">Send emails</FieldLabel>
          <FieldDescription>
            {can_email
              ? to.length > 0
                ? `To ${to.join(", ")}.`
                : "Nobody would get them: the team has no owner."
              : "This server doesn't send email yet: an admin sets API_SMTP_HOST."}
          </FieldDescription>
        </FieldContent>
      </Field>
      {change.isError && <ApiErrorAlert error={change.error} />}
      <NewWebhook team={team} />
      {webhooks.length > 0 && (
        <ul className="flex flex-col gap-4">
          {webhooks.map((w) => (
            <Webhook key={w.id} webhook={w} />
          ))}
        </ul>
      )}
    </div>
  )
}

function NewWebhook({ team }: { team?: string }) {
  const add = useAddAlertWebhook()
  const queryClient = useQueryClient()
  const [url, setUrl] = useState("")
  return (
    <form
      className="flex flex-col gap-2"
      onSubmit={(e) => {
        e.preventDefault()
        add.mutate(
          { params: { team }, data: { url } },
          {
            onSuccess: () => {
              setUrl("")
              void queryClient.invalidateQueries()
            },
          }
        )
      }}
    >
      <div className="flex flex-wrap items-end gap-2">
        <Field className="min-w-48 flex-1">
          <FieldLabel htmlFor="new-webhook">Webhook</FieldLabel>
          <FieldDescription id="new-webhook-hint">
            An address from Slack or Discord, or your own, which gets JSON.
          </FieldDescription>
          <Input
            id="new-webhook"
            type="url"
            required
            autoComplete="off"
            spellCheck={false}
            aria-describedby="new-webhook-hint"
            placeholder="https://hooks.slack.com/services/…"
            value={url}
            onChange={(e) => setUrl(e.target.value)}
          />
        </Field>
        <Button type="submit" disabled={add.isPending}>
          {add.isPending ? "Adding…" : "Add webhook"}
        </Button>
      </div>
      {add.isError && <ApiErrorAlert error={add.error} />}
    </form>
  )
}

function Webhook({ webhook }: { webhook: AlertWebhook }) {
  const test = useTestAlertWebhook()
  const remove = useRemoveAlertWebhook()
  const queryClient = useQueryClient()
  const refresh = { onSuccess: () => void queryClient.invalidateQueries() }
  const name = `${webhook.host} …${webhook.ending}`
  return (
    <li className="flex flex-col gap-2 border-t pt-4">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <p className="font-medium break-all">
            {webhook.host}{" "}
            <span className="text-muted-foreground">…{webhook.ending}</span>
          </p>
          <p className="text-sm text-muted-foreground" aria-live="polite">
            {!webhook.last_at
              ? "Nothing sent yet"
              : webhook.last_error
                ? `The last message, ${ago(webhook.last_at)}, didn't arrive: ${webhook.last_error}`
                : `The last message arrived ${ago(webhook.last_at)}`}
          </p>
        </div>
        <div className="flex gap-1">
          <Button
            variant="outline"
            size="sm"
            disabled={test.isPending}
            aria-label={`Send a test to ${name}`}
            onClick={() => test.mutate({ id: webhook.id }, refresh)}
          >
            {test.isPending ? "Sending…" : "Send a test"}
          </Button>
          <AlertDialog>
            <AlertDialogTrigger asChild>
              <Button variant="ghost" size="sm" aria-label={`Remove ${name}`}>
                Remove
              </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
              <AlertDialogHeader>
                <AlertDialogTitle>Remove this webhook?</AlertDialogTitle>
                <AlertDialogDescription>
                  {name} gets no more alerts. To add it again you need its whole
                  address.
                </AlertDialogDescription>
              </AlertDialogHeader>
              <AlertDialogFooter>
                <AlertDialogCancel>Cancel</AlertDialogCancel>
                <AlertDialogAction
                  onClick={() => remove.mutate({ id: webhook.id }, refresh)}
                >
                  Remove
                </AlertDialogAction>
              </AlertDialogFooter>
            </AlertDialogContent>
          </AlertDialog>
        </div>
      </div>
      {test.isError && <ApiErrorAlert error={test.error} />}
      {remove.isError && <ApiErrorAlert error={remove.error} />}
    </li>
  )
}
