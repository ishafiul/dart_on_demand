import * as React from "react"
import { cn } from "cn"

/** Modules left white around a QR code, so scanners find its edges. */
const QUIET = 4

/**
 * A QR code from its size in modules and an SVG path over the dark ones.
 * Always dark on white: many scanners can't read it the other way around.
 */
function QrCode({
  className,
  size,
  path,
  label,
  ...props
}: Omit<React.ComponentProps<"svg">, "path"> & { size: number; path: string; label: string }) {
  const side = size + 2 * QUIET
  return (
    <svg
      data-slot="qr-code"
      role="img"
      aria-label={label}
      viewBox={`${-QUIET} ${-QUIET} ${side} ${side}`}
      shapeRendering="crispEdges"
      className={cn("size-48 rounded-lg border bg-white", className)}
      {...props}
    >
      <path d={path} className="fill-black" />
    </svg>
  )
}

export { QrCode }
