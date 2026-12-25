import assert from "node:assert/strict"
import { test } from "node:test"

import { parseHeaders } from "./headers.ts"

test("headers, one per line", () => {
  assert.deepEqual(parseHeaders(""), {})
  assert.deepEqual(parseHeaders("Authorization: Bearer a:b\n\n X-Set:logs \n"), {
    Authorization: "Bearer a:b",
    "X-Set": "logs",
  })
  for (const bad of ["Bearer abc", ": x", "A b: c", "Authorization:"]) {
    assert.equal(parseHeaders(bad), undefined, bad)
  }
})
