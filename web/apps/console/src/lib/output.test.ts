import assert from "node:assert/strict"
import { test } from "node:test"

import { stamp, withNewer, withOlder } from "./output.ts"

const line = (seq: number) => ({ seq, at: seq, kind: "out", node: "n1", text: `line ${seq}` })
const seqs = (s: { lines: Array<{ seq: number }> }) => s.lines.map((l) => l.seq)

test("new lines go to the end, once each", () => {
  const shown = { lines: [line(1), line(2)], more: false }
  assert.deepEqual(seqs(withNewer(shown, [line(2), line(3)])), [1, 2, 3])
  assert.equal(withNewer(shown, [line(2)]), shown)
})

test("the oldest lines go when there are too many, and can be loaded again", () => {
  const next = withNewer({ lines: [line(1), line(2)], more: false }, [line(3)], 2)
  assert.deepEqual(seqs(next), [2, 3])
  assert.equal(next.more, true)
})

test("older lines someone loaded don't shrink the page below what it had", () => {
  const shown = withOlder({ lines: [line(3)], more: true }, { lines: [line(1), line(2), line(3)], more: false })
  assert.deepEqual(seqs(shown), [1, 2, 3])
  assert.equal(shown.more, false)
  assert.equal(withNewer(shown, [line(4)], 1).lines.length, 3)
})

test("a line's time has its day when that isn't today", () => {
  const now = new Date(2026, 11, 25, 12, 0, 0).getTime()
  assert.equal(stamp(new Date(2026, 11, 25, 9, 5, 7).getTime(), now), "09:05:07")
  assert.equal(stamp(new Date(2026, 11, 24, 9, 5, 7).getTime(), now), "24 Dec 09:05:07")
})
