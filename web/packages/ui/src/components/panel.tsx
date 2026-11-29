import * as React from "react"
import { cn } from "cn"

/** A window-like frame for live views: a header bar, rows of stats,
 * content (often a Terminal) and a footer line. */
function Panel({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="panel"
      className={cn(
        "overflow-hidden rounded-2xl border bg-card text-sm text-card-foreground shadow-[0_30px_60px_-40px_oklch(0_0_0/0.45)]",
        className
      )}
      {...props}
    />
  )
}

function PanelHeader({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="panel-header"
      className={cn(
        "flex h-13 items-center gap-3 border-b pr-3 pl-4 *:data-[slot=panel-action]:ml-auto",
        className
      )}
      {...props}
    />
  )
}

function PanelTitle({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="panel-title"
      className={cn("font-semibold", className)}
      {...props}
    />
  )
}

function PanelAction({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="panel-action"
      className={cn("flex items-center gap-3", className)}
      {...props}
    />
  )
}

function PanelFooter({
  className,
  size = "default",
  ...props
}: React.ComponentProps<"div"> & { size?: "default" | "sm" }) {
  return (
    <div
      data-slot="panel-footer"
      data-size={size}
      className={cn(
        "flex h-12 items-center justify-between border-t px-4 text-muted-foreground data-[size=sm]:h-10 data-[size=sm]:text-xs",
        className
      )}
      {...props}
    />
  )
}

/** Stats in a row, divided by hairlines; two per row on small screens. */
function PanelStats({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="panel-stats"
      className={cn(
        "grid grid-cols-2 gap-px border-b bg-border sm:grid-cols-4",
        className
      )}
      {...props}
    />
  )
}

function PanelStat({
  className,
  label,
  children,
  ...props
}: React.ComponentProps<"div"> & { label: React.ReactNode }) {
  return (
    <div
      data-slot="panel-stat"
      className={cn(
        "flex h-24 min-w-0 flex-col gap-1.5 bg-card px-4 py-3.5",
        className
      )}
      {...props}
    >
      <span className="text-xs text-muted-foreground">{label}</span>
      {children}
    </div>
  )
}

/** A stat's figure: monospaced digits, so a changing number keeps its width. */
function PanelValue({
  className,
  tone = "default",
  ...props
}: React.ComponentProps<"span"> & {
  tone?: "default" | "success" | "warning"
}) {
  return (
    <span
      data-slot="panel-value"
      data-tone={tone}
      className={cn(
        "h-7 font-mono text-xl leading-7 font-semibold tracking-tight whitespace-nowrap tabular-nums transition-colors data-[tone=success]:text-success data-[tone=warning]:text-warning",
        className
      )}
      {...props}
    />
  )
}

export {
  Panel,
  PanelHeader,
  PanelTitle,
  PanelAction,
  PanelFooter,
  PanelStats,
  PanelStat,
  PanelValue,
}
