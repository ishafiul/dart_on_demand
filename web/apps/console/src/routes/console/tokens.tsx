import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { createFileRoute } from "@tanstack/react-router"
import { useListApps } from "@workspace/api/endpoints/apps"
import { useListTeams } from "@workspace/api/endpoints/teams"
import {
  useCreateToken,
  useListTokens,
  useRevokeToken,
} from "@workspace/api/endpoints/tokens"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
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
import { Checkbox } from "@workspace/ui/components/checkbox"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@workspace/ui/components/dialog"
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
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectTrigger,
  SelectValue,
} from "@workspace/ui/components/select"
import { Skeleton } from "@workspace/ui/components/skeleton"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@workspace/ui/components/table"
import { Plus } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { ago } from "@/lib/format"

export const Route = createFileRoute("/console/tokens")({
  head: () => ({ meta: [{ title: "Tokens · Dart on Demand" }] }),
  component: Tokens,
})

const SCOPES = [
  { scope: "apps:read", label: "See apps, versions and history" },
  {
    scope: "data:read",
    label: "Read what apps store (keys, queue messages), their request logs and output",
  },
  { scope: "data:write", label: "Change what apps store, and run or pause their cron jobs" },
  { scope: "apps:deploy", label: "Deploy, roll back and take apps offline" },
  { scope: "env:write", label: "Set and remove env variables" },
] as const

