import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { test } from "node:test"

import { parseEnvFile } from "./env-file.ts"

type Case = { file: string; vars?: Array<[string, string]>; error?: string }

test("a file is read as dod env set --file does", () => {
  const cases = JSON.parse(
    readFileSync(
      new URL(
        "../../../../../crates/cli/tests/env-files.json",
        import.meta.url
      ),
      "utf8"
    )
  ) as Array<Case>
  assert.ok(cases.length > 10)
  for (const { file, vars, error } of cases) {
    const read = () => parseEnvFile(file).map((v) => [v.name, v.value])
    if (error === undefined) assert.deepEqual(read(), vars, file)
    else assert.throws(read, { message: error }, file)
  }
})
