import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { createFileRoute } from "@tanstack/react-router"
import {
  useAddLogDrain,
  useListLogDrains,
  useRemoveLogDrain,
  useTestLogDrain,
} from "@workspace/api/endpoints/log-drains"
import type { DrainFormat, LogDrain } from "@workspace/api/model"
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
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import { Button } from "@workspace/ui/components/button"
import { Card, CardContent } from "@workspace/ui/components/card"
import { Checkbox } from "@workspace/ui/components/checkbox"
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
  FieldLegend,
  FieldSet,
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
import { Textarea } from "@workspace/ui/components/textarea"

import { ApiErrorAlert } from "@/components/api-error"
import { PlaceSelect, usePlace } from "@/components/console/place-select"
import { PageHeader } from "@/components/page-header"
import { docsUrl } from "@/lib/docs"
import { ago } from "@/lib/format"
import { parseHeaders } from "@/lib/headers"

export const Route = createFileRoute("/console/log-drains")({
  head: () => ({ meta: [{ title: "Log drains · Dart on Demand" }] }),
  component: LogDrains,
})

const formats: Record<DrainFormat, string> = {
  otlp: "OpenTelemetry (OTLP)",
  json: "JSON lines in an array",
}

function LogDrains() {
  const of = usePlace()
  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        title="Log drains"
        description="Send what your apps print and the requests they get to another service, as they come in."
      />
      {of.place ? (
        <>
          <PlaceSelect label="Logs of" server="Every app on the server" of={of} />
          <Drains key={of.place} team={of.team} />
        </>
      ) : (
        <Alert>
          <AlertDescription>A team's owners choose where its logs go.</AlertDescription>
        </Alert>
      )}
    </div>
  )
}

function Drains({ team }: { team?: string }) {
  const drains = useListLogDrains({ team }, { query: { refetchInterval: 10_000 } })
  if (drains.isPending) return <Skeleton className="h-32 w-full" />
  if (drains.isLoadingError) return <ApiErrorAlert error={drains.error} />
  return (
    <>
      {drains.data.length > 0 && (
        <Card>
          <CardContent>
            <ul className="flex flex-col gap-6">
              {drains.data.map((d) => (
                <Drain key={d.id} drain={d} />
              ))}
            </ul>
          </CardContent>
        </Card>
      )}
      <NewDrain team={team} />
    </>
  )
}

function Drain({ drain }: { drain: LogDrain }) {
  const test = useTestLogDrain()
  const remove = useRemoveLogDrain()
  const queryClient = useQueryClient()
  const refresh = { onSuccess: () => void queryClient.invalidateQueries() }
  const what = [drain.output && "output", drain.requests && "requests"].filter(Boolean).join(" and ")
  return (
    <li className="flex flex-wrap items-start justify-between gap-4">
      <div className="min-w-48 flex-1">
        <p className="font-medium break-all">{drain.url}</p>
        <p className="text-sm text-muted-foreground">
          {what}, as {formats[drain.format]}
          {drain.headers.length > 0 && `, with ${drain.headers.join(", ")}`}
        </p>
        <p className="text-sm" aria-live="polite">
          {drain.failing_since
            ? `Doesn't arrive: ${drain.error}. It first failed ${ago(drain.failing_since)}, and is tried again until it works.`
            : drain.sent_at
              ? `Last arrived ${ago(drain.sent_at)}`
              : "Nothing sent yet"}
        </p>
      </div>
      <div className="flex gap-1">
        <Button
          variant="outline"
          size="sm"
          disabled={test.isPending}
          aria-label={`Send a test to ${drain.url}`}
          onClick={() => test.mutate({ id: drain.id }, refresh)}
        >
          {test.isPending ? "Sending…" : "Send a test"}
        </Button>
        <AlertDialog>
          <AlertDialogTrigger asChild>
            <Button variant="ghost" size="sm" aria-label={`Remove ${drain.url}`}>
              Remove
            </Button>
          </AlertDialogTrigger>
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>Send no more logs there?</AlertDialogTitle>
              <AlertDialogDescription>
                What {drain.url} has already stays there. To add it again you need its keys.
              </AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel>Cancel</AlertDialogCancel>
              <AlertDialogAction onClick={() => remove.mutate({ id: drain.id }, refresh)}>
                Remove
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      </div>
      {(test.isError || remove.isError) && (
        <div className="order-last w-full">
          <ApiErrorAlert error={test.error ?? remove.error} />
        </div>
      )}
    </li>
  )
}

