import assert from "node:assert/strict"
import { test } from "node:test"

import { toLines, toLocalInput, toParts } from "./kv-file.ts"

test("an export can be imported", () => {
  const entries = [
    { key: "a", value: "one\ntwo" },
    { key: "b", base64: "AP8=", expires_at: 5 },
  ]
  assert.deepEqual(toParts(toLines(entries)), [entries])
  assert.deepEqual(toParts("\n"), [])
})

test("a big file goes in parts", () => {
  const entries = Array.from({ length: 1001 }, (_, i) => ({
    key: String(i),
    value: "",
  }))
  assert.deepEqual(
    toParts(toLines(entries)).map((p) => p.length),
    [500, 500, 1]
  )
  const big = Array.from({ length: 3 }, (_, i) => ({
    key: String(i),
    value: "x".repeat(1 << 20),
  }))
  assert.equal(toParts(toLines(big)).length, 3)
})

test("says which line is wrong", () => {
  assert.throws(
    () => toParts('{"key":"a","value":""}\nnope'),
    /Line 2 isn't JSON/
  )
  assert.throws(() => toParts('{"value":"x"}'), /Line 1 has no key/)
  assert.throws(() => toParts('{"key":"x"}'), /Line 1 has no value/)
})

test("a time stays the same through the input", () => {
  const ms = 1_796_083_199_000
  assert.equal(new Date(toLocalInput(ms)).getTime(), ms)
})
