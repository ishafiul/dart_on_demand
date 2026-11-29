import { useRef, useState } from "react"
import { Button } from "@workspace/ui/components/button"
import {
  Panel,
  PanelAction,
  PanelHeader,
  PanelStat,
  PanelStats,
  PanelTitle,
  PanelValue,
} from "@workspace/ui/components/panel"
import { Progress } from "@workspace/ui/components/progress"
import { Status } from "@workspace/ui/components/status"
import { Terminal } from "@workspace/ui/components/terminal"

import { LogLine, type Log } from "./log-line"
import { useDemo } from "@/hooks/use-motion"
import { clockText, useTimeline } from "@/hooks/use-timeline"

type State = {
  state: "asleep" | "starting" | "running"
  label: string
  mem: number
  freed: number | null
  lat: string
  cpu: string
  n: number
}

type BusyStep = {
  dt: number
  log?: Omit<Log, "id" | "time">
  /** Jump the clock, as when nothing happens for a while. */
  skip?: number
  set?: Partial<State>
}

const START: State = {
  state: "asleep",
  label: "Stopped",
  mem: 0,
  freed: null,
  lat: "–",
  cpu: "–",
  n: 0,
}

/** What the node logs for one app: a cold start, warm requests, an idle stop. */
const STEPS: ReadonlyArray<BusyStep> = [
  { dt: 0, log: { ev: "req", app: "my_server", msg: "GET /orders", hl: "cold start" }, set: { state: "starting", label: "Starting" } },
  { dt: 41, log: { ev: "start", app: "my_server", msg: "3368bf4e ready in", hl: "41ms" }, set: { state: "running", label: "Running", mem: 31.2, freed: null } },
  { dt: 60, log: { ev: "req", app: "my_server", msg: "200  GET /orders  44ms  cpu 12ms  mem 36.9MB (+5.7MB)" }, set: { lat: "44 ms", cpu: "12 ms", mem: 36.9, n: 1 } },
  { dt: 260, log: { ev: "req", app: "my_server", msg: "200  GET /orders/17  1.8ms  cpu <1ms  mem 37.0MB (+0.1MB)" }, set: { lat: "1.8 ms", cpu: "<1 ms", mem: 37, n: 2 } },
  { dt: 140, log: { ev: "req", app: "my_server", msg: "200  GET /orders/18  1.4ms  cpu <1ms  mem 37.0MB" }, set: { lat: "1.4 ms", n: 3 } },
  { dt: 120, log: { ev: "req", app: "my_server", msg: "200  POST /orders  2.6ms  cpu 1ms  mem 37.4MB (+0.4MB)" }, set: { lat: "2.6 ms", cpu: "1 ms", mem: 37.4, n: 4 } },
  { dt: 110, log: { ev: "req", app: "my_server", msg: "200  GET /orders/19  1.2ms  cpu <1ms  mem 37.4MB" }, set: { lat: "1.2 ms", cpu: "<1 ms", n: 5 } },
  { dt: 100, log: { ev: "req", app: "my_server", msg: "200  GET /health  0.4ms  cpu <1ms  mem 37.4MB" }, set: { lat: "0.4 ms", n: 6 } },
  { dt: 130, log: { ev: "req", app: "my_server", msg: "200  GET /orders  1.6ms  cpu <1ms  mem 37.5MB" }, set: { lat: "1.6 ms", mem: 37.5, n: 7 } },
  { dt: 700, skip: 60_000, log: { ev: "skip", app: "", msg: "no requests for 60 s" }, set: { label: "Idle" } },
  { dt: 500, log: { ev: "stop", app: "my_server", msg: "idle 60s, ran 61s, stopped in 3ms" }, set: { state: "asleep", label: "Stopped", mem: 0, freed: 37.5, lat: "–", cpu: "–" } },
  { dt: 2600 },
]

const T0 = (12 * 3600 + 4 * 60 + 31) * 1000 + 2
const MAX_LINES = 12

/** Replays every step at once: the picture for reduced motion and SSR. */
function finished() {
  let clock = T0
  let state = START
  const lines: Log[] = []
  for (const [i, s] of STEPS.entries()) {
    clock += s.dt + (s.skip ?? 0)
    if (s.log) lines.push({ ...s.log, id: i, time: clockText(clock) })
    state = { ...state, ...s.set }
  }
  return { state, lines: lines.slice(-MAX_LINES), clock }
}

export function LiveApp() {
  const demo = useDemo<HTMLDivElement>()
  const [view, setView] = useState(finished)
  const ids = useRef(STEPS.length)

  useTimeline(
    STEPS,
    demo.playing,
    (s) => {
      const id = (ids.current += 1)
      setView((v) => {
        const at = v.clock + s.dt + (s.skip ?? 0)
        return {
          clock: at,
          state: { ...v.state, ...s.set },
          lines: s.log
            ? [...v.lines, { ...s.log, id, time: clockText(at) }].slice(-MAX_LINES)
            : v.lines,
        }
      })
    },
    () => setView({ state: START, lines: [], clock: T0 })
  )

  const { state, lines } = view
  return (
    <Panel ref={demo.ref}>
      <PanelHeader>
        <PanelTitle>my_server</PanelTitle>
        <Status state={state.state}>{state.label}</Status>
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
        <PanelStat
          label={
            state.freed ? (
              <span className="text-success">Freed {state.freed} MB</span>
            ) : (
              "Memory"
            )
          }
        >
          <PanelValue>{state.mem ? state.mem.toFixed(1) : "0"} MB</PanelValue>
          <Progress value={(state.mem / 64) * 100} />
        </PanelStat>
        <PanelStat label="Last response">
          <PanelValue>{state.lat}</PanelValue>
        </PanelStat>
        <PanelStat label="CPU for it">
          <PanelValue>{state.cpu}</PanelValue>
        </PanelStat>
        <PanelStat label="Requests">
          <PanelValue>{state.n}</PanelValue>
        </PanelStat>
      </PanelStats>
      <Terminal role="img" aria-label="Example log of one app: a cold start, fast requests, then an idle stop">
        {lines.map((l) => (
          <LogLine key={l.id} line={l} />
        ))}
      </Terminal>
    </Panel>
  )
}
