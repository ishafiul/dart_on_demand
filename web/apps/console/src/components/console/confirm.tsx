import { useState } from "react"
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

import { ApiErrorAlert } from "@/components/api-error"

/** Asks before doing something. Stays open until it's done, so a failure
 * shows where it was asked for. */
export function Confirm({
  trigger,
  action,
  title,
  text,
  pending,
  error,
  reset,
  run,
}: {
  /** The button that opens it. */
  trigger: React.ReactNode
  /** What the button that does it says. */
  action: string
  title: string
  text: string
  pending: boolean
  error: unknown
  reset: () => void
  run: (done: () => void) => void
}) {
  const [open, setOpen] = useState(false)
  return (
    <AlertDialog
      open={open}
      onOpenChange={(o) => {
        setOpen(o)
        reset()
      }}
    >
      <AlertDialogTrigger asChild>{trigger}</AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{title}</AlertDialogTitle>
          <AlertDialogDescription>{text}</AlertDialogDescription>
        </AlertDialogHeader>
        {error != null && <ApiErrorAlert error={error} />}
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            disabled={pending}
            onClick={(e) => {
              e.preventDefault()
              run(() => setOpen(false))
            }}
          >
            {pending ? "One moment…" : action}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
