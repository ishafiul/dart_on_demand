import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import {
  Link,
  Outlet,
  createFileRoute,
  useNavigate,
} from "@tanstack/react-router"
import { useGetApp, useRemove } from "@workspace/api/endpoints/apps"
import { Alert, AlertDescription, AlertTitle } from "@workspace/ui/components/alert"
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@workspace/ui/components/alert-dialog"
import { Badge } from "@workspace/ui/components/badge"
import { Button } from "@workspace/ui/components/button"
import { Skeleton } from "@workspace/ui/components/skeleton"
import { CircleCheck, ExternalLink, Undo2 } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { AppState } from "@/components/console/app-state"
import { RollbackDialog } from "@/components/console/rollback-dialog"

export const Route = createFileRoute("/console/apps/$name")({
  head: ({ params }) => ({
    meta: [{ title: `${params.name} · Dart on Demand` }],
  }),
  component: AppLayout,
})

function AppLayout() {
  const { name } = Route.useParams()
  const app = useGetApp(name, { query: { refetchInterval: 3000 } })
  const [notice, setNotice] = useState<string>()

  if (app.isPending) return <Skeleton className="h-24 w-full" />
  if (app.isError) return <ApiErrorAlert error={app.error} />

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
        <div className="flex flex-wrap gap-2">
          {app.data.live && <TakeOffline app={name} />}
          <RollbackDialog
            app={name}
            onDone={(v) => setNotice(`Version ${v} is live again.`)}
            trigger={
              <Button variant="outline">
                <Undo2 />
                Roll back
              </Button>
            }
          />
        </div>
      </div>
      {notice && (
        <Alert>
          <CircleCheck />
          <AlertTitle>Rolled back</AlertTitle>
          <AlertDescription>
            {notice} It took over once requests in flight finished.
          </AlertDescription>
        </Alert>
      )}
      <nav className="flex gap-1 overflow-x-auto border-b">
        {(
          [
            { to: "/console/apps/$name", label: "Overview", exact: true },
            { to: "/console/apps/$name/analytics", label: "Analytics", exact: false },
            { to: "/console/apps/$name/logs", label: "Logs", exact: false },
            { to: "/console/apps/$name/storage", label: "Storage", exact: false },
            { to: "/console/apps/$name/queues", label: "Queues", exact: false },
            { to: "/console/apps/$name/env", label: "Env & secrets", exact: false },
          ] as const
        ).map((t) => (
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

function TakeOffline({ app }: { app: string }) {
  const remove = useRemove()
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  return (
    <AlertDialog>
      <AlertDialogTrigger asChild>
        <Button variant="outline">Take offline</Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Take {app} offline?</AlertDialogTitle>
          <AlertDialogDescription>
            Nodes stop serving it within a few seconds. Its versions stay, so
            a roll back brings it back.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            onClick={() =>
              remove.mutate(
                { name: app },
                {
                  onSuccess: () => {
                    void queryClient.invalidateQueries()
                    void navigate({ to: "/console/apps/$name", params: { name: app } })
                  },
                }
              )
            }
          >
            Take offline
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
