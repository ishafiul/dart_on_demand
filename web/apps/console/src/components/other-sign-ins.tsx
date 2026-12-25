import { useSignInOptions } from "@workspace/api/endpoints/session"
import { Button } from "@workspace/ui/components/button"

import { safeNext } from "@/components/auth-page"

/** What went wrong at another service, from the address it sent people back to. */
export function ssoProblem(why: string | undefined) {
  switch (why) {
    case "cancelled":
      return "That didn't finish, or took too long. Try again."
    case "failed":
      return "That service didn't answer as it should. Try again later, or ask your admin."
    case "no-account":
      return "No account here matches yours there. If you have one, sign in with your password and connect the service on the Account page. If not, ask for an invite."
    case "taken":
      return "Another account here is connected to that one already."
    default:
      return undefined
  }
}

/** A button per service people can sign in with here; nothing without any. */
export function OtherSignIns({ next }: { next: string | undefined }) {
  const options = useSignInOptions({ query: { retry: false } })
  if (!options.data?.length) return null
  return (
    <div className="mt-4 flex flex-col gap-2 border-t pt-4">
      {options.data.map((o) => (
        <Button key={o.id} asChild variant="outline">
          {/* The API's page, which goes on to the service. */}
          <a href={`/oauth/start/${o.id}?next=${encodeURIComponent(safeNext(next))}`}>
            Sign in with {o.name}
          </a>
        </Button>
      ))}
    </div>
  )
}
