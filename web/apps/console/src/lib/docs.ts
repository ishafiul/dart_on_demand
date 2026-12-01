/**
 * Links to the docs, which live on the public site (apps/site), not in the
 * console. Set VITE_DOCS_URL at build time to the site's address
 * (https://example.com); without it, links go to the same topics in the
 * repository's docs/ on GitHub.
 */
const site = import.meta.env.VITE_DOCS_URL?.replace(/\/+$/, "")
const repo = "https://github.com/ishafiul/dart_on_demand/blob/main/docs/"

const topics = {
  kv: { page: "/docs/kv", repo: "kv.md" },
  kvLimit: { page: "/docs/kv#limit", repo: "kv.md" },
  objects: { page: "/docs/objects", repo: "durable-objects.md" },
  websockets: { page: "/docs/objects#websockets", repo: "durable-objects.md#websockets" },
} as const

export function docsUrl(topic: keyof typeof topics) {
  const t = topics[topic]
  return site ? site + t.page : repo + t.repo
}
