import { useRef, useState } from "react"
import { Button } from "@workspace/ui/components/button"
import {
  Panel,
  PanelAction,
  PanelFooter,
  PanelHeader,
  PanelStat,
  PanelStats,
  PanelTitle,
  PanelValue,
} from "@workspace/ui/components/panel"
import { Status } from "@workspace/ui/components/status"
import {
  Terminal,
  TerminalLabel,
  TerminalLine,
} from "@workspace/ui/components/terminal"

import { useDemo } from "@/hooks/use-motion"
import { clockText, useTimeline } from "@/hooks/use-timeline"

const OLD = "a91f02c4"
const NEW = "3368bf4e"

type Term = { kind: "cmd" | "out" | "ok"; text: string }
type Req = { method: string; path: string; ms: string; on: "old" | "new"; note?: string }

type DeployStep = {
  dt: number
  term?: Term
  req?: Req
  sys?: string
  /** Extra time that passes in the terminal, such as a build. */
  wait?: number
  set?: Partial<Pick<View, "state" | "live" | "slow">>
}

type View = {
  clock: number
  term: Array<Term & { id: number }>
  traffic: Array<{ id: number; time: string; req?: Req; sys?: string }>
  state: "running" | "draining"
  live: "old" | "switching" | "new"
  served: number
  slow: string
}

/** A deploy while traffic flows: requests already running finish on the old
 * version, the next request waits for the new one to start, none fail. */
const STEPS: ReadonlyArray<DeployStep> = [
  { dt: 0, term: { kind: "cmd", text: "dod deploy" } },
  { dt: 150, req: { method: "GET", path: "/orders", ms: "1.4ms", on: "old" } },
  { dt: 150, req: { method: "GET", path: "/orders/17", ms: "1.2ms", on: "old" } },
  { dt: 110, term: { kind: "out", text: "building my_server (bin/server.dart) with Dart 3.14.1" } },
  { dt: 150, req: { method: "POST", path: "/orders", ms: "2.6ms", on: "old" } },
  { dt: 140, req: { method: "GET", path: "/health", ms: "0.4ms", on: "old" } },
  { dt: 150, term: { kind: "ok", text: "built in 1.9 s" }, wait: 1700 },
  { dt: 130, req: { method: "GET", path: "/orders/18", ms: "1.3ms", on: "old" } },
  { dt: 140, term: { kind: "ok", text: `uploaded ${NEW} (1.6 MB)` }, wait: 300 },
  { dt: 130, req: { method: "GET", path: "/orders/19", ms: "1.1ms", on: "old" } },
  { dt: 140, term: { kind: "ok", text: `my_server: version ${NEW} is live` } },
  { dt: 60, sys: `switching to ${NEW} · 2 requests finishing on ${OLD}`, set: { state: "draining", live: "switching" } },
  { dt: 80, req: { method: "POST", path: "/pay", ms: "8.4ms", on: "old", note: "finished on old" } },
  { dt: 30, req: { method: "GET", path: "/orders/20", ms: "3.1ms", on: "old", note: "finished on old" } },
  { dt: 20, sys: `${NEW} started in 31 ms` },
  { dt: 30, req: { method: "GET", path: "/orders", ms: "42ms", on: "new", note: "waited for the start" }, set: { state: "running", live: "new", slow: "42 ms" } },
  { dt: 140, req: { method: "GET", path: "/orders/21", ms: "1.5ms", on: "new" } },
  { dt: 130, req: { method: "POST", path: "/orders", ms: "2.4ms", on: "new" } },
  { dt: 140, req: { method: "GET", path: "/health", ms: "0.4ms", on: "new" } },
  { dt: 130, req: { method: "GET", path: "/orders/22", ms: "1.3ms", on: "new" } },
  { dt: 150, req: { method: "GET", path: "/orders/23", ms: "1.2ms", on: "new" } },
  { dt: 2800 },
]

const T0 = (12 * 3600 + 9 * 60 + 4) * 1000 + 118
const MAX_LINES = 12
const START: View = { clock: T0, term: [], traffic: [], state: "running", live: "old", served: 0, slow: "–" }

function step(v: View, s: DeployStep, id: number): View {
  const at = v.clock + s.dt
  const next = { ...v, ...s.set, clock: at + (s.wait ?? 0) }
  if (s.term) next.term = [...v.term, { ...s.term, id }].slice(-MAX_LINES)
  if (s.req || s.sys) {
    next.traffic = [...v.traffic, { id, time: clockText(at), req: s.req, sys: s.sys }].slice(-MAX_LINES)
  }
  if (s.req) next.served = v.served + 1
  return next
}

