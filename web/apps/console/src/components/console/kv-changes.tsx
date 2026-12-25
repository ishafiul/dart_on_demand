import { useId, useRef, useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { kvEntries, useKvDelete, useKvSet } from "@workspace/api/endpoints/kv"
import type { KvEntry, KvValue } from "@workspace/api/model"
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@workspace/ui/components/alert-dialog"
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
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
import { Textarea } from "@workspace/ui/components/textarea"
import { Download, Plus, Upload } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { count, counted } from "@/lib/format"
import { toLines, toLocalInput, toParts } from "@/lib/kv-file"

interface Store {
  app: string
  binding: string
}

/** Adds a key, or with `value` changes that one. */
export function SetKey({ app, binding, value }: Store & { value?: KvValue }) {
  const id = useId()
  const [open, setOpen] = useState(false)
  const set = useKvSet()
  const queryClient = useQueryClient()
  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget)
    const expires = String(form.get("expires"))
    const entry: KvEntry = {
      key: value?.key ?? String(form.get("key")),
      // A form sends line breaks as CRLF; the value is what was typed.
      value: String(form.get("value")).replaceAll("\r\n", "\n"),
      expires_at: expires ? new Date(expires).getTime() : undefined,
    }
    set.mutate(
      { name: app, binding, data: { entries: [entry] } },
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
        set.reset()
      }}
    >
      <DialogTrigger asChild>
        {value ? (
          <Button variant="outline" size="sm">
            Edit
          </Button>
        ) : (
          <Button size="sm">
            <Plus /> Add key
          </Button>
        )}
      </DialogTrigger>
      <DialogContent>
        <form onSubmit={submit} className="flex min-w-0 flex-col gap-4">
          <DialogHeader>
            <DialogTitle>
              {value ? "Edit the value" : `Add a key to ${binding}`}
            </DialogTitle>
            <DialogDescription>
              {value ? (
                <span className="font-mono break-all">{value.key}</span>
              ) : (
                "A key that is there already gets the new value."
              )}{" "}
              Counts as a write of the app.
            </DialogDescription>
          </DialogHeader>
          {set.isError && <ApiErrorAlert error={set.error} />}
          <FieldGroup>
            {!value && (
              <Field>
                <FieldLabel htmlFor={`${id}-key`}>Key</FieldLabel>
                <Input
                  id={`${id}-key`}
                  name="key"
                  font="mono"
                  required
                  maxLength={512}
                  autoComplete="off"
                  spellCheck={false}
                />
              </Field>
            )}
            <Field>
              <FieldLabel htmlFor={`${id}-value`}>Value</FieldLabel>
              <Textarea
                id={`${id}-value`}
                name="value"
                className="max-h-80 overflow-auto"
                spellCheck={false}
                defaultValue={value?.text ?? ""}
              />
            </Field>
            <Field>
              <FieldLabel htmlFor={`${id}-expires`}>Expires</FieldLabel>
              <Input
                id={`${id}-expires`}
                name="expires"
                type="datetime-local"
                step={1}
                aria-describedby={`${id}-expires-hint`}
                defaultValue={
                  value?.expires_at ? toLocalInput(value.expires_at) : ""
                }
              />
              <FieldDescription id={`${id}-expires-hint`}>
                Empty: it never does.
              </FieldDescription>
            </Field>
          </FieldGroup>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              onClick={() => setOpen(false)}
            >
              Cancel
            </Button>
            <Button type="submit" disabled={set.isPending}>
              {set.isPending ? "Saving…" : "Save"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

export function DeleteKey({
  app,
  binding,
  keyName,
  onDeleted,
}: Store & { keyName: string; onDeleted: () => void }) {
  const remove = useKvDelete()
  const queryClient = useQueryClient()
  return (
    <AlertDialog onOpenChange={() => remove.reset()}>
      <AlertDialogTrigger asChild>
        <Button variant="outline" size="sm">
          Delete
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Delete this key?</AlertDialogTitle>
          <AlertDialogDescription>
            <span className="font-mono break-all">{keyName}</span> and its value
            are gone at once.
          </AlertDialogDescription>
        </AlertDialogHeader>
        {remove.isError && <ApiErrorAlert error={remove.error} />}
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <Button
            variant="destructive"
            disabled={remove.isPending}
            onClick={() =>
              remove.mutate(
                { name: app, binding, params: { key: keyName } },
                {
                  onSuccess: () => {
                    onDeleted()
                    void queryClient.invalidateQueries()
                  },
                }
              )
            }
          >
            {remove.isPending ? "Deleting…" : "Delete"}
          </Button>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}

/** Downloads a store's keys and values as a file `ImportKeys` takes. */
export function ExportKeys({ app, binding }: Store) {
  const [done, setDone] = useState<number>()
  const [error, setError] = useState<unknown>()
  const run = async () => {
    setError(undefined)
    setDone(0)
    try {
      const parts: string[] = []
      let cursor: string | undefined
      let n = 0
      do {
        const page = await kvEntries(app, binding, { cursor, limit: 1000 })
        parts.push(toLines(page.entries))
        n += page.entries.length
        setDone(n)
        cursor = page.cursor ?? undefined
      } while (cursor)
      const url = URL.createObjectURL(
        new Blob(parts, { type: "application/x-ndjson" })
      )
      const a = document.createElement("a")
      a.href = url
      a.download = `${app}-${binding}.jsonl`
      a.click()
      URL.revokeObjectURL(url)
    } catch (e) {
      setError(e)
    }
    setDone(undefined)
  }
  return (
    <>
      <Button
        variant="outline"
        size="sm"
        disabled={done != null}
        onClick={() => void run()}
      >
        <Download /> {done == null ? "Export" : `Exporting… ${count(done)}`}
      </Button>
      {error != null && <ApiErrorAlert error={error} />}
    </>
  )
}

export function ImportKeys({ app, binding }: Store) {
  const id = useId()
  const [open, setOpen] = useState(false)
  const [state, setState] = useState<{
    written: number
    running?: boolean
    done?: boolean
  }>()
  const [error, setError] = useState<unknown>()
  // Closing the dialog stops it before the next part.
  const run = useRef<AbortController>(undefined)
  const set = useKvSet()
  const queryClient = useQueryClient()
  const submit = async (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const file = new FormData(e.currentTarget).get("file") as File
    let written = 0
    const stop = new AbortController()
    run.current = stop
    setError(undefined)
    setState({ written, running: true })
    try {
      for (const entries of toParts(await file.text())) {
        if (stop.signal.aborted) return
        written += (
          await set.mutateAsync({ name: app, binding, data: { entries } })
        ).written
        setState({ written, running: true })
      }
      setState({ written, done: true })
    } catch (err) {
      setError(err)
      setState({ written })
    } finally {
      void queryClient.invalidateQueries()
    }
  }
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        run.current?.abort()
        setOpen(o)
        setState(undefined)
        setError(undefined)
      }}
    >
      <DialogTrigger asChild>
        <Button variant="outline" size="sm">
          <Upload /> Import
        </Button>
      </DialogTrigger>
      <DialogContent>
        <form onSubmit={(e) => void submit(e)} className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>Import keys into {binding}</DialogTitle>
            <DialogDescription>
              A file from Export: one key per line, as JSON. Keys that are there
              already get the new value, others stay. Each counts as a write of
              the app.
            </DialogDescription>
          </DialogHeader>
          {error != null && <ApiErrorAlert error={error} />}
          <Field>
            <FieldLabel htmlFor={id}>File</FieldLabel>
            <Input
              id={id}
              name="file"
              type="file"
              accept=".jsonl,.ndjson,.json,.txt"
              required
            />
          </Field>
          <p role="status" className="text-sm text-muted-foreground">
            {state &&
              `${counted(state.written, "key")} written${state.running ? "…" : "."}`}
          </p>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              onClick={() => setOpen(false)}
            >
              {state?.done ? "Close" : "Cancel"}
            </Button>
            <Button type="submit" disabled={state?.running}>
              {state?.running ? "Importing…" : "Import"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
