import { useEffect, useRef, useState } from "react"
import { Button } from "@workspace/ui/components/button"
import {
  Panel,
  PanelAction,
  PanelFooter,
  PanelHeader,
  PanelTitle,
} from "@workspace/ui/components/panel"
import { Progress } from "@workspace/ui/components/progress"
import { RequestLane } from "@workspace/ui/components/request-lane"
import { Status } from "@workspace/ui/components/status"

import { useDemo } from "@/hooks/use-motion"

/** How often each app gets a request, and how much memory it uses running. */
const APPS = [
  { name: "orders", weight: 5, mb: 37 },
  { name: "chat", weight: 4, mb: 44 },
  { name: "billing", weight: 2, mb: 31 },
  { name: "auth", weight: 3, mb: 28 },
  { name: "search", weight: 2, mb: 52 },
  { name: "webhooks", weight: 1, mb: 24 },
  { name: "images", weight: 1, mb: 61 },
] as const

const MAX_MB = 64
/** Shorter than the real idle timeout (20 s), so the demo shows apps sleeping. */
const IDLE_MS = 3200

type App = {
  name: string
  mb: number
  up: boolean
  last: number
  state: "asleep" | "starting" | "running"
  label: string
  mem: number
  freed: boolean
  pulse: number
  hit: boolean
}

const asleep = (a: (typeof APPS)[number]): App => ({
  name: a.name,
  mb: a.mb,
  up: false,
  last: 0,
  state: "asleep",
  label: "asleep",
  mem: 0,
  freed: false,
  pulse: 0,
  hit: false,
})

/** A still picture: three apps running, the rest asleep. */
const SNAPSHOT: App[] = APPS.map((a, i) =>
  i < 3
    ? { ...asleep(a), up: true, state: "running", label: `${(1 + i * 0.3).toFixed(1)} ms`, mem: a.mb }
    : asleep(a)
)

const ms = (min: number, max: number) => min + Math.random() * (max - min)

/**
 * The hero's live view of a team's apps: requests wake sleeping apps (a cold
 * start), running apps answer in milliseconds, and quiet apps go back to
 * sleep and give their memory back.
 */
export function AppFleet() {
  const demo = useDemo<HTMLDivElement>()
  const apps = useRef<App[]>(SNAPSHOT.map((a) => ({ ...a })))
  const [, render] = useState(0)

  useEffect(() => {
    if (!demo.playing) return
    const timers = new Set<ReturnType<typeof setTimeout>>()
    const later = (delay: number, fn: () => void) => {
      const t = setTimeout(() => {
        timers.delete(t)
        fn()
        render((n) => n + 1)
      }, delay)
      timers.add(t)
    }
    const bag = APPS.flatMap((a, i) => Array<number>(a.weight).fill(i))

    const hit = (app: App) => {
      app.pulse += 1
      later(220, () => {
        app.hit = true
        app.last = performance.now()
        later(90, () => (app.hit = false))
        if (app.up) {
          app.label = `${ms(0.4, 2.6).toFixed(1)} ms`
          return
        }
        app.up = true
        app.state = "starting"
        app.label = "starting"
        app.freed = false
        later(45, () => {
          app.state = "running"
          app.label = `cold ${Math.round(ms(26, 34))} ms`
          app.mem = app.mb
        })
      })
    }

    const tick = () => {
      hit(apps.current[bag[Math.floor(Math.random() * bag.length)]])
      if (Math.random() < 0.35) {
        later(60, () => hit(apps.current[bag[Math.floor(Math.random() * bag.length)]]))
      }
      later(ms(160, 540), tick)
    }
    const sleep = setInterval(() => {
      const now = performance.now()
      for (const app of apps.current) {
        if (app.up && now - app.last > IDLE_MS) {
          app.up = false
          app.state = "asleep"
          app.label = "asleep"
          app.mem = 0
          app.freed = true
          later(1100, () => (app.freed = false))
        }
      }
      render((n) => n + 1)
    }, 250)

    const start = performance.now()
    for (const app of apps.current) if (app.up) app.last = start
    tick()
    return () => {
      timers.forEach(clearTimeout)
      clearInterval(sleep)
    }
  }, [demo.playing])

  const running = apps.current.filter((a) => a.up)
  const inUse = running.reduce((sum, a) => sum + a.mem, 0)

  return (
    <Panel ref={demo.ref}>
      <PanelHeader>
        <PanelTitle>my-team</PanelTitle>
        <PanelAction>
          <span className="font-mono text-xs text-muted-foreground tabular-nums">
            {running.length} running · {inUse} MB
          </span>
          {!demo.reduce && (
            <Button variant="ghost" size="sm" onClick={demo.toggle}>
              {demo.paused ? "Play" : "Pause"}
            </Button>
          )}
        </PanelAction>
      </PanelHeader>
      <div aria-hidden="true" className="flex flex-col gap-2 px-4 py-3">
        {apps.current.map((app) => (
          <div key={app.name} className="flex items-center">
            <RequestLane pulse={app.pulse} className="w-9 shrink-0 sm:w-14" />
            <div
              data-hit={app.hit}
              className="flex h-9 min-w-0 flex-1 items-center gap-2.5 rounded-lg border bg-background px-2.5 text-xs transition-colors duration-500 data-[hit=true]:border-success data-[hit=true]:duration-75"
            >
              <span className="w-16 shrink-0 truncate font-mono">{app.name}</span>
              <Status state={app.state} size="sm">
                {app.label}
              </Status>
              <Progress value={(app.mem / MAX_MB) * 100} className="min-w-6 flex-1" />
              <span
                data-freed={app.freed}
                className="w-14 shrink-0 text-right font-mono whitespace-nowrap text-muted-foreground tabular-nums data-[freed=true]:text-success"
              >
                {app.freed ? `−${app.mb} MB` : `${app.mem} MB`}
              </span>
            </div>
          </div>
        ))}
      </div>
      <PanelFooter size="sm">
        <span>Asleep apps use no memory</span>
        <span className="font-mono tabular-nums">
          {apps.current.length - running.length} asleep
        </span>
      </PanelFooter>
    </Panel>
  )
}
