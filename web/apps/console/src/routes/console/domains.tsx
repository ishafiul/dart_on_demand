import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { createFileRoute } from "@tanstack/react-router"
import {
  getGetDomainsQueryKey,
  useGetDomains,
  useUpdateDomains,
} from "@workspace/api/endpoints/domains"
import { useMe } from "@workspace/api/endpoints/users"
import type { DomainsDto } from "@workspace/api/model"
import {
  Alert,
  AlertDescription,
  AlertTitle,
} from "@workspace/ui/components/alert"
import { Badge } from "@workspace/ui/components/badge"
import { Button } from "@workspace/ui/components/button"
import {
  Card,
  CardContent,
  CardDescription,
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
import { CircleAlert, CircleCheck, Globe, LockKeyhole } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { CopyField } from "@/components/copy-field"
import { PageHeader } from "@/components/page-header"

export const Route = createFileRoute("/console/domains")({
  head: () => ({ meta: [{ title: "Domains & HTTPS · Dart on Demand" }] }),
  component: Domains,
})

const INSTALL =
  "curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash -s -- --caddy"

function Domains() {
  const me = useMe()
  const admin = me.data?.admin === true
  const domains = useGetDomains({
    query: {
      enabled: admin,
      // While the certificate comes: check again every few seconds.
      refetchInterval: (q) =>
        q.state.data?.https.state === "waiting" ? 3000 : false,
    },
  })

  if (me.data && !admin) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader
          title="Domains & HTTPS"
          description="Where people reach the console and your apps."
        />
        <Alert>
          <AlertDescription>Only admins manage domains.</AlertDescription>
        </Alert>
      </div>
    )
  }

  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        title="Domains & HTTPS"
        description="Where people reach the console and your apps, with certificates that renew on their own."
      />
      {domains.isPending ? (
        <Skeleton className="h-48 w-full" />
      ) : domains.isLoadingError ? (
        <ApiErrorAlert error={domains.error} />
      ) : (
        <>
          <Status d={domains.data} />
          {domains.data.managed ? (
            <DomainsForm d={domains.data} />
          ) : (
            <Alert>
              <CircleAlert />
              <AlertTitle>This server's HTTPS is set up outside dod</AlertTitle>
              <AlertDescription>
                <p>
                  It was installed without Caddy, so a proxy of your own (or a
                  tunnel) serves it. To manage domains and certificates here
                  instead, stop that proxy and run the installer again on the
                  server:
                </p>
              </AlertDescription>
            </Alert>
          )}
          {!domains.data.managed && (
            <CopyField label="installer command" value={INSTALL} />
          )}
        </>
      )}
    </div>
  )
}

/** Where things are reached now, and the console's certificate. */
function Status({ d }: { d: DomainsDto }) {
  const here = typeof window === "undefined" ? "" : window.location.origin
  const moved = d.https.state === "ready" && here !== d.public_url
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <Globe aria-hidden className="mr-2 inline size-4" />
          Reached at
        </CardTitle>
        <CardDescription>
          Invite links, <code className="font-mono">dod login</code> and the
          join command use these.
        </CardDescription>
      </CardHeader>
      <CardContent>
        {/* Announced as it changes while the certificate comes. */}
        <div role="status" className="flex flex-col gap-4">
          <dl className="grid gap-2 text-sm sm:grid-cols-4">
            <dt className="text-muted-foreground">Console</dt>
            <dd className="flex flex-wrap items-center gap-2 sm:col-span-3">
              <code className="font-mono">{d.public_url}</code>
              <HttpsBadge d={d} />
            </dd>
            <dt className="text-muted-foreground">Apps</dt>
            <dd className="sm:col-span-3">
              <code className="font-mono">
                {d.apps_url ?? "not set (deploys don't print an address)"}
              </code>
            </dd>
          </dl>
          {d.https.state === "waiting" && (
            <Alert>
              <LockKeyhole />
              <AlertTitle>
                Getting a certificate for {d.console_domain}
              </AlertTitle>
              <AlertDescription>
                <p>
                  Usually under a minute. Until it works, the console stays at
                  the server's IP over plain HTTP, and the server keeps trying.
                </p>
                {d.https.error && (
                  <p>
                    Last try: <span className="font-mono">{d.https.error}</span>
                  </p>
                )}
              </AlertDescription>
            </Alert>
          )}
          {moved && (
            <Alert>
              <CircleCheck />
              <AlertTitle>HTTPS works: the console has moved</AlertTitle>
              <AlertDescription>
                <p>
                  Open <a href={d.public_url}>{d.public_url}</a> and sign in
                  there. This address now sends people to it. On your computer,
                  run{" "}
                  <code className="font-mono">
                    dod login --api {d.public_url}
                  </code>{" "}
                  once.
                </p>
              </AlertDescription>
            </Alert>
          )}
        </div>
      </CardContent>
    </Card>
  )
}

