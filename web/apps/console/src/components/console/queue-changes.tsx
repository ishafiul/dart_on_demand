import { useId, useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import {
  useChangeQueue,
  useDeleteMessages,
  useRetryMessages,
  useSendMessage,
} from "@workspace/api/endpoints/queues"
import type { AppQueue } from "@workspace/api/model"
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
import { Pause, Play, Plus } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { queueTitle } from "@/components/console/resource-cells"

interface Of {
  app: string
  queue: AppQueue
}

const LONGEST_DELAY = 7 * 24 * 3600

export function SendMessage({ app, queue }: Of) {
  const id = useId()
  const [open, setOpen] = useState(false)
  const send = useSendMessage()
  const queryClient = useQueryClient()
  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget)
    const data = {
      body: String(form.get("body")),
      delay: Number(form.get("delay")),
    }
    send.mutate(
      { name: app, id: queue.id, data },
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
        send.reset()
      }}
    >
      <DialogTrigger asChild>
        <Button size="sm">
          <Plus /> Send a message
        </Button>
      </DialogTrigger>
      <DialogContent>
        <form onSubmit={submit} className="flex min-w-0 flex-col gap-4">
          <DialogHeader>
            <DialogTitle>Send a message to {queueTitle(queue)}</DialogTitle>
            <DialogDescription>
              The app handles it like one of its own. It counts for the month.
            </DialogDescription>
          </DialogHeader>
          {send.isError && <ApiErrorAlert error={send.error} />}
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor={`${id}-body`}>Message</FieldLabel>
              <Textarea
                id={`${id}-body`}
                name="body"
                className="max-h-80 overflow-auto"
                required
                spellCheck={false}
                aria-describedby={`${id}-body-hint`}
              />
              <FieldDescription id={`${id}-body-hint`}>
                JSON, such as {`{"to": "ada@example.com"}`}
              </FieldDescription>
            </Field>
            <Field>
              <FieldLabel htmlFor={`${id}-delay`}>Delay in seconds</FieldLabel>
              <Input
                id={`${id}-delay`}
                name="delay"
                type="number"
                min={0}
                max={LONGEST_DELAY}
                defaultValue={0}
                required
              />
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
            <Button type="submit" disabled={send.isPending}>
              {send.isPending ? "Sending…" : "Send"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

export function PauseQueue({ app, queue }: Of) {
  const change = useChangeQueue()
  const queryClient = useQueryClient()
  return (
    <>
      <Button
        variant="outline"
        size="sm"
        disabled={change.isPending}
        onClick={() =>
          change.mutate(
            { name: app, id: queue.id, data: { paused: !queue.paused } },
            { onSuccess: () => queryClient.invalidateQueries() }
          )
        }
      >
        {queue.paused ? <Play /> : <Pause />}
        {queue.paused ? "Resume" : "Pause"}
      </Button>
      {change.isError && (
        <div className="order-last w-full">
          <ApiErrorAlert error={change.error} />
        </div>
      )}
    </>
  )
}

/** Tries one message again now, or with no `id` every dead letter. */
export function RetryMessages({
  app,
  queue,
  id,
  onDone,
}: Of & { id?: string; onDone?: () => void }) {
  const retry = useRetryMessages()
  const queryClient = useQueryClient()
  return (
    <>
      <Button
        variant="outline"
        size="sm"
        disabled={retry.isPending}
        onClick={() =>
          retry.mutate(
            { name: app, id: queue.id, data: which(id) },
            {
              onSuccess: ({ changed }) => {
                void queryClient.invalidateQueries()
                if (changed > 0) onDone?.()
              },
            }
          )
        }
      >
        {retry.isPending
          ? "Retrying…"
          : id
            ? "Retry now"
            : "Retry dead letters"}
      </Button>
      {retry.isError && (
        <div className="order-last w-full">
          <ApiErrorAlert error={retry.error} />
        </div>
      )}
      {retry.data?.changed === 0 && <NoneChanged />}
    </>
  )
}

/** Deletes one message, or with no `id` all of them. */
export function DeleteMessages({
  app,
  queue,
  id,
  onDone,
}: Of & { id?: string; onDone?: () => void }) {
  const [open, setOpen] = useState(false)
  const remove = useDeleteMessages()
  const queryClient = useQueryClient()
  return (
    <AlertDialog
      open={open}
      onOpenChange={(o) => {
        setOpen(o)
        remove.reset()
      }}
    >
      <AlertDialogTrigger asChild>
        <Button variant="outline" size="sm">
          {id ? "Delete" : "Empty"}
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>
            {id ? "Delete this message?" : `Empty ${queueTitle(queue)}?`}
          </AlertDialogTitle>
          <AlertDialogDescription>
            {id
              ? "The app never handles it."
              : "Every message in it is deleted, also those due later. The app never handles them."}{" "}
            Messages it is handling right now are left alone.
          </AlertDialogDescription>
        </AlertDialogHeader>
        {remove.isError && <ApiErrorAlert error={remove.error} />}
        {remove.data?.changed === 0 && <NoneChanged />}
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <Button
            variant="destructive"
            disabled={remove.isPending}
            onClick={() =>
              remove.mutate(
                { name: app, id: queue.id, data: which(id) },
                {
                  onSuccess: ({ changed }) => {
                    void queryClient.invalidateQueries()
                    if (changed === 0) return
                    setOpen(false)
                    onDone?.()
                  },
                }
              )
            }
          >
            {remove.isPending ? "Deleting…" : id ? "Delete" : "Delete all"}
          </Button>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}

function which(id?: string) {
  return id ? { ids: [id], all: false } : { ids: [], all: true }
}

function NoneChanged() {
  return (
    <p role="status" className="text-sm text-muted-foreground">
      Nothing changed: handled since, or being handled right now.
    </p>
  )
}
