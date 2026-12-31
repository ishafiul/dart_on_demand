/**
 * A path on this site, so `next` can't send people elsewhere. Browsers drop
 * tabs and line breaks: with one in it, `/<tab>/evil.com` is `//evil.com`.
 */
export function safeNext(next: unknown) {
  return typeof next === "string" &&
    next.startsWith("/") &&
    !next.startsWith("//") &&
    !next.startsWith("/\\") &&
    !/\p{Cc}/u.test(next)
    ? next
    : "/console"
}
