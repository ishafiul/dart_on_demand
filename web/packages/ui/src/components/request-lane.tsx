import * as React from "react"
import { cn } from "cn"

/** A dashed lane that a request dot crosses each time `pulse` changes. */
function RequestLane({
  className,
  pulse,
  ...props
}: React.ComponentProps<"div"> & { pulse: number }) {
  return (
    <div
      data-slot="request-lane"
      aria-hidden="true"
      className={cn(
        "@container relative h-px w-full bg-[repeating-linear-gradient(90deg,var(--border)_0_4px,transparent_4px_8px)]",
        className
      )}
      {...props}
    >
      {pulse > 0 && (
        <span
          key={pulse}
          className="absolute -top-[3px] left-0 size-[7px] animate-request rounded-full bg-foreground opacity-0"
        />
      )}
    </div>
  )
}

export { RequestLane }
