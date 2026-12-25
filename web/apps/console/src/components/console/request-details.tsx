import type { RequestDto } from "@workspace/api/model"
import { Badge } from "@workspace/ui/components/badge"
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@workspace/ui/components/sheet"
import { Table, TableBody, TableCell, TableRow } from "@workspace/ui/components/table"

import { OutputAround } from "@/components/console/app-output"
import { megabytes, micros } from "@/lib/format"

/** What a details panel shows: a request, and the node that served it. */
export type Shown = { request: RequestDto; node?: string }

function size(n?: number | null) {
  if (n == null) return "-"
  if (n < 1024) return `${n} B`
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`
  return megabytes(n)
}

/** One request, like Cloudflare's request log: what was asked, what was
 * answered, and how long it took. Headers only for live-log requests. */
export function RequestDetails({ app, shown, onClose }: { app: string; shown?: Shown; onClose: () => void }) {
  const r = shown?.request
  const [path, query] = (r?.path ?? "").split("?", 2) as [string, string | undefined]
  const params = query ? [...new URLSearchParams(query).entries()] : []
  const live = Boolean(r?.request_headers && r.request_headers.length > 0)
  return (
    <Sheet open={Boolean(r)} onOpenChange={(o) => !o && onClose()}>
      <SheetContent className="w-full overflow-y-auto sm:max-w-xl">
        {r && (
          <>
            <SheetHeader>
              <div className="flex items-center gap-2">
                <Badge variant={r.status >= 500 ? "destructive" : r.status >= 400 ? "outline" : "secondary"}>
                  {r.status}
                </Badge>
                <SheetTitle>
                  <code className="font-mono break-all">
                    {r.method} {path}
                  </code>
                </SheetTitle>
              </div>
              <SheetDescription>
                {new Date(r.at).toLocaleString("en-GB")} · took {micros(r.micros)}
                {r.note ? ` · ${r.note}` : ""}
              </SheetDescription>
            </SheetHeader>
            <div className="flex flex-col gap-6 px-4 pb-6">
              <Section title="Request">
                <Row name="Request ID" value={r.id || "-"} mono />
                <Row name="Method" value={r.method} />
                <Row name="Host" value={r.host ?? "-"} mono />
                <Row name="Path" value={path} mono />
                <Row name="Protocol" value={r.http_version ?? "-"} />
                <Row name="Size" value={size(r.request_bytes)} />
              </Section>
              {params.length > 0 && (
                <Section title="Query string">
                  {params.map(([k, v], i) => (
                    <Row key={`${k}-${i}`} name={k} value={v} mono />
                  ))}
                </Section>
              )}
              <Section title="Client">
                <Row name="IP" value={r.client_ip ?? "-"} mono />
                <Row name="Country" value={r.country ?? "- (needs Cloudflare in front)"} />
                <Row name="User agent" value={r.user_agent ?? "-"} />
                <Row name="Referer" value={r.referer ?? "-"} mono />
              </Section>
              <Section title="Response">
                <Row name="Status" value={String(r.status)} />
                <Row name="Content type" value={r.content_type ?? "-"} />
                <Row name="Size" value={size(r.response_bytes)} />
                <Row name="Took" value={micros(r.micros)} />
                <Row name="CPU" value={r.cpu_micros != null ? micros(r.cpu_micros) : "not measured (overlapped other requests)"} />
                <Row name="Memory after" value={r.mem_bytes != null ? megabytes(r.mem_bytes) : "-"} />
                {shown.node && <Row name="Node" value={shown.node} />}
              </Section>
              <section className="flex flex-col gap-2">
                <h3 className="text-sm font-medium">App output at that time</h3>
                <OutputAround name={app} request={r} node={shown.node} />
              </section>
              {live ? (
                <>
                  <Headers title="Request headers" headers={r.request_headers} />
                  <Headers title="Response headers" headers={r.response_headers} />
                  <p className="text-xs text-muted-foreground">
                    Credentials, cookies and anything named like a token or secret
                    are hidden on the node and never sent here.
                  </p>
                </>
              ) : (
                <p className="text-xs text-muted-foreground">
                  Headers aren't stored in the request log, as with Cloudflare.
                  Switch to Live to see the headers of new requests.
                </p>
              )}
            </div>
          </>
        )}
      </SheetContent>
    </Sheet>
  )
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className="flex flex-col gap-2">
      <h3 className="text-sm font-medium">{title}</h3>
      <Table>
        <TableBody>{children}</TableBody>
      </Table>
    </section>
  )
}

function Row({ name, value, mono }: { name: string; value: string; mono?: boolean }) {
  return (
    <TableRow>
      <TableCell>
        <span className="text-muted-foreground">{name}</span>
      </TableCell>
      <TableCell>
        <span className={mono ? "font-mono break-all whitespace-normal" : "break-all whitespace-normal"}>{value}</span>
      </TableCell>
    </TableRow>
  )
}

function Headers({ title, headers }: { title: string; headers?: Array<Array<string>> }) {
  return (
    <Section title={title}>
      {(headers ?? []).map(([name, value], i) => (
        <TableRow key={`${name}-${i}`}>
          <TableCell>
            <span className="font-mono text-muted-foreground">{name}</span>
          </TableCell>
          <TableCell>
            <span className="font-mono break-all whitespace-normal">{value}</span>
          </TableCell>
        </TableRow>
      ))}
    </Section>
  )
}
