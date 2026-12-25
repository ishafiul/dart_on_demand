import * as React from "react"
import { cva, type VariantProps } from "class-variance-authority"
import { cn } from "cn"

/** An app's run state: a dot and a short label, at a fixed width so a
 * changing label never moves what's next to it. */
const statusVariants = cva(
  "inline-flex h-6 shrink-0 items-center justify-center gap-1.5 rounded-full border bg-secondary px-2.5 text-xs font-semibold whitespace-nowrap tabular-nums transition-colors before:size-1.5 before:rounded-full before:bg-current",
  {
    variants: {
      state: {
        asleep: "text-muted-foreground",
        starting: "text-warning",
        running: "text-success",
        draining: "text-warning",
        failing: "text-destructive",
      },
      size: {
        default: "min-w-24",
        sm: "h-5 min-w-19 px-2 text-[11px] before:size-1.5",
      },
    },
    defaultVariants: { state: "asleep", size: "default" },
  }
)

function Status({
  className,
  state,
  size,
  ...props
}: React.ComponentProps<"span"> & VariantProps<typeof statusVariants>) {
  return (
    <span
      data-slot="status"
      data-state={state}
      className={cn(statusVariants({ state, size }), className)}
      {...props}
    />
  )
}

export { Status, statusVariants }
