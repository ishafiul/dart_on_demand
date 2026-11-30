import { useState } from "react"
import { createFileRoute } from "@tanstack/react-router"
import { useAppStats } from "@workspace/api/endpoints/apps"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"
import {
  ChartContainer,
  ChartLegend,
  ChartLegendContent,
  ChartTooltip,
  ChartTooltipContent,
  type ChartConfig,
} from "@workspace/ui/components/chart"
import {
  Panel,
  PanelStat,
  PanelStats,
  PanelValue,
} from "@workspace/ui/components/panel"
import { Skeleton } from "@workspace/ui/components/skeleton"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@workspace/ui/components/table"
import { ToggleGroup, ToggleGroupItem } from "@workspace/ui/components/toggle-group"
import { Bar, BarChart, CartesianGrid, ComposedChart, Line, LineChart, XAxis, YAxis } from "recharts"

import { ApiErrorAlert } from "@/components/api-error"

export const Route = createFileRoute("/console/apps/$name/analytics")({
  component: Analytics,
})

const RANGES = ["1h", "24h", "7d"] as const
type Range = (typeof RANGES)[number]

const statusConfig = {
  s2xx: { label: "2xx", color: "var(--chart-2)" },
  s3xx: { label: "3xx", color: "var(--chart-3)" },
  s4xx: { label: "4xx", color: "var(--chart-4)" },
  s5xx: { label: "5xx", color: "var(--chart-5)" },
} satisfies ChartConfig

const latencyConfig = {
  p95_ms: { label: "p95", color: "var(--chart-1)" },
} satisfies ChartConfig

const cpuConfig = {
  cpu_percent: { label: "Average", color: "var(--chart-1)" },
  cpu_peak_percent: { label: "Peak", color: "var(--chart-4)" },
} satisfies ChartConfig

const memConfig = {
  mem_mb: { label: "Average", color: "var(--chart-2)" },
  mem_peak_mb: { label: "Peak", color: "var(--chart-4)" },
} satisfies ChartConfig

const mb = (b: number | null | undefined) => (b == null ? null : Math.round((b / 1024 / 1024) * 10) / 10)
const pct = (v: number | null | undefined) => (v == null ? "-" : `${v < 10 ? v.toFixed(1) : Math.round(v)}%`)

/** `1 ms`, `25 ms`, `2.5 s`: a latency bucket's upper bound. */
function ms(v: number | null | undefined) {
  if (v == null) return "-"
  if (v >= 1000) return `${v / 1000} s`
  return `${v} ms`
}

