import assert from "node:assert/strict"
import { test } from "node:test"

import { linkState } from "./links.ts"

const node = (
  name: string,
  peers: { name: string; ok: boolean; error?: string }[],
  more: { online?: boolean; by_hand?: boolean; problem?: string } = {}
) => ({
  name,
  link_problem: null,
  live: {
    online: more.online ?? true,
    link: {
      by_hand: more.by_hand ?? false,
      problem: more.problem ?? null,
      peers,
    },
  },
})

test("one machine has nothing to say", () => {
  const home = node("home", [])
  assert.equal(linkState(home, [home]), undefined)
})

test("says which machine isn't reached, and why", () => {
  const eu = node("eu", [])
  const us = node("us", [])
  const home = node("home", [
    { name: "eu", ok: true },
    { name: "us", ok: false, error: "open TCP port 8091" },
  ])
  const all = [home, eu, us]
  assert.deepEqual(linkState(home, all)?.problems, [
    "Can't reach us: open TCP port 8091",
  ])
  assert.equal(linkState(home, [home, eu])?.note, "Reaches the other machines")
  assert.equal(linkState(eu, all)?.note, "Reaches 0 of 2 other machines")
})

test("an offline machine isn't a problem of the others", () => {
  const eu = node("eu", [], { online: false })
  const us = node("us", [])
  const home = node("home", [
    { name: "eu", ok: false, error: "no connection" },
    { name: "us", ok: true },
  ])
  const state = linkState(home, [home, eu, us])
  assert.deepEqual(state?.problems, [])
  assert.equal(state.note, "Reaches the other machines")
  assert.equal(linkState(eu, [home, eu, us]), undefined)
})

test("connected by hand", () => {
  const home = node("home", [], { by_hand: true })
  const eu = node("eu", [])
  assert.equal(
    linkState(home, [home, eu])?.note,
    "Connected by hand, over plain HTTP"
  )
})