const finished = () => STEPS.reduce((v, s, i) => step(v, s, i), START)

const LIVE = {
  old: { text: OLD, tone: "default" },
  switching: { text: "switching…", tone: "warning" },
  new: { text: NEW, tone: "success" },
} as const

export function DeployDemo() {
  const demo = useDemo<HTMLDivElement>()
  const [view, setView] = useState(finished)
  const ids = useRef(STEPS.length)

  useTimeline(
    STEPS,
    demo.playing,
    (s) => {
      const id = (ids.current += 1)
      setView((v) => step(v, s, id))
    },
    () => setView(START)
  )

  return (
    <Panel ref={demo.ref}>
      <PanelHeader>
        <PanelTitle>my_server</PanelTitle>
        <Status state={view.state}>
          {view.state === "draining" ? "Switching" : "Serving"}
        </Status>
        <PanelAction>
          <span className="hidden font-mono text-xs text-muted-foreground sm:inline">
            my-server.my-team.dod.run
          </span>
          {!demo.reduce && (
            <Button variant="ghost" size="sm" onClick={demo.toggle}>
              {demo.paused ? "Play" : "Pause"}
            </Button>
          )}
        </PanelAction>
      </PanelHeader>
      <PanelStats>
        <PanelStat label="Live version">
          <PanelValue tone={LIVE[view.live].tone}>{LIVE[view.live].text}</PanelValue>
        </PanelStat>
        <PanelStat label="Requests served">
          <PanelValue>{view.served}</PanelValue>
        </PanelStat>
        <PanelStat label="Failed">
          <PanelValue>0</PanelValue>
        </PanelStat>
        <PanelStat label="Downtime">
          <PanelValue>0 s</PanelValue>
        </PanelStat>
      </PanelStats>
      <div className="grid bg-terminal md:grid-cols-5">
        <div className="md:col-span-2">
          <TerminalLabel>Your terminal</TerminalLabel>
          <Terminal role="img" aria-label="Example terminal running dod deploy">
            {view.term.map((t) => (
              <TerminalLine key={t.id}>
                <span className="min-w-0 flex-1 truncate">
                  {t.kind === "cmd" && <span className="text-terminal-muted">$ </span>}
                  {t.kind === "ok" && <span className="text-terminal-success">✓ </span>}
                  <span className={t.text.includes("is live") ? "text-terminal-success" : undefined}>
                    {t.text}
                  </span>
                </span>
              </TerminalLine>
            ))}
          </Terminal>
        </div>
        <div className="border-t border-terminal-border md:col-span-3 md:border-t-0 md:border-l">
          <TerminalLabel>Live traffic</TerminalLabel>
          <Terminal role="img" aria-label="Example requests served during the deploy, none failing">
            {view.traffic.map((l) =>
              l.sys ? (
                <TerminalLine key={l.id} tone="info">
                  <span className="hidden text-terminal-muted tabular-nums sm:inline">{l.time}</span>
                  <span className="min-w-0 flex-1 truncate">{l.sys}</span>
                </TerminalLine>
              ) : l.req ? (
                <TerminalLine key={l.id}>
                  <span className="hidden text-terminal-muted tabular-nums sm:inline">{l.time}</span>
                  <span className="text-terminal-success">200</span>
                  <span className="min-w-0 flex-1 truncate">
                    {l.req.method} {l.req.path}
                  </span>
                  <span className="w-12 shrink-0 text-right">{l.req.ms}</span>
                  <span
                    data-on={l.req.on}
                    className="shrink-0 self-center rounded border border-terminal-border px-1.5 leading-4 text-terminal-muted data-[on=new]:border-terminal-success data-[on=new]:text-terminal-success"
                  >
                    {l.req.on === "old" ? OLD : NEW}
                  </span>
                  {l.req.note && (
                    <span className="hidden shrink-0 text-terminal-muted italic xl:inline">
                      {l.req.note}
                    </span>
                  )}
                </TerminalLine>
              ) : null
            )}
          </Terminal>
        </div>
      </div>
      <PanelFooter>
        <span>Slowest request during the deploy</span>
        <span className="font-mono font-semibold text-foreground tabular-nums">{view.slow}</span>
      </PanelFooter>
    </Panel>
  )
}
