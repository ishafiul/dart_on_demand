import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { useListVersions, useRollback } from "@workspace/api/endpoints/apps"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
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
import { Field, FieldDescription, FieldLabel } from "@workspace/ui/components/field"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@workspace/ui/components/select"

import { ago } from "@/lib/format"
import { sourceText } from "@/lib/source"

/** Make an earlier version live, after asking which one. */
export function RollbackDialog({
  app,
  version,
  trigger,
  onDone,
}: {
  app: string
  /** Preselected version; default the newest one that isn't live. */
  version?: string
  trigger: React.ReactNode
  onDone?: (version: string) => void
}) {
  const [open, setOpen] = useState(false)
  const versions = useListVersions(app, { query: { enabled: open } })
  const rollback = useRollback()
  const queryClient = useQueryClient()
  const choices = (versions.data ?? []).filter((v) => !v.live)
  const [picked, setPicked] = useState<string | undefined>(version)
  const target = picked ?? choices[0]?.version
  const chosen = choices.find((v) => v.version === target)

  const confirm = () => {
    if (!target) return
    rollback.mutate(
      { name: app, data: { version: target } },
      {
        onSuccess: (r) => {
          void queryClient.invalidateQueries()
          setOpen(false)
          onDone?.(r.version)
        },
      }
    )
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        setOpen(o)
        if (o) setPicked(version)
        rollback.reset()
      }}
    >
      <DialogTrigger asChild>{trigger}</DialogTrigger>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Roll back to an earlier version?</DialogTitle>
          <DialogDescription>
            The version you pick takes over once requests in flight finish.
            You can roll forward again from Versions.
          </DialogDescription>
        </DialogHeader>
        {rollback.isError && (
          <Alert variant="destructive">
            <AlertDescription>{rollback.error.message}</AlertDescription>
          </Alert>
        )}
        <Field>
          <FieldLabel htmlFor="version">Version</FieldLabel>
          <Select value={target} onValueChange={setPicked} disabled={choices.length === 0}>
            <SelectTrigger id="version">
              <SelectValue
                placeholder={versions.isPending ? "Loading…" : "No earlier versions"}
              />
            </SelectTrigger>
            <SelectContent>
              {choices.map((v) => (
                <SelectItem key={v.version} value={v.version}>
                  {v.version} · {ago(v.deployed_at)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          {sourceText(chosen?.source) && (
            <FieldDescription>{sourceText(chosen?.source)}</FieldDescription>
          )}
        </Field>
        <DialogFooter>
          <Button variant="outline" onClick={() => setOpen(false)}>
            Cancel
          </Button>
          <Button onClick={confirm} disabled={!target || rollback.isPending}>
            {rollback.isPending ? "Rolling back…" : "Roll back"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
