import type { CloudflareConfig } from "cf/config"

// The public site on Cloudflare Workers. `pnpm deploy:site` builds with
// VITE_SITE=landing, which serves only the landing page (src/lib/site.ts),
// then deploys the build output with Wrangler (its login, no wrangler config).
// Keep the name and compatibility date in that script in step with these.
export default {
  worker: {
    name: "dart-on-demand",
    compatibilityDate: "2026-11-23",
    observability: { enabled: true },
    entrypoint: "@tanstack/react-start/server-entry",
  },
} satisfies CloudflareConfig
