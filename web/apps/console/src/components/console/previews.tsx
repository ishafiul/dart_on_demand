import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { Link, useNavigate } from "@tanstack/react-router"
import {
  useDeletePreview,
  usePromotePreview,
} from "@workspace/api/endpoints/previews"
import type { PreviewOf } from "@workspace/api/model"
import {
  Alert,
  AlertDescription,
  AlertTitle,
} from "@workspace/ui/components/alert"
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
import { FlaskConical } from "lucide-react"

import { fromNow } from "@/lib/format"

/** `Uses the app's env and KV stores · deleted in 7 days` */
export function previewText(p: {
  shared_data: boolean
  expires_at?: string | null
}) {
  const data = p.shared_data
    ? "Uses the app's env and KV stores"
    : "Has its own data"
  return p.expires_at
    ? `${data} · deleted ${fromNow(Date.parse(p.expires_at))}`
    : data
}

/** Says on a preview's own pages what it is, with what can be done to it. */
export function PreviewNotice({ of, live }: { of: PreviewOf; live: boolean }) {
  const navigate = useNavigate()
  const toApp = () =>
    navigate({ to: "/console/apps/$name/previews", params: { name: of.app } })
  return (
    <Alert>
      <FlaskConical />
      <AlertTitle>
        Preview {of.name} of{" "}
        <Link
          to="/console/apps/$name"
          params={{ name: of.app }}
          className="underline underline-offset-4"
        >
          {of.label}
        </Link>
      </AlertTitle>
      <AlertDescription>
        <p>{previewText(of)}. Its cron jobs don't run.</p>
        <div className="mt-2 flex flex-wrap gap-2">
          {live && (
            <PromotePreview
              app={of.app}
              label={of.label}
              preview={of.name}
              onDone={toApp}
            />
          )}
          <DeletePreview app={of.app} preview={of.name} onDone={toApp} />
        </div>
      </AlertDescription>
    </Alert>
  )
}

/** Make what a preview runs live for its app. */
export function PromotePreview({
  app,
  label,
  preview,
  onDone,
}: {
  app: string
  label: string
  preview: string
  onDone?: () => Promise<void>
}) {
  const promote = usePromotePreview()
  return (
    <Confirm
      button="Make live"
      title={`Make ${preview} live?`}
      text={`${label} gets the preview's version, without building it again. It keeps its own env and data, and you can roll back. The preview stays.`}
      pending={promote.isPending}
      error={promote.error}
      reset={promote.reset}
      run={(done) =>
        promote.mutate({ name: app, preview }, { onSuccess: done })
      }
      onDone={onDone}
    />
  )
}

export function DeletePreview({
  app,
  preview,
  onDone,
}: {
  app: string
  preview: string
  /** Leaves the preview's pages: nothing there can be loaded any more. */
  onDone?: () => Promise<void>
}) {
  const remove = useDeletePreview()
  return (
    <Confirm
      button="Delete"
      title={`Delete the preview ${preview}?`}
      text="Its address stops working, and its logs and what it stored are gone for good. The app isn't touched."
      pending={remove.isPending}
      error={remove.error}
      reset={remove.reset}
      run={(done) => remove.mutate({ name: app, preview }, { onSuccess: done })}
      onDone={onDone}
    />
  )
}

function Confirm({
  button,
  title,
  text,
  pending,
  error,
  reset,
  run,
  onDone,
}: {
  button: string
  title: string
  text: string
  pending: boolean
  error: { message: string } | null
  reset: () => void
  run: (done: () => void) => void
  onDone?: () => Promise<void>
}) {
  const [open, setOpen] = useState(false)
  const queryClient = useQueryClient()
  const done = async () => {
    setOpen(false)
    await onDone?.()
    void queryClient.invalidateQueries()
  }
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        setOpen(o)
        reset()
      }}
    >
      <DialogTrigger asChild>
        <Button variant="outline" size="sm">
          {button}
        </Button>
      </DialogTrigger>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{text}</DialogDescription>
        </DialogHeader>
        {error && (
          <Alert variant="destructive">
            <AlertDescription>{error.message}</AlertDescription>
          </Alert>
        )}
        <DialogFooter>
          <Button variant="outline" onClick={() => setOpen(false)}>
            Cancel
          </Button>
          <Button onClick={() => run(() => void done())} disabled={pending}>
            {pending ? "One moment…" : button}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
