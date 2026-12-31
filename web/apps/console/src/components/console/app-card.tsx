import { Link } from "@tanstack/react-router"
import type { AppDto } from "@workspace/api/model"
import { Badge } from "@workspace/ui/components/badge"
import { Button } from "@workspace/ui/components/button"
import { Card, CardContent, CardDescription, CardFooter, CardTitle } from "@workspace/ui/components/card"
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@workspace/ui/components/dropdown-menu"
import {
  ArrowRight,
  ChartLine,
  Ellipsis,
  ExternalLink,
  Globe,
  ScrollText,
  Server,
  Settings,
} from "lucide-react"

import { AppState } from "@/components/console/app-state"
import { ago, count, cpu, megabytes } from "@/lib/format"

/**
 * An app in the list: what it is and when it was deployed, and below that
 * what it uses now. The whole card opens the app; the links and the menu on
 * it are raised above that link.
 */
export function AppCard({ app, showTeam }: { app: AppDto; showTeam: boolean }) {
  const label = app.label || app.name
  const params = { name: app.name }
  const { live, runtime } = app
  const Icon = live && !live.build ? Globe : Server
  return (
    <article>
      <Card className="relative">
        <CardContent>
          <div className="flex items-center gap-4">
            <Icon aria-hidden className="size-5 shrink-0 text-primary" />
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-2">
                <CardTitle className="min-w-0">
                  <h2 className="truncate">
                    <Link
                      to="/console/apps/$name"
                      params={params}
                      className="underline-offset-4 after:absolute after:inset-0 hover:underline"
                    >
                      {label}
                    </Link>
                  </h2>
                </CardTitle>
                <AppState live={Boolean(live)} runtime={runtime} size="sm" />
                {showTeam && <Badge variant="outline">{app.team}</Badge>}
              </div>
              {app.url && (
                <CardDescription>
                  <a
                    href={app.url}
                    target="_blank"
                    rel="noreferrer"
                    className="relative z-10 block w-fit max-w-full truncate underline underline-offset-4"
                  >
                    {app.url.replace(/^https?:\/\//, "")}
                  </a>
                </CardDescription>
              )}
            </div>
            {live && (
              <time dateTime={live.deployed_at} className="shrink-0">
                <span className="sr-only">Deployed </span>
                {ago(live.deployed_at)}
              </time>
            )}
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={`Actions for ${label}`}
                  className="relative z-10"
                >
                  <Ellipsis />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                {app.url && (
                  <>
                    <DropdownMenuItem asChild>
                      <a href={app.url} target="_blank" rel="noreferrer">
                        <ExternalLink />
                        Visit
                      </a>
                    </DropdownMenuItem>
                    <DropdownMenuSeparator />
                  </>
                )}
                <DropdownMenuItem asChild>
                  <Link to="/console/apps/$name/analytics" params={params}>
                    <ChartLine />
                    Analytics
                  </Link>
                </DropdownMenuItem>
                <DropdownMenuItem asChild>
                  <Link to="/console/apps/$name/logs" params={params}>
                    <ScrollText />
                    Logs
                  </Link>
                </DropdownMenuItem>
                <DropdownMenuItem asChild>
                  <Link to="/console/apps/$name/settings" params={params}>
                    <Settings />
                    Settings
                  </Link>
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        </CardContent>
        <CardFooter>
          <div className="flex flex-1 flex-wrap items-center justify-between gap-x-6 gap-y-2">
            <Link
              to="/console/apps/$name"
              params={params}
              hash="versions"
              className="relative z-10 flex items-center gap-1 text-muted-foreground underline-offset-4 hover:underline"
            >
              View deployments
              <span className="sr-only"> of {label}</span>
              <ArrowRight aria-hidden className="size-3.5" />
            </Link>
            <dl className="flex flex-wrap gap-x-4 gap-y-1 tabular-nums">
              <Figure label="CPU" value={runtime?.cpu_percent != null ? cpu(runtime.cpu_percent) : "—"} />
              <Figure label="memory" value={runtime?.mem_bytes != null ? megabytes(runtime.mem_bytes) : "—"} />
              <Figure label="requests" value={runtime ? count(runtime.requests) : "—"} />
            </dl>
          </div>
        </CardFooter>
      </Card>
    </article>
  )
}

/** `12% CPU`: the name comes first for screen readers. */
function Figure({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex flex-row-reverse gap-1">
      <dt className="text-muted-foreground">{label}</dt>
      <dd>{value}</dd>
    </div>
  )
}
