import type { OutputLine, OutputPage } from "@workspace/api/model"

/** Lines kept on the page while new ones arrive. */
export const KEEP = 2000

/** The lines on the page, and whether the server has older ones. */
export type Shown = { lines: Array<OutputLine>; more: boolean }

/** Adds the lines after the ones shown. The oldest go once there are more
 * than `keep`, but never those someone loaded to look further back. */
export function withNewer(shown: Shown, newer: Array<OutputLine>, keep = KEEP): Shown {
  const last = shown.lines.at(-1)?.seq ?? 0
  const added = newer.filter((l) => l.seq > last)
  if (added.length === 0) return shown
  const all = [...shown.lines, ...added]
  const lines = all.slice(-Math.max(keep, shown.lines.length))
  return { lines, more: shown.more || lines.length < all.length }
}

/** Adds the page before the ones shown. */
export function withOlder(shown: Shown, page: OutputPage): Shown {
  const first = shown.lines.at(0)?.seq ?? Infinity
  return { lines: [...page.lines.filter((l) => l.seq < first), ...shown.lines], more: page.more }
}

/** `14:03:22`, with the day before it if that isn't today. */
export function stamp(ms: number, now = Date.now()) {
  const at = new Date(ms)
  const time = at.toLocaleTimeString("en-GB", { hour12: false })
  if (at.toDateString() === new Date(now).toDateString()) return time
  return `${at.toLocaleDateString("en-GB", { day: "2-digit", month: "short" })} ${time}`
}
