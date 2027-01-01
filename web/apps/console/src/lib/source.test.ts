import assert from "node:assert/strict"
import { test } from "node:test"

import { sourceText } from "./source.ts"

const commit = "0123456789abcdef0123456789abcdef01234567"

test("a version says where it comes from", () => {
  assert.equal(
    sourceText({
      commit,
      title: "Fix the cart",
      uncommitted: true,
      note: "before the sale",
    }),
    "0123456 Fix the cart (uncommitted changes): before the sale"
  )
  assert.equal(
    sourceText({ commit, title: null, uncommitted: false }),
    "0123456"
  )
  assert.equal(sourceText({ uncommitted: false, note: "by hand" }), "by hand")
})

test("one that said nothing has no text", () => {
  assert.equal(
    sourceText({ uncommitted: false, by: "me@example.com" }),
    undefined
  )
  assert.equal(sourceText(null), undefined)
})