function NewDrain({ team }: { team?: string }) {
  const add = useAddLogDrain()
  const queryClient = useQueryClient()
  const [url, setUrl] = useState("")
  const [format, setFormat] = useState<DrainFormat>("otlp")
  const [headers, setHeaders] = useState("")
  const [output, setOutput] = useState(true)
  const [requests, setRequests] = useState(true)
  const parsed = parseHeaders(headers)
  return (
    <section className="flex flex-col gap-4">
      <h2 className="font-heading text-lg font-semibold">Add a service</h2>
      <Card>
        <CardContent>
          <form
            onSubmit={(e) => {
              e.preventDefault()
              if (!parsed) return
              add.mutate(
                { params: { team }, data: { url, format, headers: parsed, output, requests } },
                {
                  onSuccess: () => {
                    setUrl("")
                    setHeaders("")
                    void queryClient.invalidateQueries()
                  },
                }
              )
            }}
          >
            <FieldGroup>
              <Field>
                <FieldLabel htmlFor="drain-url">Address</FieldLabel>
                <FieldDescription id="drain-url-hint">
                  The whole address the service gives you. For OpenTelemetry it usually ends in
                  /v1/logs.
                </FieldDescription>
                <Input
                  id="drain-url"
                  type="url"
                  required
                  autoComplete="off"
                  spellCheck={false}
                  aria-describedby="drain-url-hint"
                  placeholder="https://otlp.example.com/v1/logs"
                  value={url}
                  onChange={(e) => setUrl(e.target.value)}
                />
              </Field>
              <Field>
                <FieldLabel htmlFor="drain-format">Format</FieldLabel>
                <Select value={format} onValueChange={(v) => setFormat(v as DrainFormat)}>
                  <SelectTrigger id="drain-format">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {Object.entries(formats).map(([value, label]) => (
                      <SelectItem key={value} value={value}>
                        {label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </Field>
              <Field data-invalid={!parsed || undefined}>
                <FieldLabel htmlFor="drain-headers">Headers</FieldLabel>
                <FieldDescription id="drain-headers-hint">
                  {parsed
                    ? "Usually the service's key. One per line; they are encrypted and not shown again."
                    : "Write each as Name: value, one per line."}
                </FieldDescription>
                <Textarea
                  id="drain-headers"
                  rows={2}
                  autoComplete="off"
                  autoCapitalize="none"
                  spellCheck={false}
                  aria-describedby="drain-headers-hint"
                  aria-invalid={!parsed || undefined}
                  placeholder="Authorization: Bearer …"
                  value={headers}
                  onChange={(e) => setHeaders(e.target.value)}
                />
              </Field>
              <FieldSet>
                <FieldLegend variant="label">What to send</FieldLegend>
                <Field orientation="horizontal">
                  <Checkbox
                    id="drain-output"
                    checked={output}
                    onCheckedChange={(on) => setOutput(on === true)}
                  />
                  <FieldLabel htmlFor="drain-output">
                    Output: what apps print, and their starts, stops and crashes
                  </FieldLabel>
                </Field>
                <Field orientation="horizontal">
                  <Checkbox
                    id="drain-requests"
                    checked={requests}
                    onCheckedChange={(on) => setRequests(on === true)}
                  />
                  <FieldLabel htmlFor="drain-requests">
                    Requests, with visitors' addresses
                  </FieldLabel>
                </Field>
              </FieldSet>
              {add.isError && <ApiErrorAlert error={add.error} />}
              <div className="flex flex-wrap items-center gap-4">
                <Button type="submit" disabled={add.isPending || !parsed || (!output && !requests)}>
                  {add.isPending ? "Adding…" : "Send logs there"}
                </Button>
                <a
                  href={docsUrl("logDrains")}
                  target="_blank"
                  rel="noreferrer"
                  className="text-sm underline underline-offset-4"
                >
                  What is sent, and how
                </a>
              </div>
            </FieldGroup>
          </form>
        </CardContent>
      </Card>
    </section>
  )
}
