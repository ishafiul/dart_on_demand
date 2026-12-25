import { useId, useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { createFileRoute, useNavigate } from "@tanstack/react-router"
import { useDeleteApp, useEraseData, useGetApp, useRemove } from "@workspace/api/endpoints/apps"
import { useChangeEnv, useListEnv } from "@workspace/api/endpoints/env"
import { Alert, AlertDescription, AlertTitle } from "@workspace/ui/components/alert"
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
import { CircleCheck, Lock, Plus, Undo2 } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { AppDomains } from "@/components/console/app-domains"
import { RollbackDialog } from "@/components/console/rollback-dialog"
import { ago } from "@/lib/format"

export const Route = createFileRoute("/console/apps/$name/settings")({
  component: Settings,
})

function Settings() {
  const { name } = Route.useParams()
  const app = useGetApp(name)
  const [rolledBack, setRolledBack] = useState<string>()
  return (
    <div className="flex flex-col gap-10">
      <Env />
      <AppDomains app={name} />
      <section className="flex flex-col gap-4">
        <h2 className="font-heading text-lg font-semibold">Live version</h2>
        {rolledBack && (
          <Alert>
            <CircleCheck />
            <AlertTitle>Rolled back</AlertTitle>
            <AlertDescription>
              Version {rolledBack} is live again. It took over once requests in flight finished.
            </AlertDescription>
          </Alert>
        )}
        <Card>
          <CardContent>
            <div className="flex flex-col gap-6">
              <Action
                title="Roll back"
                text="Make an earlier version live again. You can also roll forward."
              >
                <RollbackDialog
                  app={name}
                  onDone={setRolledBack}
                  trigger={
                    <Button variant="outline">
                      <Undo2 />
                      Roll back
                    </Button>
                  }
                />
              </Action>
              {app.data?.live && (
                <Action
                  title="Take offline"
                  text="Nodes stop serving the app. Its versions and data stay, so a roll back brings it back."
                >
                  <TakeOffline app={name} />
                </Action>
              )}
              {app.data && !app.data.live && (
                <Action
                  title="Delete data"
                  text="Delete everything the app stored: KV stores, durable objects and queues. Its versions stay."
                >
                  <DeleteData app={name} />
                </Action>
              )}
              {app.data && !app.data.live && (
                <Action
                  title="Delete app"
                  text="Delete the app for good, with its versions, secrets, logs and data. For owners of its team."
                >
                  <DeleteApp app={name} />
                </Action>
              )}
            </div>
          </CardContent>
        </Card>
      </section>
    </div>
  )
}

function Action({
  title,
  text,
  children,
}: {
  title: string
  text: string
  children: React.ReactNode
}) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-4">
      <div>
        <p className="font-medium">{title}</p>
        <p className="text-sm text-muted-foreground">{text}</p>
      </div>
      {children}
    </div>
  )
}

function Env() {
  const { name } = Route.useParams()
  const env = useListEnv(name)

  return (
    <section className="flex flex-col gap-4">
      <h2 className="font-heading text-lg font-semibold">Env variables and secrets</h2>
      <div className="flex flex-wrap items-start justify-between gap-4">
        <p className="max-w-xl text-sm text-muted-foreground">
          Values are encrypted and write-only: nobody can read them back here
          or in the CLI, only the running app gets them. Changing one restarts
          the app.
        </p>
        <SetVariable
          app={name}
          trigger={
            <Button>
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
              <code className="font-mono">dod env set NAME --app {name}</code>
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
                          app={name}
                          name={v.name}
                          trigger={
                            <Button variant="ghost" size="sm">
                              Replace
                            </Button>
                          }
                        />
                        <RemoveVariable app={name} name={v.name} />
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
  name,
  trigger,
}: {
  app: string
  name?: string
  trigger: React.ReactNode
}) {
  const [open, setOpen] = useState(false)
  const [key, setKey] = useState(name ?? "")
  const [value, setValue] = useState("")
  const change = useChangeEnv()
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
              {app} restarts with the new value in about 30 ms.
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
              {change.isPending ? "Saving…" : "Save and restart"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function RemoveVariable({ app, name }: { app: string; name: string }) {
  const change = useChangeEnv()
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
            {app} restarts without it. Its value can't be recovered.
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

function TakeOffline({ app }: { app: string }) {
  const remove = useRemove()
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  return (
    <AlertDialog>
      <AlertDialogTrigger asChild>
        <Button variant="outline">Take offline</Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Take {app} offline?</AlertDialogTitle>
          <AlertDialogDescription>
            Nodes stop serving it within a few seconds. Its versions and data
            stay, so a roll back brings it back.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            onClick={() =>
              remove.mutate(
                { name: app },
                {
                  onSuccess: () => {
                    void queryClient.invalidateQueries()
                    void navigate({ to: "/console/apps/$name", params: { name: app } })
                  },
                }
              )
            }
          >
            Take offline
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}

function DeleteData({ app }: { app: string }) {
  const erase = useEraseData()
  const queryClient = useQueryClient()
  return (
    <ByName
      app={app}
      action="Delete data"
      title={`Delete what ${app} stored?`}
      text="This deletes its KV stores, durable objects and queues for good. A roll back starts it with nothing stored."
      pending={erase.isPending}
      error={erase.error}
      reset={erase.reset}
      run={(done) =>
        erase.mutate(
          { name: app },
          {
            onSuccess: () => {
              void queryClient.invalidateQueries()
              done()
            },
          }
        )
      }
    />
  )
}

function DeleteApp({ app }: { app: string }) {
  const remove = useDeleteApp()
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  return (
    <ByName
      app={app}
      action="Delete app"
      title={`Delete ${app}?`}
      text="This deletes its versions, secrets, logs and everything it stored for good. Its address stops working, and a new deploy gets a new one."
      pending={remove.isPending}
      error={remove.error}
      reset={remove.reset}
      run={() =>
        remove.mutate(
          { name: app },
          {
            // Leave its pages first: nothing there can be loaded any more.
            onSuccess: async () => {
              await navigate({ to: "/console" })
              void queryClient.invalidateQueries()
            },
          }
        )
      }
    />
  )
}

/** Something that can't be undone, after typing the app's name. */
function ByName({
  app,
  action,
  title,
  text,
  pending,
  error,
  reset,
  run,
}: {
  app: string
  action: string
  title: string
  text: string
  pending: boolean
  error: unknown
  reset: () => void
  run: (done: () => void) => void
}) {
  const id = useId()
  const [open, setOpen] = useState(false)
  const [typed, setTyped] = useState("")
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        setOpen(o)
        setTyped("")
        reset()
      }}
    >
      <DialogTrigger asChild>
        <Button variant="outline">{action}</Button>
      </DialogTrigger>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{text}</DialogDescription>
        </DialogHeader>
        <form
          className="flex flex-col gap-4"
          onSubmit={(e) => {
            e.preventDefault()
            run(() => setOpen(false))
          }}
        >
          <Field>
            <FieldLabel htmlFor={id}>Type {app} to go on</FieldLabel>
            <Input
              id={id}
              autoComplete="off"
              value={typed}
              onChange={(e) => setTyped(e.target.value)}
            />
          </Field>
          {error != null && <ApiErrorAlert error={error} />}
          <DialogFooter>
            <Button type="submit" variant="destructive" disabled={typed !== app || pending}>
              {action}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
