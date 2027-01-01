/* `.env` files pasted into the console. `dod env set --file` reads them the
 * same way (`crates/cli/src/envfile.rs`): both are tested with the cases in
 * `crates/cli/tests/env-files.json`. */

export type EnvVar = { name: string; value: string }

const NAME = /^[A-Za-z_][A-Za-z0-9_]*$/

/** The variables in the text, in its order. A name given twice has its last
 * value. Throws an `Error` that says which line is wrong, never what is on it:
 * that may be part of a secret. */
export function parseEnvFile(file: string): Array<EnvVar> {
  let rest = file.replace(/^\ufeff/, "").replaceAll("\r\n", "\n")
  let line = 1
  const vars = new Map<string, string>()
  while (rest !== "") {
    const [first, after] = cut(rest)
    const entry = first.trim()
    if (entry === "" || entry.startsWith("#")) {
      rest = after
      line += 1
      continue
    }
    const equals = first.indexOf("=")
    const name = first
      .slice(0, Math.max(equals, 0))
      .trimStart()
      .replace(/^export /, "")
      .trim()
    if (!NAME.test(name)) throw new Error(`line ${line}: expected NAME=value`)

    const text = rest.slice(equals + 1).replace(/^[ \t]+/, "")
    const quote = text[0]
    let value: string
    let next: string
    if (quote === '"' || quote === "'") {
      const end = closing(text, quote)
      if (end === -1) {
        throw new Error(`line ${line}: ${name} has no closing ${quote}`)
      }
      const [tail, below] = cut(text.slice(end + 1))
      if (!/^(#|$)/.test(tail.trim())) {
        throw new Error(
          `line ${line}: ${name} goes on after its closing ${quote}`
        )
      }
      value = text.slice(1, end)
      if (quote === '"') value = unescape(value)
      next = below
    } else {
      const [raw, below] = cut(text)
      // A `#` starts a comment only after a space: `a#b` is a value.
      value = raw.replace(/(^|[ \t])#.*$/, "").trim()
      next = below
    }
    line += rest.slice(0, rest.length - next.length).split("\n").length - 1
    rest = next
    vars.set(name, value)
  }
  return Array.from(vars, ([name, value]) => ({ name, value }))
}

/** The first line, and what follows it. */
function cut(text: string): [string, string] {
  const end = text.indexOf("\n")
  return end === -1 ? [text, ""] : [text.slice(0, end), text.slice(end + 1)]
}

/** Where the quote that `text` starts with is closed, or -1. */
function closing(text: string, quote: string) {
  for (let i = 1; i < text.length; i++) {
    if (text[i] === quote) return i
    if (text[i] === "\\" && quote === '"') i++
  }
  return -1
}

const ESCAPES: Record<string, string> = {
  n: "\n",
  r: "\r",
  t: "\t",
  '"': '"',
  "\\": "\\",
  $: "$",
}

function unescape(text: string) {
  return text.replace(/\\([^])/g, (all, c: string) => ESCAPES[c] ?? all)
}
