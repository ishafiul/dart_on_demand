import { useEffect, useId, useRef, useState } from "react"
import { Button } from "@workspace/ui/components/button"
import { Input } from "@workspace/ui/components/input"
import { Check, Copy } from "lucide-react"

/**
 * A read-only value (a link, a token) with a button that copies it. The
 * result is announced and shown in the same status element, success or not.
 */
export function CopyField({ value, label }: { value: string; label: string }) {
  const id = useId()
  const [state, setState] = useState<"idle" | "copied" | "failed">("idle")
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  useEffect(() => () => clearTimeout(timer.current), [])

  const copy = async () => {
    clearTimeout(timer.current)
    try {
      await navigator.clipboard.writeText(value)
      setState("copied")
    } catch {
      // No clipboard outside HTTPS or localhost, or permission denied.
      setState("failed")
    }
    timer.current = setTimeout(() => setState("idle"), 2000)
  }

  return (
    <div className="flex flex-col gap-1">
      <div className="flex gap-2">
        <Input
          id={id}
          font="mono"
          readOnly
          value={value}
          aria-label={label}
          onFocus={(e) => e.currentTarget.select()}
        />
        <Button type="button" variant="outline" onClick={() => void copy()} aria-label={`Copy ${label}`}>
          {state === "copied" ? <Check aria-hidden /> : <Copy aria-hidden />}
          Copy
        </Button>
      </div>
      <p role="status" className="min-h-4 text-xs text-muted-foreground">
        {state === "copied"
          ? "Copied"
          : state === "failed"
            ? "Copy failed: select the text and copy it yourself"
            : ""}
      </p>
    </div>
  )
}
