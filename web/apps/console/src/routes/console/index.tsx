import { Link, createFileRoute } from "@tanstack/react-router"
import { useListApps } from "@workspace/api/endpoints/apps"
import { Alert, AlertDescription, AlertTitle } from "@workspace/ui/components/alert"
import { Button } from "@workspace/ui/components/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"
import { Skeleton } from "@workspace/ui/components/skeleton"
import { Terminal, TerminalLine } from "@workspace/ui/components/terminal"
import { CircleCheck } from "lucide-react"

import { AssistantHint } from "@/components/console/assistant-hint"
import { ApiErrorAlert } from "@/components/api-error"
import { AppCard } from "@/components/console/app-card"
import { counted } from "@/lib/format"
import { useTeam } from "@/lib/team"

export const Route = createFileRoute("/console/")({
  validateSearch: (s: Record<string, unknown>): { welcome?: boolean; github?: "failed" } => ({
    ...(s.welcome === true || s.welcome === "true" ? { welcome: true } : {}),
    ...(s.github === "failed" ? { github: "failed" } : {}),
  }),
  head: () => ({ meta: [{ title: "Apps · Dart on Demand" }] }),
  component: Apps,
})

function Apps() {
  const { welcome, github } = Route.useSearch()
  // Live state changes by the second; nodes report every 2 s.
  const apps = useListApps({ query: { refetchInterval: 3000 } })
  const { team, mixed } = useTeam()
  const mine = (apps.data ?? []).filter((a) => !team || a.team === team)
  // Previews are listed with their app. The last deployed app is first, and
  // apps with nothing live are last; ties stay in the API's order, by name.
  const deployedAt = (a: (typeof mine)[number]) => (a.live ? Date.parse(a.live.deployed_at) : 0)
  const shown = mine.filter((a) => !a.preview).sort((a, b) => deployedAt(b) - deployedAt(a))

  return (
    <div className="flex flex-col gap-6">
      {welcome && (
        <Alert>
          <CircleCheck />
          <AlertTitle>Your password is set</AlertTitle>
          <AlertDescription>
            Install the CLI and sign in to deploy your first app.
          </AlertDescription>
        </Alert>
      )}
      {github && (
        <Alert variant="destructive">
          <AlertTitle>That didn&apos;t work with GitHub</AlertTitle>
          <AlertDescription>
            It was cancelled, took too long, or was for another account here. Try again from where
            you started; the server&apos;s log says more.
          </AlertDescription>
        </Alert>
      )}
      <div className="flex flex-wrap items-start justify-between gap-4">
        <div>
          <h1 className="font-heading text-2xl font-semibold">Apps</h1>
          <p className="text-muted-foreground">{team ? `The apps of ${team}` : "Your teams' apps"} and what's live, last deployed first.</p>
        </div>
        <Button variant="outline" asChild>
          <Link to="/console/import">Import from GitHub</Link>
        </Button>
      </div>
      {apps.isPending ? (
        <div className="flex flex-col gap-4">
          <Skeleton className="h-28 w-full" />
          <Skeleton className="h-28 w-full" />
          <Skeleton className="h-28 w-full" />
        </div>
      ) : apps.isLoadingError ? (
        <ApiErrorAlert error={apps.error} />
      ) : shown.length === 0 ? (
        <Card>
          <CardHeader>
            <CardTitle>{team ? `No apps in ${team} yet` : "No apps yet"}</CardTitle>
            <CardDescription>
              Deploy your first Dart server from its project folder. It shows
              up here as soon as it's live.
            </CardDescription>
          </CardHeader>
          <CardContent>
            <div className="flex flex-col gap-4">
              <Terminal size="auto">
                <TerminalLine tone="muted">$ dod login --api {window.location.origin}</TerminalLine>
                <TerminalLine tone="muted">
                  $ cd my_server && dod deploy{team ? ` --team ${team}` : ""}
                </TerminalLine>
              </Terminal>
              <AssistantHint team={team} />
            </div>
          </CardContent>
        </Card>
      ) : (
        <>
          <ul className="flex flex-col gap-4">
            {shown.map((a) => (
              <li key={a.name}>
                <AppCard app={a} showTeam={mixed} />
              </li>
            ))}
          </ul>
          <p className="text-xs text-muted-foreground">
            {shown.length} app{shown.length === 1 ? "" : "s"} ·{" "}
            {shown.filter((a) => a.runtime?.state === "serving" || a.runtime?.state === "idle").length}{" "}
            running now
            {mine.length > shown.length && ` · ${counted(mine.length - shown.length, "preview")}`}
          </p>
        </>
      )}
    </div>
  )
}
