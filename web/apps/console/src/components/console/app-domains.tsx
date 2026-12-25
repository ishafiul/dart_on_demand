import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import {
  useAddAppDomain,
  useCheckAppDomain,
  useListAppDomains,
  useRemoveAppDomain,
  useSetMainDomain,
} from "@workspace/api/endpoints/apps"
import type { AppDomainDto } from "@workspace/api/model"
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
import { Badge } from "@workspace/ui/components/badge"
import { Button } from "@workspace/ui/components/button"
import { Card, CardContent } from "@workspace/ui/components/card"
import { Field, FieldLabel } from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
import { Skeleton } from "@workspace/ui/components/skeleton"
import {
  Table,
  TableBody,
  TableCaption,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@workspace/ui/components/table"

import { ApiErrorAlert } from "@/components/api-error"

/** An app's own domains: add one, make its DNS records, check them. */
export function AppDomains({ app }: { app: string }) {
  const domains = useListAppDomains(app)
  const add = useAddAppDomain()
  const queryClient = useQueryClient()
  const [typed, setTyped] = useState("")

  return (
    <section className="flex flex-col gap-4">
      <h2 className="font-heading text-lg font-semibold">Domains</h2>
      <p className="max-w-xl text-sm text-muted-foreground">
        Serve the app at a domain of your own, like www.example.com. A TXT
        record shows that the domain is yours; HTTPS follows on its own.
      </p>
      <Card>
        <CardContent>
          <div className="flex flex-col gap-6">
            <form
              className="flex flex-wrap items-end gap-2"
              onSubmit={(e) => {
                e.preventDefault()
                add.mutate(
                  { name: app, data: { domain: typed } },
                  {
                    onSuccess: () => {
                      setTyped("")
                      void queryClient.invalidateQueries()
                    },
                  }
                )
              }}
            >
              <Field className="min-w-48 flex-1">
                <FieldLabel htmlFor="new-domain">Domain</FieldLabel>
                <Input
                  id="new-domain"
                  required
                  inputMode="url"
                  autoCapitalize="none"
                  autoComplete="off"
                  spellCheck={false}
                  placeholder="www.example.com"
                  value={typed}
                  onChange={(e) => setTyped(e.target.value)}
                />
              </Field>
              <Button type="submit" disabled={add.isPending || typed.trim() === ""}>
                {add.isPending ? "Adding…" : "Add domain"}
              </Button>
            </form>
            {add.isError && <ApiErrorAlert error={add.error} />}
            {domains.isPending ? (
              <Skeleton className="h-12 w-full" />
            ) : domains.isError ? (
              <ApiErrorAlert error={domains.error} />
            ) : (
              domains.data.map((d) => <Domain key={d.domain} app={app} d={d} />)
            )}
          </div>
        </CardContent>
      </Card>
    </section>
  )
}

function Domain({ app, d }: { app: string; d: AppDomainDto }) {
  const check = useCheckAppDomain()
  const main = useSetMainDomain()
  const queryClient = useQueryClient()
  const refresh = { onSuccess: () => void queryClient.invalidateQueries() }
  return (
    <div className="flex flex-col gap-4 border-t pt-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div className="flex flex-wrap items-center gap-2">
          {d.checked ? (
            <a href={d.url} target="_blank" rel="noreferrer" className="font-medium underline-offset-4 hover:underline">
              {d.domain}
            </a>
          ) : (
            <span className="font-medium">{d.domain}</span>
          )}
          {!d.checked && <Badge variant="outline">Waiting for DNS</Badge>}
          {d.main && <Badge variant="secondary">Main address</Badge>}
        </div>
        <div className="flex flex-wrap gap-1">
          {d.checked ? (
            <Button
              variant="outline"
              size="sm"
              disabled={main.isPending}
              onClick={() => main.mutate({ name: app, data: { domain: d.main ? null : d.domain } }, refresh)}
            >
              {d.main ? "Not the main address" : "Make main address"}
            </Button>
          ) : (
            <Button
              variant="outline"
              size="sm"
              disabled={check.isPending}
              onClick={() => check.mutate({ name: app, domain: d.domain }, refresh)}
            >
              {check.isPending ? "Checking…" : "Check"}
            </Button>
          )}
          <RemoveDomain app={app} domain={d.domain} />
        </div>
      </div>
      {!d.checked && (
        <Table>
          <TableCaption>
            Add these at your DNS provider, wait a minute, then check.
          </TableCaption>
          <TableHeader>
            <TableRow>
              <TableHead>Type</TableHead>
              <TableHead>Name</TableHead>
              <TableHead>Value</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {d.records.map((r) => (
              <TableRow key={r.kind}>
                <TableCell>{r.kind}</TableCell>
                <TableCell>
                  <code className="font-mono">{r.name}</code>
                </TableCell>
                <TableCell>
                  <code className="font-mono">{r.value}</code>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      )}
      <div aria-live="polite">
        {check.isError && <ApiErrorAlert error={check.error} />}
        {main.isError && <ApiErrorAlert error={main.error} />}
      </div>
    </div>
  )
}

function RemoveDomain({ app, domain }: { app: string; domain: string }) {
  const remove = useRemoveAppDomain()
  const queryClient = useQueryClient()
  return (
    <AlertDialog>
      <AlertDialogTrigger asChild>
        <Button variant="ghost" size="sm" aria-label={`Remove ${domain}`}>
          Remove
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Remove {domain}?</AlertDialogTitle>
          <AlertDialogDescription>
            The app isn't served there any more. Its other addresses stay.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            onClick={() =>
              remove.mutate({ name: app, domain }, { onSettled: () => void queryClient.invalidateQueries() })
            }
          >
            Remove
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
