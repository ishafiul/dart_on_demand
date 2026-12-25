import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { useChangeEnv, useChangePreviewEnv, useListEnv, useListPreviewEnv } from "@workspace/api/endpoints/env"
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
import { Button } from "@workspace/ui/components/button"
import { Card, CardContent } from "@workspace/ui/components/card"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@workspace/ui/components/dialog"
import { Field, FieldDescription, FieldGroup, FieldLabel } from "@workspace/ui/components/field"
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
import { Lock, Plus } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { ago } from "@/lib/format"

function useChange(previews: boolean) {
  const own = useChangeEnv()
  const theirs = useChangePreviewEnv()
  return previews ? theirs : own
}

/** An app's variables, or with `previews`, those its previews get. */
export function EnvVariables({ app, previews = false }: { app: string; previews?: boolean }) {
  const own = useListEnv(app, { query: { enabled: !previews } })
  const theirs = useListPreviewEnv(app, { query: { enabled: previews } })
  const env = previews ? theirs : own

  return (
    <section className="flex flex-col gap-4">
      <h2 className="font-heading text-lg font-semibold">
        {previews ? "Variables for previews" : "Env variables and secrets"}
      </h2>
      <div className="flex flex-wrap items-start justify-between gap-4">
        <p className="max-w-xl text-sm text-muted-foreground">
          {previews
            ? "What previews get instead of the app's own, like the address of a test database. One that shares the app's data gets these over the app's. A preview takes changes with its next deploy."
            : "Values are encrypted and write-only: nobody can read them back here or in the CLI, only the running app gets them. Changing one restarts the app."}
        </p>
        <SetVariable
          app={app}
          previews={previews}
          trigger={
            <Button variant={previews ? "outline" : "default"}>
              <Plus />
              Add variable
            </Button>
          }
        />
      </div>
      {env.isPending ? (
        <Skeleton className="h-24 w-full" />
      ) : env.isError ? (
        <ApiErrorAlert error={env.error} />
      ) : env.data.length === 0 ? (
        <Card>
          <CardContent>
            <p className="text-sm text-muted-foreground">
              No variables yet. Add one, or from a terminal:{" "}
              <code className="font-mono">
                dod env set NAME --app {app}
                {previews && " --previews"}
              </code>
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
                  <TableHead>Value</TableHead>
                  <TableHead>Changed</TableHead>
                  <TableHead />
                </TableRow>
              </TableHeader>
              <TableBody>
                {env.data.map((v) => (
                  <TableRow key={v.name}>
                    <TableCell>
                      <code className="font-mono">{v.name}</code>
                    </TableCell>
                    <TableCell>
                      <span className="flex items-center gap-1.5 text-muted-foreground">
                        <Lock className="size-3.5" />
                        <span className="font-mono">••••••••</span>
                      </span>
                    </TableCell>
                    <TableCell>
                      <span className="text-muted-foreground">
                        {ago(v.updated_at)}
                        {v.updated_by ? ` · ${v.updated_by}` : ""}
                      </span>
                    </TableCell>
                    <TableCell>
                      <div className="flex justify-end gap-1">
                        <SetVariable
                          app={app}
                          previews={previews}
                          name={v.name}
                          trigger={
                            <Button variant="ghost" size="sm">
                              Replace
                            </Button>
                          }
                        />
                        <RemoveVariable app={app} previews={previews} name={v.name} />
                      </div>
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </CardContent>
        </Card>
      )}
    </section>
  )
}

/** Add a variable, or replace one (`name` given). */
function SetVariable({
  app,
  previews,
  name,
  trigger,
}: {
  app: string
  previews: boolean
  name?: string
  trigger: React.ReactNode
}) {
  const [open, setOpen] = useState(false)
  const [key, setKey] = useState(name ?? "")
  const [value, setValue] = useState("")
  const change = useChange(previews)
  const queryClient = useQueryClient()

  const save = (e: React.FormEvent) => {
    e.preventDefault()
    change.mutate(
      { name: app, data: { set: { [key.trim()]: value } } },
      {
        onSuccess: () => {
          void queryClient.invalidateQueries()
          setOpen(false)
        },
      }
    )
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        setOpen(o)
        if (o) {
          setKey(name ?? "")
          setValue("")
          change.reset()
        }
      }}
    >
      <DialogTrigger asChild>{trigger}</DialogTrigger>
      <DialogContent>
        <form onSubmit={save} className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>{name ? `Replace ${name}` : "Add a variable"}</DialogTitle>
            <DialogDescription>
              {previews
                ? `Previews of ${app} get it with their next deploy.`
                : `${app} restarts with the new value in about 30 ms.`}
            </DialogDescription>
          </DialogHeader>
          {change.isError && (
            <Alert variant="destructive">
              <AlertDescription>{change.error.message}</AlertDescription>
            </Alert>
          )}
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor="env-name">Name</FieldLabel>
              <Input
                id="env-name"
                font="mono"
                required
                readOnly={Boolean(name)}
                pattern="[A-Za-z_][A-Za-z0-9_]*"
                value={key}
                onChange={(e) => setKey(e.target.value.toUpperCase())}
              />
            </Field>
            <Field>
              <FieldLabel htmlFor="env-value">Value</FieldLabel>
              <Input
                id="env-value"
                type="password"
                autoComplete="off"
                value={value}
                onChange={(e) => setValue(e.target.value)}
              />
              <FieldDescription>
                Hidden once it's saved. Only the running app can read it.
              </FieldDescription>
            </Field>
          </FieldGroup>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={change.isPending || key.trim() === ""}>
              {change.isPending ? "Saving…" : previews ? "Save" : "Save and restart"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function RemoveVariable({ app, previews, name }: { app: string; previews: boolean; name: string }) {
  const change = useChange(previews)
  const queryClient = useQueryClient()
  return (
    <AlertDialog>
      <AlertDialogTrigger asChild>
        <Button variant="ghost" size="sm">
          Remove
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Remove {name}?</AlertDialogTitle>
          <AlertDialogDescription>
            {previews ? `Previews of ${app} lose it with their next deploy.` : `${app} restarts without it.`} Its value can't be
            recovered.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            onClick={() =>
              change.mutate(
                { name: app, data: { unset: [name] } },
                { onSuccess: () => void queryClient.invalidateQueries() }
              )
            }
          >
            Remove
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
