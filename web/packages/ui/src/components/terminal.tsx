import * as React from "react"
import { cva, type VariantProps } from "class-variance-authority"
import { cn } from "cn"

/** A dark terminal or log view; it stays dark in both themes. Lines stack
 * from the bottom, and its height is fixed so new lines never move the page.
 * `log` scrolls and starts at its end: put the lines in one child, and the
 * browser keeps the newest in view until someone scrolls up. */
const terminalVariants = cva(
  "flex flex-col overflow-hidden bg-terminal px-4 py-3 font-mono text-xs leading-[22px] text-terminal-foreground",
  {
    variants: {
      size: {
        default: "h-72 justify-end contain-strict",
        sm: "h-44 justify-end contain-strict",
        log: "h-128 flex-col-reverse justify-start overflow-auto overscroll-contain rounded-xl border border-terminal-border",
        auto: "justify-start rounded-xl border border-terminal-border p-5 text-[13px] leading-relaxed",
      },
    },
    defaultVariants: { size: "default" },
  }
)

function Terminal({
  className,
  size,
  ...props
}: React.ComponentProps<"div"> & VariantProps<typeof terminalVariants>) {
  return (
    <div
      data-slot="terminal"
      className={cn(terminalVariants({ size }), className)}
      {...props}
    />
  )
}

/** A pane label inside a terminal area, such as "Live traffic". */
function TerminalLabel({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="terminal-label"
      className={cn(
        "bg-terminal px-4 pt-3.5 text-[11px] font-medium tracking-wider text-terminal-muted uppercase",
        className
      )}
      {...props}
    />
  )
}

const terminalLineVariants = cva(
  "flex min-h-[22px] shrink-0 gap-3.5 overflow-hidden whitespace-nowrap",
  {
    variants: {
      tone: {
        default: "",
        muted: "justify-center text-terminal-muted italic",
        info: "text-terminal-info",
      },
      wrap: {
        true: "wrap-anywhere whitespace-pre-wrap",
        false: "",
      },
    },
    defaultVariants: { tone: "default", wrap: false },
  }
)

function TerminalLine({
  className,
  tone,
  wrap,
  ...props
}: React.ComponentProps<"div"> & VariantProps<typeof terminalLineVariants>) {
  return (
    <div
      data-slot="terminal-line"
      className={cn(terminalLineVariants({ tone, wrap }), className)}
      {...props}
    />
  )
}

export { Terminal, TerminalLabel, TerminalLine, terminalVariants }
