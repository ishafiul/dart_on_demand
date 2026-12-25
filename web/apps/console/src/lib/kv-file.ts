import type { KvEntry } from "@workspace/api/model"

/** An import goes to the service in parts of this many keys, or characters. */
const PART_KEYS = 500
const PART_SIZE = 2 << 20

/** What an export is: one key per line, as JSON. */
export function toLines(entries: KvEntry[]) {
  return entries.map((e) => JSON.stringify(e) + "\n").join("")
}

/** The keys of an exported file, in parts to send. Throws with the line that can't be read. */
export function toParts(text: string) {
  const parts: KvEntry[][] = []
  let size = 0
  text.split("\n").forEach((line, i) => {
    if (line.trim() === "") return
    const entry = parse(line, i + 1)
    const part = parts.at(-1)
    if (!part || part.length === PART_KEYS || size + line.length > PART_SIZE) {
      parts.push([entry])
      size = 0
    } else {
      part.push(entry)
    }
    size += line.length
  })
  return parts
}

/** A time for an `<input type="datetime-local">`, in the browser's time zone. */
export function toLocalInput(ms: number) {
  const d = new Date(ms)
  return new Date(ms - d.getTimezoneOffset() * 60_000)
    .toISOString()
    .slice(0, 19)
}

function parse(line: string, n: number) {
  let read: Partial<KvEntry> | null
  try {
    read = JSON.parse(line) as Partial<KvEntry> | null
  } catch {
    throw new Error(`Line ${n} isn't JSON.`)
  }
  if (typeof read?.key !== "string") throw new Error(`Line ${n} has no key.`)
  if (typeof read.value !== "string" && typeof read.base64 !== "string")
    throw new Error(`Line ${n} has no value (text) or base64.`)
  return read as KvEntry
}
