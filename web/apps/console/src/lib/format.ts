/** `1.6 MB` */
export function megabytes(bytes: number) {
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`
}

const rtf = new Intl.RelativeTimeFormat("en", { numeric: "auto" })

/** `3 minutes ago` */
export function ago(iso: string) {
  const secs = Math.round((Date.parse(iso) - Date.now()) / 1000)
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
