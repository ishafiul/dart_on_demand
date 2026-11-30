import * as React from "react"
import { cva, type VariantProps } from "class-variance-authority"
import { cn } from "cn"

/**
 * Small explanatory diagrams in SVG: boxes, arrows, labels and numbered
 * steps placed by coordinates in a fixed viewBox. Colours come from the
 * theme, so they follow light and dark mode. On narrow screens the drawing
 * scrolls sideways instead of shrinking its text.
 *
 * Tones: `owner` (green, the thing in charge), `store` (blue, shared
 * storage), `bad` (red, refused or failed), `plain`, `dashed` (a group).
 */

const tones = {
  plain: "fill-muted-foreground",
  owner: "fill-success",
  store: "fill-info",
  bad: "fill-destructive",
  faint: "fill-muted-foreground",
} as const

type LineTone = keyof typeof tones

const headId = (tone: LineTone) => `diagram-head-${tone}`
const tailId = (tone: LineTone) => `diagram-tail-${tone}`

/** Arrowheads and start dots, one of each per tone, sized in drawing units
 * so they stay the same however thick the line is. */
function Markers() {
  return (
    <defs>
      {(Object.keys(tones) as Array<LineTone>).map((tone) => (
        <React.Fragment key={tone}>
          <marker
            id={headId(tone)}
            viewBox="0 0 12 12"
            refX="11"
            refY="6"
            markerWidth="11"
            markerHeight="11"
            markerUnits="userSpaceOnUse"
            orient="auto-start-reverse"
          >
            <path d="M0,1 L12,6 L0,11 L3,6 z" className={tones[tone]} />
          </marker>
          <marker
            id={tailId(tone)}
            viewBox="0 0 6 6"
            refX="3"
            refY="3"
            markerWidth="6"
            markerHeight="6"
            markerUnits="userSpaceOnUse"
          >
            <circle cx="3" cy="3" r="2.6" className={tones[tone]} />
          </marker>
        </React.Fragment>
      ))}
    </defs>
  )
}

function Diagram({
  width,
  height,
  label,
  caption,
  className,
  children,
}: {
  width: number
  height: number
  /** What the picture shows, for screen readers. */
  label: string
  caption?: React.ReactNode
  className?: string
  children: React.ReactNode
}) {
  return (
    <figure data-slot="diagram" className={cn("my-6", className)}>
      <div className="overflow-x-auto rounded-xl border bg-card p-4">
        <svg
          role="img"
          aria-label={label}
          viewBox={`0 0 ${width} ${height}`}
          className="h-auto w-full min-w-[560px] font-sans"
        >
          <Markers />
          {children}
        </svg>
      </div>
      {caption && (
        <figcaption className="mt-2 text-sm text-muted-foreground">
          {caption}
        </figcaption>
      )}
    </figure>
  )
}

const boxVariants = cva("stroke-[1.3]", {
  variants: {
    tone: {
      plain: "fill-background stroke-border",
      owner: "fill-success/10 stroke-success",
      store: "fill-info/10 stroke-info",
      bad: "fill-destructive/10 stroke-destructive",
      dashed: "fill-none stroke-border [stroke-dasharray:5_4]",
    },
  },
  defaultVariants: { tone: "plain" },
})

/** A box with an optional bold title and lines of smaller text. */
function DiagramBox({
  x,
  y,
  w,
  h,
  tone,
  title,
  lines = [],
  mono = false,
}: {
  x: number
  y: number
  w: number
  h: number
  title?: string
  lines?: Array<string>
  /** Lines in a monospace font, for file names and code. */
  mono?: boolean
} & VariantProps<typeof boxVariants>) {
  return (
    <g data-slot="diagram-box">
      <rect x={x} y={y} width={w} height={h} rx={8} className={boxVariants({ tone })} />
      {title && (
        <text x={x + 12} y={y + 20} className="fill-foreground text-[13px] font-semibold">
          {title}
        </text>
      )}
      {lines.map((line, i) => (
        <text
          key={i}
          x={x + 12}
          y={y + (title ? 38 : 19) + i * 16}
          className={
            mono
              ? "fill-foreground font-mono text-[11px]"
              : "fill-muted-foreground text-[11.5px]"
          }
        >
          {line}
        </text>
      ))}
    </g>
  )
}

const lineVariants = cva("fill-none stroke-[1.8] [stroke-linecap:round]", {
  variants: {
    tone: {
      plain: "stroke-muted-foreground",
      owner: "stroke-success",
      store: "stroke-info",
      bad: "stroke-destructive",
      faint: "stroke-border",
    },
    dashed: { true: "[stroke-dasharray:4_3]", false: "" },
  },
  defaultVariants: { tone: "plain", dashed: false },
})

/**
 * A path (`d`, SVG path syntax) from a dot to an arrowhead. `head={false}`
 * draws a plain line (a divider, a moment on a timeline). `faint` lines are
 * axes: an arrowhead, no dot.
 */
// Markers are set with CSS, not the `markerEnd` prop: the page's runtime
// writes SVG props as they're spelled, and SVG only knows `marker-end`.
const markerClass = {
  plain: "[marker-start:url(#diagram-tail-plain)] [marker-end:url(#diagram-head-plain)]",
  owner: "[marker-start:url(#diagram-tail-owner)] [marker-end:url(#diagram-head-owner)]",
  store: "[marker-start:url(#diagram-tail-store)] [marker-end:url(#diagram-head-store)]",
  bad: "[marker-start:url(#diagram-tail-bad)] [marker-end:url(#diagram-head-bad)]",
  faint: "[marker-end:url(#diagram-head-faint)]",
} as const

function DiagramArrow({
  d,
  tone = "plain",
  dashed = false,
  head = true,
}: {
  d: string
  head?: boolean
} & VariantProps<typeof lineVariants>) {
  const t: LineTone = tone ?? "plain"
  return (
    <path
      data-slot="diagram-arrow"
      d={d}
      className={cn(lineVariants({ tone, dashed }), head && markerClass[t])}
    />
  )
}

const textVariants = cva("text-[11.5px]", {
  variants: {
    tone: {
      muted: "fill-muted-foreground",
      strong: "fill-foreground font-semibold",
      owner: "fill-success",
      store: "fill-info",
      bad: "fill-destructive",
      code: "fill-foreground font-mono",
    },
  },
  defaultVariants: { tone: "muted" },
})

function DiagramText({
  x,
  y,
  tone,
  children,
}: {
  x: number
  y: number
  children: React.ReactNode
} & VariantProps<typeof textVariants>) {
  return (
    <text data-slot="diagram-text" x={x} y={y} className={textVariants({ tone })}>
      {children}
    </text>
  )
}

/** A dot on a timeline. */
function DiagramDot({ x, y }: { x: number; y: number }) {
  return <circle data-slot="diagram-dot" cx={x} cy={y} r={5} className="fill-success" />
}

/** A numbered circle, to match steps in the text. */
function DiagramStep({ x, y, n }: { x: number; y: number; n: number }) {
  return (
    <g data-slot="diagram-step">
      <circle cx={x} cy={y} r={10} className="fill-primary" />
      <text x={x} y={y + 4} className="fill-primary-foreground text-[11px] font-bold [text-anchor:middle]">
        {n}
      </text>
    </g>
  )
}

export { Diagram, DiagramArrow, DiagramBox, DiagramDot, DiagramStep, DiagramText }
