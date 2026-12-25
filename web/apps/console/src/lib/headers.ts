/** `Name: value` lines as headers; undefined if a line isn't one. */
export function parseHeaders(text: string): Record<string, string> | undefined {
  const headers: Record<string, string> = {}
  for (const line of text.split("\n")) {
    if (line.trim() === "") continue
    const at = line.indexOf(":")
    const [name, value] = [line.slice(0, at).trim(), line.slice(at + 1).trim()]
    if (at < 1 || name === "" || /\s/.test(name) || value === "") return undefined
    headers[name] = value
  }
  return headers
}