function HttpsBadge({ d }: { d: DomainsDto }) {
  switch (d.https.state) {
    case "ready":
      return <Badge variant="outline">HTTPS</Badge>
    case "waiting":
      return <Badge variant="secondary">Getting certificate…</Badge>
    default:
      // No domain set here: the address itself says, which is HTTPS when
      // a proxy or tunnel of your own serves it.
      return d.public_url.startsWith("https://") ? (
        <Badge variant="outline">
          {d.managed ? "HTTPS" : "HTTPS, by your proxy"}
        </Badge>
      ) : (
        <Badge variant="secondary">Plain HTTP</Badge>
      )
  }
}

/** The domains, and the DNS records they need. */
function DomainsForm({ d }: { d: DomainsDto }) {
  const update = useUpdateDomains()
  const queryClient = useQueryClient()
  // Shown as typed, for the DNS records to add.
  const [consoleDomain, setConsoleDomain] = useState(d.console_domain ?? "")
  const [appsDomain, setAppsDomain] = useState(d.apps_domain ?? "")

  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget)
    update.mutate(
      {
        data: {
          console_domain: String(form.get("console_domain") ?? ""),
          apps_domain: String(form.get("apps_domain") ?? ""),
          email: String(form.get("email") ?? ""),
        },
      },
      {
        onSuccess: (data) =>
          queryClient.setQueryData(getGetDomainsQueryKey(), data),
      }
    )
  }

  const apps = appsDomain.trim().replace(/^\*\./, "").toLowerCase()
  const consoleName = consoleDomain.trim().toLowerCase()
  const ip = d.public_ip ?? "this server's IP"

  return (
    <Card>
      <CardHeader>
        <CardTitle id="domains-title">Your domains</CardTitle>
        <CardDescription>
          First add the DNS records below at your DNS provider, then save. Each
          name is checked: it must already point at this server.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <form
          onSubmit={submit}
          aria-labelledby="domains-title"
          className="flex flex-col gap-6"
        >
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor="console-domain">Console domain</FieldLabel>
              <FieldDescription id="console-domain-hint">
                Where people sign in, like deploy.example.com. Empty: only at
                the server's IP.
              </FieldDescription>
              <Input
                id="console-domain"
                name="console_domain"
                font="mono"
                inputMode="url"
                autoComplete="off"
                autoCapitalize="none"
                autoCorrect="off"
                spellCheck={false}
                maxLength={253}
                aria-describedby="console-domain-hint"
                value={consoleDomain}
                onChange={(e) => setConsoleDomain(e.target.value)}
              />
            </Field>
            <Field>
              <FieldLabel htmlFor="apps-domain">Apps domain</FieldLabel>
              <FieldDescription id="apps-domain-hint">
                Like example.com: each app is at &lt;app&gt;.example.com, with a
                certificate got the first time someone visits it.
              </FieldDescription>
              <Input
                id="apps-domain"
                name="apps_domain"
                font="mono"
                inputMode="url"
                autoComplete="off"
                autoCapitalize="none"
                autoCorrect="off"
                spellCheck={false}
                maxLength={253}
                aria-describedby="apps-domain-hint"
                value={appsDomain}
                onChange={(e) => setAppsDomain(e.target.value)}
              />
            </Field>
            <Field>
              <FieldLabel htmlFor="acme-email">
                Email for certificate notices
              </FieldLabel>
              <FieldDescription id="acme-email-hint">
                Optional. Let's Encrypt writes if a certificate can't be
                renewed.
              </FieldDescription>
              <Input
                id="acme-email"
                name="email"
                type="email"
                autoComplete="email"
                defaultValue={d.email ?? ""}
                aria-describedby="acme-email-hint"
              />
            </Field>
          </FieldGroup>

          {(consoleName || apps) && (
            <Table>
              <TableCaption>
                DNS records to add. Changes can take a few minutes to reach
                everyone.
              </TableCaption>
              <TableHeader>
                <TableRow>
                  <TableHead>Type</TableHead>
                  <TableHead>Name</TableHead>
                  <TableHead>Points to</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {consoleName && (
                  <TableRow>
                    <TableCell>A</TableCell>
                    <TableCell>
                      <code className="font-mono">{consoleName}</code>
                    </TableCell>
                    <TableCell>
                      <code className="font-mono">{ip}</code>
                    </TableCell>
                  </TableRow>
                )}
                {apps && (
                  <TableRow>
                    <TableCell>A</TableCell>
                    <TableCell>
                      <code className="font-mono">*.{apps}</code>
                    </TableCell>
                    <TableCell>
                      <code className="font-mono">{ip}</code>
                    </TableCell>
                  </TableRow>
                )}
              </TableBody>
            </Table>
          )}

          {/* The server's answer, announced when it comes. */}
          <div aria-live="polite">
            {update.isError && <ApiErrorAlert error={update.error} />}
            {update.isSuccess && (
              <Alert>
                <CircleCheck />
                <AlertDescription>
                  Saved.{" "}
                  {update.data.https.state === "waiting"
                    ? "Getting the console's certificate now."
                    : "Caddy has the new settings."}
                </AlertDescription>
              </Alert>
            )}
          </div>

          <Button type="submit" className="w-fit" disabled={update.isPending}>
            {update.isPending ? "Checking and saving…" : "Save domains"}
          </Button>
        </form>
      </CardContent>
    </Card>
  )
}