function Tokens() {
  const tokens = useListTokens()

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-wrap items-start justify-between gap-4">
        <div>
          <h1 className="font-heading text-2xl font-semibold">Tokens</h1>
          <p className="text-muted-foreground">
            Each machine and CI job gets its own token. Only a hash is stored.
          </p>
        </div>
        <NewToken />
      </div>
      {tokens.isPending ? (
        <Skeleton className="h-24 w-full" />
      ) : tokens.isError ? (
        <ApiErrorAlert error={tokens.error} />
      ) : tokens.data.length === 0 ? (
        <Card>
          <CardContent>
            <p className="text-sm text-muted-foreground">
              No tokens yet. <code className="font-mono">dod login</code> makes
              one for your computer.
            </p>
          </CardContent>
        </Card>
      ) : (
        <Card>
          <CardContent>
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Name</TableHead>
                  <TableHead>Permissions</TableHead>
                  <TableHead>Last used</TableHead>
                  <TableHead>Expires</TableHead>
                  <TableHead />
                </TableRow>
              </TableHeader>
              <TableBody>
                {tokens.data.map((t) => (
                  <TableRow key={t.id}>
                    <TableCell>
                      <p className="font-medium">{t.name}</p>
                      <code className="font-mono text-xs text-muted-foreground">
                        {t.prefix}…
                      </code>
                      {t.parent_id != null && (
                        <p className="text-xs text-muted-foreground">
                          Made with{" "}
                          {tokens.data.find((p) => p.id === t.parent_id)?.name ?? "another token"}
                        </p>
                      )}
                    </TableCell>
                    <TableCell>
                      <div className="flex flex-wrap gap-1">
                        {t.scopes.map((s) => (
                          <Badge key={s} variant="outline">
                            {s}
                          </Badge>
                        ))}
                      </div>
                      {(t.app ?? t.team) && (
                        <p className="mt-1 text-xs text-muted-foreground">
                          Only {t.app ? `the app ${t.app}` : `the team ${t.team}`}
                        </p>
                      )}
                    </TableCell>
                    <TableCell>
                      <span className="text-muted-foreground">
                        {t.last_used_at ? ago(t.last_used_at) : "Never"}
                      </span>
                    </TableCell>
                    <TableCell>
                      <span className="text-muted-foreground">
                        {t.expires_at ? ago(t.expires_at) : "Never"}
                      </span>
                    </TableCell>
                    <TableCell className="text-right">
                      <Revoke id={t.id} name={t.name} />
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </CardContent>
        </Card>
      )}
    </div>
  )
}

function NewToken() {
  const [open, setOpen] = useState(false)
  const [name, setName] = useState("")
  const [scopes, setScopes] = useState<Array<string>>(["apps:read", "apps:deploy"])
  const [days, setDays] = useState("90")
  // "all", "team:<name>" or "app:<id>".
  const [reach, setReach] = useState("all")
  const teams = useListTeams({ query: { enabled: open } })
  const listed = useListApps({ query: { enabled: open } })
  // A token for an app reaches its previews.
  const apps = (listed.data ?? []).filter((a) => !a.preview)
  const create = useCreateToken()
  const queryClient = useQueryClient()

  const submit = (e: React.FormEvent) => {
    e.preventDefault()
    create.mutate(
      {
        data: {
          name: name.trim(),
          scopes: scopes.join(" "),
          team: reach.startsWith("team:") ? reach.slice(5) : null,
          app: reach.startsWith("app:") ? reach.slice(4) : null,
          expires_in_days: days === "never" ? null : Number(days),
        },
      },
      { onSuccess: () => void queryClient.invalidateQueries() }
    )
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        setOpen(o)
        if (o) {
          setName("")
          setReach("all")
          create.reset()
        }
      }}
    >
      <DialogTrigger asChild>
        <Button>
          <Plus />
          New token
        </Button>
      </DialogTrigger>
      <DialogContent>
        {create.isSuccess ? (
          <>
            <DialogHeader>
              <DialogTitle>Copy your token now</DialogTitle>
              <DialogDescription>
                It's shown only once. Use it with{" "}
                <code className="font-mono">dod login --token</code> or as
                DOD_TOKEN in CI.
              </DialogDescription>
            </DialogHeader>
            <Input font="mono" readOnly value={create.data.token} />
            <DialogFooter>
              <Button
                variant="outline"
                onClick={() => void navigator.clipboard.writeText(create.data.token)}
              >
                Copy
              </Button>
              <Button onClick={() => setOpen(false)}>Done</Button>
            </DialogFooter>
          </>
        ) : (
          <form onSubmit={submit} className="flex flex-col gap-4">
            <DialogHeader>
              <DialogTitle>New token</DialogTitle>
              <DialogDescription>
                For a CI job or another machine. Give it only what it needs.
              </DialogDescription>
            </DialogHeader>
            {create.isError && (
              <Alert variant="destructive">
                <AlertDescription>{create.error.message}</AlertDescription>
              </Alert>
            )}
            <FieldGroup>
              <Field>
                <FieldLabel htmlFor="token-name">Name</FieldLabel>
                <Input
                  id="token-name"
                  required
                  placeholder="github-actions"
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                />
              </Field>
              <Field>
                <FieldLabel htmlFor="token-reach">For</FieldLabel>
                <Select value={reach} onValueChange={setReach}>
                  <SelectTrigger id="token-reach">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="all">All your teams' apps</SelectItem>
                    {teams.data && teams.data.length > 0 && (
                      <SelectGroup>
                        <SelectLabel>One team's apps</SelectLabel>
                        {teams.data.map((t) => (
                          <SelectItem key={t.name} value={`team:${t.name}`}>
                            {t.name}
                          </SelectItem>
                        ))}
                      </SelectGroup>
                    )}
                    {apps.length > 0 && (
                      <SelectGroup>
                        <SelectLabel>One app</SelectLabel>
                        {apps.map((a) => (
                          <SelectItem key={a.name} value={`app:${a.name}`}>
                            {a.name}
                          </SelectItem>
                        ))}
                      </SelectGroup>
                    )}
                  </SelectContent>
                </Select>
                {reach.startsWith("app:") && (
                  <FieldDescription>It can't make new apps.</FieldDescription>
                )}
              </Field>
              <FieldSet>
                <FieldLegend variant="label">Permissions</FieldLegend>
                {SCOPES.map((s) => (
                  <Field key={s.scope} orientation="horizontal">
                    <Checkbox
                      id={s.scope}
                      checked={scopes.includes(s.scope)}
                      onCheckedChange={(on) =>
                        setScopes((cur) =>
                          on ? [...cur, s.scope] : cur.filter((x) => x !== s.scope)
                        )
                      }
                    />
                    <FieldLabel htmlFor={s.scope}>
                      {s.label}
                    </FieldLabel>
                  </Field>
                ))}
              </FieldSet>
              <Field>
                <FieldLabel htmlFor="token-expires">Expires</FieldLabel>
                <Select value={days} onValueChange={setDays}>
                  <SelectTrigger id="token-expires">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="30">In 30 days</SelectItem>
                    <SelectItem value="90">In 90 days</SelectItem>
                    <SelectItem value="365">In a year</SelectItem>
                    <SelectItem value="never">Never</SelectItem>
                  </SelectContent>
                </Select>
                <FieldDescription>You can revoke it any time.</FieldDescription>
              </Field>
            </FieldGroup>
            <DialogFooter>
              <Button type="button" variant="outline" onClick={() => setOpen(false)}>
                Cancel
              </Button>
              <Button
                type="submit"
                disabled={create.isPending || name.trim() === "" || scopes.length === 0}
              >
                {create.isPending ? "Creating…" : "Create token"}
              </Button>
            </DialogFooter>
          </form>
        )}
      </DialogContent>
    </Dialog>
  )
}

function Revoke({ id, name }: { id: number; name: string }) {
  const revoke = useRevokeToken()
  const queryClient = useQueryClient()
  return (
    <AlertDialog>
      <AlertDialogTrigger asChild>
        <Button variant="ghost" size="sm">
          Revoke
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Revoke {name}?</AlertDialogTitle>
          <AlertDialogDescription>
            It stops working at once, and so do the tokens made with it.
            Anything using them has to sign in again.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            onClick={() =>
              revoke.mutate({ id }, { onSuccess: () => void queryClient.invalidateQueries() })
            }
          >
            Revoke
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
