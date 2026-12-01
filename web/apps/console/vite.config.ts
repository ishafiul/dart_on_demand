import { defineConfig, loadEnv } from "vite"
import { devtools } from "@tanstack/devtools-vite"
import { tanstackStart } from "@tanstack/react-start/plugin/vite"
import viteReact from "@vitejs/plugin-react"
import tailwindcss from "@tailwindcss/vite"
import { redact } from "@tanstack/redact/vite"

// The console is a single-page app: `vite build` writes static files to
// dist/client, with dist/client/_shell.html as the page for every route.
// The deploy API (crates/api) serves them at its own origin (API_CONSOLE_DIR),
// so /v1 and the session cookie are same-origin and need no CORS.
export default defineConfig(({ mode }) => {
  // API_URL: the deploy API in development. The browser calls it through
  // Vite at this origin, like it calls the API itself in production. /oauth
  // is `dod login`'s consent flow: it redirects to this console's /login.
  const env = loadEnv(mode, process.cwd(), "")
  const api = env.API_URL || "http://127.0.0.1:8100"

  return {
    resolve: { tsconfigPaths: true },
    // Redact replaces React's runtime with a smaller, synchronous one; it
    // needs every dependency bundled for the server build (the shell).
    ssr: { noExternal: true },
    server: {
      port: 3000,
      proxy: { "/v1": api, "/oauth": api },
    },
    // The build renders the shell through a preview server. On "localhost"
    // it can listen on ::1 while the build connects to 127.0.0.1 (Debian).
    preview: { host: "127.0.0.1" },
    plugins: [
      devtools(),
      tailwindcss(),
      tanstackStart({ spa: { enabled: true } }),
      viteReact(),
      redact(),
    ],
  }
})
