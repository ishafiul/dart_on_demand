import { defineConfig, loadEnv } from "vite"
import { devtools } from "@tanstack/devtools-vite"
import { tanstackStart } from "@tanstack/react-start/plugin/vite"
import viteReact from "@vitejs/plugin-react"
import tailwindcss from "@tailwindcss/vite"
import { redact } from "@tanstack/redact/vite"

import { cloudflare } from "@cloudflare/vite-plugin"

export default defineConfig(({ mode }) => {
  // API_URL: the deploy API (crates/api). The browser calls it through this
  // server at the same origin (/v1/...), so no CORS and no token in URLs,
  // and the console's session cookie belongs to this origin. /oauth is
  // `dod login`'s consent flow: it redirects to this console's /login.
  const env = loadEnv(mode, process.cwd(), "")
  const api = env.API_URL || "http://127.0.0.1:8100"

  return {
    resolve: { tsconfigPaths: true },
    // Redact replaces React's runtime with a smaller, synchronous one; it
    // needs every dependency bundled for SSR.
    ssr: { noExternal: true },
    server: {
      port: 3000,
      proxy: { "/v1": api, "/oauth": api },
    },
    plugins: [
      devtools(),
      tailwindcss(),
      // Builds the server for Cloudflare Workers (cloudflare.config.ts).
      cloudflare({ viteEnvironment: { name: "ssr" } }),
      tanstackStart(),
      viteReact(),
      redact(),
    ],
  }
})
