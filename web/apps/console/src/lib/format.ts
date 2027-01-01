/** `1.6 MB` */
export function megabytes(n: number) {
  return `${(n / 1024 / 1024).toFixed(1)} MB`
}

/** `512 B`, `4.2 KB`, `1.6 MB`, `2.0 GB` */
export function bytes(n: number) {
  if (n < 1024) return `${n} B`
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`
  if (n < 1024 * 1024 * 1024) return megabytes(n)
  return `${(n / 1024 / 1024 / 1024).toFixed(1)} GB`
}

/** `30,000` */
export function count(n: number) {
  return n.toLocaleString("en-US")
}

/** `1 key`, `30 keys` */
export function counted(n: number, one: string) {
  return `${count(n)} ${one}${n === 1 ? "" : "s"}`
}

/** `45s`, `3m 07s`, `2h 05m`, `4d 14h` */
export function seconds(secs: number) {
  const s = Math.round(secs)
  if (s < 60) return `${s}s`
  if (s < 3600) return `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s`
  if (s >= 86400) return `${Math.floor(s / 86400)}d ${Math.floor((s % 86400) / 3600)}h`
  return `${Math.floor(s / 3600)}h ${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}m`
}

/** CPU per core: `12%`, `0.4%`, `150%` (more than one core). */
export function cpu(percent: number) {
  return `${percent < 10 ? percent.toFixed(1) : Math.round(percent)}%`
}

/** A request's wall or CPU time from microseconds: `0.4 ms`, `31 ms`, `2.1 s`. */
export function micros(us: number) {
  if (us < 10_000) return `${(us / 1000).toFixed(1)} ms`
  if (us < 1_000_000) return `${Math.round(us / 1000)} ms`
  return `${(us / 1_000_000).toFixed(1)} s`
}

/** JSON indented, anything else as it is. */
export function pretty(text: string) {
  try {
    return JSON.stringify(JSON.parse(text), null, 2)
  } catch {
    return text
  }
}

const rtf = new Intl.RelativeTimeFormat("en", { numeric: "auto" })

/** `3 minutes ago` */
export function ago(iso: string) {
  return fromNow(Date.parse(iso))
}

/** `Jan 5, 2027, 3:00 AM GMT+1`: a Unix time in milliseconds as the clocks of
 * a time zone show it. */
export function timeIn(ms: number, timeZone: string) {
  const options = { timeZone, dateStyle: "medium", timeStyle: "long" } as const
  try {
    return new Date(ms).toLocaleString("en-US", options)
  } catch {
    // A zone the server knows and this browser doesn't.
    return new Date(ms).toLocaleString("en-US", { ...options, timeZone: "UTC" })
  }
}

/** `3 minutes ago`, `in 2 hours` for a Unix time in milliseconds. */
export function fromNow(ms: number) {
  const secs = Math.round((ms - Date.now()) / 1000)
  const units: Array<[Intl.RelativeTimeFormatUnit, number]> = [
    ["day", 86400],
    ["hour", 3600],
    ["minute", 60],
  ]
  for (const [unit, size] of units) {
    if (Math.abs(secs) >= size) return rtf.format(Math.round(secs / size), unit)
  }
  return rtf.format(secs, "second")
}
