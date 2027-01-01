import type { SourceDto } from "@workspace/api/model"

/** `0123456 Fix the cart (uncommitted changes): before the sale`, as
 * `dod versions` says it. Undefined if the deploy said nothing. */
export function sourceText(s: SourceDto | null | undefined) {
  if (!s) return undefined
  const commit =
    s.commit &&
    [s.commit.slice(0, 7), s.title, s.uncommitted && "(uncommitted changes)"]
      .filter(Boolean)
      .join(" ")
  return [commit, s.note].filter(Boolean).join(": ") || undefined
}
