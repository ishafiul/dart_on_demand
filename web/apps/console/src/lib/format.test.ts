import assert from "node:assert/strict"
import { test } from "node:test"

import { bytes, counted, cpu, fromNow, micros, pretty, seconds } from "./format.ts"

test("sizes and counts", () => {
  assert.equal(bytes(1023), "1023 B")
  assert.equal(bytes(4300), "4.2 KB")
  assert.equal(bytes(1.6 * 1024 * 1024), "1.6 MB")
  assert.equal(bytes(2 * 1024 * 1024 * 1024), "2.0 GB")
  assert.equal(counted(1, "key"), "1 key")
  assert.equal(counted(30_000, "key"), "30,000 keys")
})

test("times never show 60 seconds", () => {
  assert.equal(seconds(45), "45s")
  assert.equal(seconds(59.7), "1m 00s")
  assert.equal(seconds(119.7), "2m 00s")
  assert.equal(seconds(187), "3m 07s")
  assert.equal(seconds(7500), "2h 05m")
  assert.equal(seconds(86_399), "23h 59m")
  assert.equal(seconds(86_400), "1d 0h")
  assert.equal(seconds(110 * 3600 + 51 * 60), "4d 14h")
  assert.equal(micros(400), "0.4 ms")
  assert.equal(micros(31_000), "31 ms")
  assert.equal(micros(2_100_000), "2.1 s")
})

test("CPU over one core", () => {
  assert.equal(cpu(0.41), "0.4%")
  assert.equal(cpu(150.2), "150%")
})

test("times from now", () => {
  assert.equal(fromNow(Date.now() - 180_000), "3 minutes ago")
  assert.equal(fromNow(Date.now() + 7_200_000), "in 2 hours")
})

test("only JSON is indented", () => {
  assert.equal(pretty('{"a":1}'), '{\n  "a": 1\n}')
  assert.equal(pretty("not json"), "not json")
})
