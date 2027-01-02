/**
 * Links to the docs, which live on the public site (apps/site), not in the
 * console. Set VITE_DOCS_URL at build time to the site's address
 * (https://example.com); without it, links go to the same topics in the
 * repository's docs/ on GitHub.
 */
const site = import.meta.env.VITE_DOCS_URL?.replace(/\/+$/, "")
const repo = "https://github.com/ishafiul/dart_on_demand/blob/main/docs/"

/** `page` is left out until the site has one: the link goes to GitHub. */
type Topic = { page?: string; repo: string }

const topics = {
  ai: { page: "/docs/start#ai", repo: "ai.md#set-it-up" },
  cli: { page: "/docs/start#tools", repo: "install.md#your-first-deploy" },
  kv: { page: "/docs/kv", repo: "kv.md" },
  kvLimit: { page: "/docs/kv#limit", repo: "kv.md" },
  queues: { repo: "queues.md" },
  cron: { repo: "cron.md" },
  objects: { page: "/docs/objects", repo: "durable-objects.md" },
  github: { repo: "github.md" },
  githubBuild: { repo: "github.md#build-command" },
  logDrains: { repo: "log-drains.md" },
  quotas: { repo: "accounts.md#team-quotas" },
  backups: { repo: "install.md#restore" },
} satisfies Record<string, Topic>

export function docsUrl(topic: keyof typeof topics) {
  const t: Topic = topics[topic]
  return site && t.page ? site + t.page : repo + t.repo
}
