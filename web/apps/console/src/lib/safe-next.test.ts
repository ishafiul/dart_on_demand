import assert from "node:assert/strict"
import { test } from "node:test"

import { safeNext } from "./safe-next.ts"

test("only paths on this site", () => {
  for (const ok of ["/", "/console/apps/shop?tab=1#top", "/oauth/authorize?a=%09"]) {
    assert.equal(safeNext(ok), ok)
  }
  const away = ["//evil.example", "/\\evil.example", "/\t/evil.example", "/\n/evil.example", "\t//evil.example"]
  for (const bad of [...away, "https://evil.example", "", undefined, 1]) {
    assert.equal(safeNext(bad), "/console", String(bad))
  }
})
