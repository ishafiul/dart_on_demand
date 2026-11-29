import * as React from "react"
import { cn } from "cn"
import { Progress as ProgressPrimitive } from "radix-ui"

function Progress({
  className,
  value,
  ...props
}: React.ComponentProps<typeof ProgressPrimitive.Root>) {
  return (
    <ProgressPrimitive.Root
      data-slot="progress"
      className={cn(
        "relative flex h-1 w-full items-center overflow-x-hidden rounded-full bg-muted",
        className
      )}
      {...props}
    >
      <ProgressPrimitive.Indicator
        data-slot="progress-indicator"
        className="size-full flex-1 origin-left scale-x-(--progress) bg-primary transition-transform duration-200"
        // The fill scales from the left; the lint allows custom properties.
        style={{ "--progress": (value || 0) / 100 } as React.CSSProperties}
      />
    </ProgressPrimitive.Root>
  )
}

export { Progress }
