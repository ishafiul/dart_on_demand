import { useId, useState } from "react"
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
import { Field, FieldLabel } from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"

import { ApiErrorAlert } from "@/components/api-error"

/** Something that can't be undone, after typing the name of what it's for. */
export function ByName({
  name,
  size,
  action,
  title,
  text,
  pending,
  error,
  reset,
  run,
}: {
  name: string
  size?: "sm"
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
        <Button variant="outline" size={size}>
          {action}
        </Button>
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
            <FieldLabel htmlFor={id}>Type {name} to go on</FieldLabel>
            <Input
              id={id}
              autoComplete="off"
              value={typed}
              onChange={(e) => setTyped(e.target.value)}
            />
          </Field>
          {error != null && <ApiErrorAlert error={error} />}
          <DialogFooter>
            <Button type="submit" variant="destructive" disabled={typed !== name || pending}>
              {action}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
