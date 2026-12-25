import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { useChangeApp } from "@workspace/api/endpoints/apps"
import { useMe } from "@workspace/api/endpoints/users"
import type { AppDto } from "@workspace/api/model"
import { Button } from "@workspace/ui/components/button"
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
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@workspace/ui/components/select"

import { ApiErrorAlert } from "@/components/api-error"

export function RenameApp({ app }: { app: AppDto }) {
  const [open, setOpen] = useState(false)
  const change = useChangeApp()
  const queryClient = useQueryClient()
  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const label = String(new FormData(e.currentTarget).get("label") ?? "").trim()
    change.mutate(
      { name: app.name, data: { label } },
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
        change.reset()
      }}
    >
      <DialogTrigger asChild>
        <Button variant="outline">Rename</Button>
      </DialogTrigger>
      <DialogContent>
        <form onSubmit={submit} className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>Rename {app.label}</DialogTitle>
            <DialogDescription>
              Its address stays. Deploy the project with{" "}
              <code className="font-mono">dod deploy --name &lt;new name&gt;</code> from then on, also
              in CI: the old name would make a new app.
            </DialogDescription>
          </DialogHeader>
          {change.isError && <ApiErrorAlert error={change.error} />}
          <Field>
            <FieldLabel htmlFor="app-label">Name</FieldLabel>
            <FieldDescription id="app-label-hint">Letters, digits, - and _. At most 64.</FieldDescription>
            <AppNameInput id="app-label" value={app.label} />
          </Field>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={change.isPending}>
              {change.isPending ? "Renaming…" : "Rename"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function AppNameInput({ id, value }: { id: string; value: string }) {
  return (
    <Input
      id={id}
      name="label"
      font="mono"
      required
      maxLength={64}
      pattern="[A-Za-z0-9_\-]+"
      aria-describedby={`${id}-hint`}
      spellCheck={false}
      autoComplete="off"
      defaultValue={value}
    />
  )
}

export function MoveApp({ app }: { app: AppDto }) {
  const [open, setOpen] = useState(false)
  const [team, setTeam] = useState("")
  const me = useMe()
  const change = useChangeApp()
  const queryClient = useQueryClient()
  const others = me.data?.teams.filter((t) => t.name !== app.team) ?? []
  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const label = String(new FormData(e.currentTarget).get("label") ?? "").trim()
    change.mutate(
      { name: app.name, data: { team, label } },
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
        setTeam("")
        change.reset()
      }}
    >
      <DialogTrigger asChild>
        <Button variant="outline">Move to another team</Button>
      </DialogTrigger>
      <DialogContent>
        <form onSubmit={submit} className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>Move {app.label} to another team</DialogTitle>
            <DialogDescription>
              It keeps its address, versions, secrets and data, and stays live. People who are only in{" "}
              {app.team} lose access to it; everyone in the new team gets it.
            </DialogDescription>
          </DialogHeader>
          {change.isError && <ApiErrorAlert error={change.error} />}
          {others.length === 0 ? (
            <p className="text-sm">You aren&apos;t in another team. Create one on the Teams page first.</p>
          ) : (
            <FieldGroup>
              <Field>
                <FieldLabel htmlFor="move-team">Team</FieldLabel>
                <Select value={team} onValueChange={setTeam}>
                  <SelectTrigger id="move-team">
                    <SelectValue placeholder="Pick a team" />
                  </SelectTrigger>
                  <SelectContent>
                    {others.map((t) => (
                      <SelectItem key={t.name} value={t.name}>
                        {t.name}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </Field>
              <Field>
                <FieldLabel htmlFor="move-label">Name there</FieldLabel>
                <FieldDescription id="move-label-hint">
                  Change it if that team has an app of this name.
                </FieldDescription>
                <AppNameInput id="move-label" value={app.label} />
              </Field>
            </FieldGroup>
          )}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={change.isPending || team === ""}>
              {change.isPending ? "Moving…" : "Move app"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
