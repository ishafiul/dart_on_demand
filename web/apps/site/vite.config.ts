import { defineConfig } from "vite"
import { devtools } from "@tanstack/devtools-vite"
import { tanstackStart } from "@tanstack/react-start/plugin/vite"
import viteReact from "@vitejs/plugin-react"
import tailwindcss from "@tailwindcss/vite"
import { redact } from "@tanstack/redact/vite"

import { cloudflare } from "@cloudflare/vite-plugin"

// The public site (landing page and docs), server-rendered on Cloudflare
// Workers. It calls no API: the console ships with the deploy service.
export default defineConfig({
  resolve: { tsconfigPaths: true },
  // Redact replaces React's runtime with a smaller, synchronous one; it
  // needs every dependency bundled for SSR.
  ssr: { noExternal: true },
  server: { port: 3001 },
  plugins: [
    devtools(),
    tailwindcss(),
    // Builds the server for Cloudflare Workers (cloudflare.config.ts).
    cloudflare({ viteEnvironment: { name: "ssr" } }),
    tanstackStart(),
    viteReact(),
    redact(),
  ],
})
