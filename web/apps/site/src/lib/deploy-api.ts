// The deploy service the invite form sends to. Its API_SITE_ORIGINS must
// list this site's origin, or the browser refuses the answer. Set
// VITE_DEPLOY_API_URL at build time to use another one.
export const deployApiUrl: string = (
  (import.meta.env.VITE_DEPLOY_API_URL as string | undefined) ??
  "https://deploy.craftiq.studio"
).replace(/\/+$/, "")

export interface InviteRequest {
  email: string
  name?: string
  note?: string
}

// Asks the deploy service's admins for an account. Throws an Error with a
// message for people when it didn't go through.
export async function requestInvite(req: InviteRequest): Promise<void> {
  let resp: Response
  try {
    resp = await fetch(`${deployApiUrl}/v1/invite-requests`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(req),
    })
  } catch {
    throw new Error(
      "Couldn't reach the server. Check your connection and try again."
    )
  }
  if (resp.ok) return
  if (resp.status === 429) {
    throw new Error("Too many requests from here lately. Try again in an hour.")
  }
  const body: unknown = await resp.json().catch(() => null)
  const message =
    typeof body === "object" &&
    body !== null &&
    "error" in body &&
    typeof body.error === "string"
      ? body.error
      : `The request failed (${resp.status}). Try again later.`
  throw new Error(message)
}
