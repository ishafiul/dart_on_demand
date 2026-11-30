import { ApiError, configureApi } from "@workspace/api/fetcher"

/**
 * Where generated API hooks send requests. In the browser: this origin
 * (Vite proxies /v1 to API_URL in dev; a reverse proxy does in production).
 * During SSR: API_URL directly. Cloudflare Workers have no `process`
 * (the landing page there makes no API calls), so it's read defensively.
 */
export function setupApi() {
  configureApi({
    baseUrl: import.meta.env.SSR
      ? ((typeof process === "undefined" ? undefined : process.env.API_URL) ??
        "http://127.0.0.1:8100")
      : "",
    // The console signs in with the API's session cookie, which the browser
    // sends to this origin on its own. A request that changes something must
    // also carry this header, which another site can't add.
    headers: { "x-dod-console": "1" },
  })
}

/** Retry network and server errors, never 4xx (they won't change). */
export function shouldRetry(failures: number, error: unknown) {
  if (error instanceof ApiError && error.status >= 400 && error.status < 500)
    return false
  return failures < 2
}
