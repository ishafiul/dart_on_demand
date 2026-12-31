// The one place the generated client sends requests (Orval's mutator).
//
// Every generated hook calls apiFetch(url, init). It prefixes the API's
// base URL, adds the bearer token, parses the response with the zod schema
// Orval passes in, and turns failures into ApiError with the API's
// `{ error, code }` body: callers get checked, typed data or a typed error.

export type ErrorCode =
  | "bad_request"
  | "unauthorized"
  | "two_step"
  | "two_step_setup"
  | "forbidden"
  | "not_found"
  | "conflict"
  | "too_large"
  | "too_many"
  | "unavailable"
  | "internal"

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: ErrorCode | "network",
    message: string
  ) {
    super(message)
    this.name = "ApiError"
  }
}

type Config = {
  /** The deploy API, e.g. https://deploy.example.com. */
  baseUrl: string
  /** The current token, if signed in with one (not the console's cookie). */
  token?: () => string | undefined
  /** Sent with every request, e.g. the console's `x-dod-console`. */
  headers?: Record<string, string>
}

let config: Config = { baseUrl: "" }

/** Call once at startup (and when the token changes). */
export function configureApi(next: Config) {
  config = next
}

/** Anything with zod's `parse`: the response schema Orval passes in. */
type Schema = { parse: (data: unknown) => unknown }

export type ApiRequestInit = RequestInit & { schema?: Schema }

export async function apiFetch<T>(
  url: string,
  { schema, ...init }: ApiRequestInit = {}
): Promise<T> {
  const headers = new Headers(init.headers)
  for (const [k, v] of Object.entries(config.headers ?? {})) headers.set(k, v)
  const token = config.token?.()
  if (token) headers.set("authorization", `Bearer ${token}`)
  if (init.body && !headers.has("content-type")) {
    headers.set("content-type", "application/json")
  }

  let res: Response
  try {
    res = await fetch(`${config.baseUrl}${url}`, { ...init, headers })
  } catch (e) {
    throw new ApiError(0, "network", `can't reach the deploy API: ${String(e)}`)
  }

  const text = await res.text()
  let body: unknown
  try {
    body = text ? JSON.parse(text) : undefined
  } catch {
    // Not the API's: what's in front of it answers while it restarts.
    throw res.status >= 502 && res.status <= 504
      ? new ApiError(res.status, "network", `can't reach the deploy API: ${res.status}`)
      : new ApiError(res.status, "internal", `the server's answer (${res.status}) wasn't JSON`)
  }
  if (!res.ok) {
    const err = body as { error?: string; code?: ErrorCode } | undefined
    throw new ApiError(
      res.status,
      err?.code ?? "internal",
      err?.error ?? res.statusText
    )
  }
  // Checked against the API's document, so `data` really has its type.
  let data = body
  if (schema && body !== undefined) {
    try {
      data = schema.parse(body)
    } catch (e) {
      throw new ApiError(
        res.status,
        "internal",
        `the API's answer to ${url} doesn't match its schema: ${String(e)}`
      )
    }
  }
  return data as T
}

export default apiFetch

/** What generated hooks report as `error`: always an ApiError. */
export type ErrorType<TBody> = TBody extends unknown ? ApiError : never
