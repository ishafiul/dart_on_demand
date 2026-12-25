import { Link } from "@tanstack/react-router"
import { useGetApp } from "@workspace/api/endpoints/apps"
import { Badge } from "@workspace/ui/components/badge"

/** One resource's title, with the way back to its list and its app. */
export function ResourceHeader({
  list,
  app,
  name,
  declared,
  paused,
}: {
  list: { to: "/console/kv" | "/console/queues" | "/console/cron"; label: string }
  app: string
  name: string
  /** In the live version's settings. */
  declared: boolean
  paused?: boolean
}) {
  const { data } = useGetApp(app)
  return (
    <div className="flex flex-col gap-1">
      <nav aria-label="Breadcrumb" className="flex flex-wrap gap-2 text-sm text-muted-foreground">
        <Link to={list.to} className="underline-offset-4 hover:underline">
          {list.label}
        </Link>
        <span aria-hidden>/</span>
        <Link
          to="/console/apps/$name/resources"
          params={{ name: app }}
          className="underline-offset-4 hover:underline"
        >
          {data?.label ?? app}
        </Link>
      </nav>
      <div className="flex flex-wrap items-center gap-3">
        <h1 className="font-mono text-2xl font-semibold break-all">{name}</h1>
        {!declared && <Badge variant="outline">not in settings</Badge>}
        {paused && <Badge variant="secondary">paused</Badge>}
      </div>
    </div>
  )
}
