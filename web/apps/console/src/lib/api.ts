import { ApiError, configureApi } from "@workspace/api/fetcher"

/**
 * Where generated API hooks send requests: this origin. The console is
 * served by the API itself in production; in development Vite proxies
 * /v1 and /oauth to API_URL.
 */
export function setupApi() {
  configureApi({
    baseUrl: "",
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
