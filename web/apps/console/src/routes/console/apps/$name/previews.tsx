import { Link, createFileRoute } from "@tanstack/react-router"
import { useGetApp } from "@workspace/api/endpoints/apps"
import { useListPreviews } from "@workspace/api/endpoints/previews"
import type { PreviewDto } from "@workspace/api/model"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"
import { Skeleton } from "@workspace/ui/components/skeleton"
import { Terminal, TerminalLine } from "@workspace/ui/components/terminal"
import { ExternalLink } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { EnvVariables } from "@/components/console/env-variables"
import {
  DeletePreview,
  PromotePreview,
  previewText,
} from "@/components/console/previews"
import { ago } from "@/lib/format"
import { sourceText } from "@/lib/source"

export const Route = createFileRoute("/console/apps/$name/previews")({
  head: ({ params }) => ({ meta: [{ title: `Previews · ${params.name} · Dart on Demand` }] }),
  component: Previews,
})

function Previews() {
  const { name } = Route.useParams()
  const label = useGetApp(name).data?.label || name
  const previews = useListPreviews(name, { query: { refetchInterval: 10_000 } })

  return (
    <div className="flex flex-col gap-10">
      <section className="flex flex-col gap-4">
        <div>
          <h2 className="font-heading text-lg font-semibold">Previews</h2>
          <p className="max-w-xl text-sm text-muted-foreground">
            Versions to try before they go live, each at an address of its own
            that anyone who has it can open. They're deleted by themselves.
          </p>
        </div>
        {previews.isPending ? (
          <Skeleton className="h-24 w-full" />
        ) : previews.isLoadingError ? (
          <ApiErrorAlert error={previews.error} />
        ) : previews.data.length === 0 ? (
          <Card>
            <CardHeader>
              <CardTitle>No previews</CardTitle>
              <CardDescription>
                Deploy one from the project's folder. It's named after the git
                branch, or give it a name.
              </CardDescription>
            </CardHeader>
            <CardContent>
              <Terminal size="auto">
                <TerminalLine tone="muted">$ dod deploy --preview</TerminalLine>
                <TerminalLine tone="muted">
                  $ dod deploy --preview pr-12 --share-data
                </TerminalLine>
              </Terminal>
            </CardContent>
          </Card>
        ) : (
          <Card>
            <CardContent>
              <ul className="flex flex-col gap-6">
                {previews.data.map((p) => (
                  <Preview key={p.app} app={name} label={label} preview={p} />
                ))}
              </ul>
            </CardContent>
          </Card>
        )}
      </section>
      <EnvVariables app={name} previews />
    </div>
  )
}

function Preview({
  app,
  label,
  preview: p,
}: {
  app: string
  label: string
  preview: PreviewDto
}) {
  return (
    <li className="flex flex-wrap items-center justify-between gap-4">
      <div className="min-w-0">
        <div className="flex flex-wrap items-center gap-x-3">
          <Link
            to="/console/apps/$name"
            params={{ name: p.app }}
            className="font-medium"
          >
            {p.preview}
          </Link>
          <span className="text-sm text-muted-foreground">
            {p.live ? (
              <>
                <code className="font-mono">{p.live.version}</code> · deployed{" "}
                {ago(p.live.deployed_at)}
                {p.live.source?.by && ` by ${p.live.source.by}`}
              </>
            ) : (
              "Offline"
            )}
          </span>
        </div>
        {p.live && p.url && (
          <a
            href={p.url}
            target="_blank"
            rel="noreferrer"
            className="flex items-center gap-1 text-sm text-muted-foreground"
          >
            <span className="min-w-0 break-all">{p.url}</span>
            <ExternalLink className="size-3.5 shrink-0" />
          </a>
        )}
        {sourceText(p.live?.source) && (
          <p className="text-sm break-words text-muted-foreground">{sourceText(p.live?.source)}</p>
        )}
        <p className="text-sm text-muted-foreground">{previewText(p)}</p>
      </div>
      <div className="flex gap-2">
        {p.live && (
          <PromotePreview app={app} label={label} preview={p.preview} />
        )}
        <DeletePreview app={app} preview={p.preview} />
      </div>
    </li>
  )
}
