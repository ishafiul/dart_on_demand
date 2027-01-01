import { useEffect, useRef } from "react"
import { Link, Outlet, createFileRoute, useRouterState } from "@tanstack/react-router"
import { useGetApp } from "@workspace/api/endpoints/apps"
import { Badge } from "@workspace/ui/components/badge"
import { Skeleton } from "@workspace/ui/components/skeleton"
import { ExternalLink } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { AppState } from "@/components/console/app-state"
import { PreviewNotice } from "@/components/console/previews"
import { RestartApp } from "@/components/console/restart-app"

export const Route = createFileRoute("/console/apps/$name")({
  head: ({ params }) => ({
    meta: [{ title: `${params.name} · Dart on Demand` }],
  }),
  component: AppLayout,
})

function AppLayout() {
  const { name } = Route.useParams()
  const tabs = useRef<HTMLElement>(null)
  const path = useRouterState({ select: (s) => s.location.pathname })
  const app = useGetApp(name, { query: { refetchInterval: 3000 } })

  // On a phone the tabs scroll: bring the open one into view.
  const loaded = app.data !== undefined
  useEffect(() => {
    tabs.current
      ?.querySelector("[data-status=active]")
      ?.scrollIntoView({ block: "nearest", inline: "center" })
  }, [path, loaded])

  if (app.isPending) return <Skeleton className="h-24 w-full" />
  // Gone is gone; a server that doesn't answer leaves the page as it was.
  if (app.isLoadingError || app.error?.status === 404) return <ApiErrorAlert error={app.error} />

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-wrap items-start justify-between gap-4">
        <div className="flex flex-col gap-1">
          <div className="flex flex-wrap items-center gap-3">
            <h1 className="font-heading text-2xl font-semibold">
              {app.data.label || app.data.name}
            </h1>
            <AppState live={Boolean(app.data.live)} runtime={app.data.runtime} />
            <Badge variant="outline">{app.data.team}</Badge>
          </div>
          {app.data.url && (
            <a
              href={app.data.url}
              target="_blank"
              rel="noreferrer"
              className="flex items-center gap-1 text-sm text-muted-foreground"
            >
              {app.data.url}
              <ExternalLink className="size-3.5" />
            </a>
          )}
        </div>
        {/* A static site has no process. */}
        {app.data.live?.build && (
          <RestartApp app={name} label={app.data.label || app.data.name} />
        )}
      </div>
      {app.data.preview && (
        <PreviewNotice of={app.data.preview} live={Boolean(app.data.live)} />
      )}
      <nav ref={tabs} aria-label="App" className="no-scrollbar flex gap-1 overflow-x-auto border-b">
        {(
          [
            { to: "/console/apps/$name", label: "Overview", exact: true },
            { to: "/console/apps/$name/analytics", label: "Analytics", exact: false },
            { to: "/console/apps/$name/logs", label: "Logs", exact: false },
            { to: "/console/apps/$name/resources", label: "Resources", exact: false },
            { to: "/console/apps/$name/previews", label: "Previews", exact: false },
            { to: "/console/apps/$name/settings", label: "Settings", exact: false },
          ] as const
        ).filter((t) => t.label !== "Previews" || !app.data.preview).map((t) => (
          <Link
            key={t.to}
            to={t.to}
            params={{ name }}
            activeOptions={{ exact: t.exact }}
            className="shrink-0 border-b-2 border-transparent px-3 py-2 text-sm text-muted-foreground data-[status=active]:border-foreground data-[status=active]:text-foreground"
          >
            {t.label}
          </Link>
        ))}
      </nav>
      <Outlet />
    </div>
  )
}