function Analytics() {
  const { name } = Route.useParams()
  const [range, setRange] = useState<Range>("1h")
  const stats = useAppStats(name, { range }, { query: { refetchInterval: 30_000 } })

  const tick = (at: number) =>
    new Date(at * 1000).toLocaleString("en-GB", range === "7d" ? { weekday: "short", hour: "2-digit" } : { hour: "2-digit", minute: "2-digit" })

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <p className="text-sm text-muted-foreground">
          Summed up each minute on the nodes. Kept for 7 days.
        </p>
        <ToggleGroup
          type="single"
          variant="outline"
          value={range}
          onValueChange={(v) => v && setRange(v as Range)}
        >
          {RANGES.map((r) => (
            <ToggleGroupItem key={r} value={r}>
              {r}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
      </div>

      {stats.isPending ? (
        <Skeleton className="h-64 w-full" />
      ) : stats.isError ? (
        <ApiErrorAlert error={stats.error} />
      ) : (
        <>
          <Panel>
            <PanelStats>
              <PanelStat label="Requests">
                <PanelValue>{stats.data.totals.requests.toLocaleString()}</PanelValue>
              </PanelStat>
              <PanelStat label="Errors (4xx · 5xx)">
                <PanelValue tone={stats.data.totals.s5xx > 0 ? "warning" : "default"}>
                  {stats.data.totals.s4xx} · {stats.data.totals.s5xx}
                </PanelValue>
              </PanelStat>
              <PanelStat label={`Latency p95 (p50 ${ms(stats.data.totals.p50_ms)}, p99 ${ms(stats.data.totals.p99_ms)})`}>
                <PanelValue>≤ {ms(stats.data.totals.p95_ms)}</PanelValue>
              </PanelStat>
              <PanelStat label="Cold starts · CPU per request">
                <PanelValue>
                  {stats.data.totals.cold_starts} ·{" "}
                  {stats.data.totals.cpu_ms != null ? `${stats.data.totals.cpu_ms.toFixed(1)} ms` : "-"}
                </PanelValue>
              </PanelStat>
            </PanelStats>
          </Panel>

          <Card>
            <CardHeader>
              <CardTitle>Requests</CardTitle>
              <CardDescription>By status, per {stats.data.step >= 3600 ? "hour" : stats.data.step >= 900 ? "15 minutes" : "minute"}.</CardDescription>
            </CardHeader>
            <CardContent>
              <ChartContainer config={statusConfig} className="aspect-auto h-64 w-full">
                <BarChart data={stats.data.series}>
                  <CartesianGrid vertical={false} />
                  <XAxis dataKey="at" tickFormatter={tick} tickLine={false} axisLine={false} minTickGap={32} />
                  <YAxis allowDecimals={false} tickLine={false} axisLine={false} width={40} />
                  <ChartTooltip content={<ChartTooltipContent labelFormatter={(_, p) => tick(p[0]?.payload?.at ?? 0)} />} />
                  <ChartLegend content={<ChartLegendContent />} />
                  {(["s2xx", "s3xx", "s4xx", "s5xx"] as const).map((k) => (
                    <Bar key={k} dataKey={k} stackId="status" fill={`var(--color-${k})`} isAnimationActive={false} />
                  ))}
                </BarChart>
              </ChartContainer>
            </CardContent>
          </Card>

          <div className="grid gap-6 lg:grid-cols-2">
            <Card>
              <CardHeader>
                <CardTitle>CPU</CardTitle>
                <CardDescription>
                  While running, in % of one core (100% = a whole core). Average{" "}
                  {pct(stats.data.totals.cpu_percent)}, peak {pct(stats.data.totals.cpu_peak_percent)}. Gaps:
                  the app was asleep.
                </CardDescription>
              </CardHeader>
              <CardContent>
                <ChartContainer config={cpuConfig} className="aspect-auto h-56 w-full">
                  {/* Bars, not lines: an app that sleeps between minutes has
                      lone points, which a line can't show. */}
                  <ComposedChart data={stats.data.series}>
                    <CartesianGrid vertical={false} />
                    <XAxis dataKey="at" tickFormatter={tick} tickLine={false} axisLine={false} minTickGap={32} />
                    <YAxis tickLine={false} axisLine={false} width={48} unit="%" />
                    <ChartTooltip content={<ChartTooltipContent labelFormatter={(_, p) => tick(p[0]?.payload?.at ?? 0)} />} />
                    <ChartLegend content={<ChartLegendContent />} />
                    <Bar dataKey="cpu_percent" fill="var(--color-cpu_percent)" isAnimationActive={false} />
                    <Line
                      dataKey="cpu_peak_percent"
                      type="monotone"
                      stroke="var(--color-cpu_peak_percent)"
                      strokeWidth={1.5}
                      strokeDasharray="4 3"
                      dot={{ r: 2 }}
                      connectNulls={false}
                      isAnimationActive={false}
                    />
                  </ComposedChart>
                </ChartContainer>
              </CardContent>
            </Card>

            <Card>
              <CardHeader>
                <CardTitle>Memory</CardTitle>
                <CardDescription>
                  While running, all nodes together. Average {mb(stats.data.totals.mem_bytes) ?? "-"} MB, peak{" "}
                  {mb(stats.data.totals.mem_peak_bytes) ?? "-"} MB. Asleep, it uses none.
                </CardDescription>
              </CardHeader>
              <CardContent>
                <ChartContainer config={memConfig} className="aspect-auto h-56 w-full">
                  <ComposedChart
                    data={stats.data.series.map((p) => ({
                      at: p.at,
                      mem_mb: mb(p.mem_bytes),
                      mem_peak_mb: mb(p.mem_peak_bytes),
                    }))}
                  >
                    <CartesianGrid vertical={false} />
                    <XAxis dataKey="at" tickFormatter={tick} tickLine={false} axisLine={false} minTickGap={32} />
                    <YAxis tickLine={false} axisLine={false} width={56} unit=" MB" />
                    <ChartTooltip content={<ChartTooltipContent labelFormatter={(_, p) => tick(p[0]?.payload?.at ?? 0)} />} />
                    <ChartLegend content={<ChartLegendContent />} />
                    <Bar dataKey="mem_mb" fill="var(--color-mem_mb)" isAnimationActive={false} />
                    <Line
                      dataKey="mem_peak_mb"
                      type="monotone"
                      stroke="var(--color-mem_peak_mb)"
                      strokeWidth={1.5}
                      strokeDasharray="4 3"
                      dot={{ r: 2 }}
                      connectNulls={false}
                      isAnimationActive={false}
                    />
                  </ComposedChart>
                </ChartContainer>
              </CardContent>
            </Card>
          </div>

          <div className="grid gap-6 lg:grid-cols-5">
            <Card className="lg:col-span-3">
              <CardHeader>
                <CardTitle>Latency</CardTitle>
                <CardDescription>p95: 95% of requests took at most this long.</CardDescription>
              </CardHeader>
              <CardContent>
                <ChartContainer config={latencyConfig} className="aspect-auto h-56 w-full">
                  <LineChart data={stats.data.series}>
                    <CartesianGrid vertical={false} />
                    <XAxis dataKey="at" tickFormatter={tick} tickLine={false} axisLine={false} minTickGap={32} />
                    <YAxis tickLine={false} axisLine={false} width={48} unit=" ms" />
                    <ChartTooltip content={<ChartTooltipContent labelFormatter={(_, p) => tick(p[0]?.payload?.at ?? 0)} />} />
                    <Line
                      dataKey="p95_ms"
                      type="stepAfter"
                      stroke="var(--color-p95_ms)"
                      strokeWidth={2}
                      dot={false}
                      connectNulls={false}
                      isAnimationActive={false}
                    />
                  </LineChart>
                </ChartContainer>
              </CardContent>
            </Card>

            <Card className="lg:col-span-2">
              <CardHeader>
                <CardTitle>Busiest paths</CardTitle>
              </CardHeader>
              <CardContent>
                {stats.data.paths.length === 0 ? (
                  <p className="text-sm text-muted-foreground">No requests in this range.</p>
                ) : (
                  <Table>
                    <TableHeader>
                      <TableRow>
                        <TableHead>Path</TableHead>
                        <TableHead className="text-right">Requests</TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {stats.data.paths.map((p) => (
                        <TableRow key={p.path}>
                          <TableCell>
                            <code className="font-mono">{p.path}</code>
                          </TableCell>
                          <TableCell className="text-right">{p.requests.toLocaleString()}</TableCell>
                        </TableRow>
                      ))}
                    </TableBody>
                  </Table>
                )}
              </CardContent>
            </Card>
          </div>
        </>
      )}
    </div>
  )
}
