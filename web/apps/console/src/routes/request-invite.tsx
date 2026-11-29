import { Link, createFileRoute } from "@tanstack/react-router"
import { Button } from "@workspace/ui/components/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"

import { Logo } from "@/components/site-header"
import { landingOnly } from "@/lib/site"

export const Route = createFileRoute("/request-invite")({
  head: () => ({ meta: [{ title: "Request an invite · Dart on Demand" }] }),
  component: RequestInvite,
})

function RequestInvite() {
  return (
    <main className="grid min-h-svh place-items-center bg-muted p-6">
      <Card className="w-full max-w-md">
        <CardHeader>
          <Logo />
          <CardTitle className="mt-4">Request an invite</CardTitle>
          <CardDescription>
            Dart on Demand is invite-only while it's early. Accounts are made
            from an invite link that a team owner creates and sends you.
          </CardDescription>
        </CardHeader>
        <CardContent>
          <p className="text-sm text-muted-foreground">
            Ask the person who runs your Dart on Demand server for an invite
            link. It works once and expires after 7 days.
          </p>
        </CardContent>
        <CardFooter>
          <div className="flex flex-wrap gap-3">
            <Button asChild variant="outline">
              <Link to="/">Back to the home page</Link>
            </Button>
            {!landingOnly && (
              <Button asChild variant="ghost">
                <Link to="/console">I have an account</Link>
              </Button>
            )}
          </div>
        </CardFooter>
      </Card>
    </main>
  )
}
