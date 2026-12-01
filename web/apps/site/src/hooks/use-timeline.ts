import { useEffect, useRef } from "react"

export type Step = { dt: number }

/**
 * Plays `steps` in a loop while `playing`: each step runs `dt` ms after the
 * one before. `apply` handles a step and `reset` clears the demo before each
 * loop, including the first. Pausing keeps the position; playing again continues from there.
 */
export function useTimeline<TStep extends Step>(
  steps: ReadonlyArray<TStep>,
  playing: boolean,
  apply: (step: TStep) => void,
  reset: () => void
) {
  const handlers = useRef({ apply, reset })
  handlers.current = { apply, reset }
  const next = useRef(0)

  useEffect(() => {
    if (!playing) return
    let timer: ReturnType<typeof setTimeout>
    const tick = () => {
      if (next.current >= steps.length) next.current = 0
      if (next.current === 0) handlers.current.reset()
      handlers.current.apply(steps[next.current])
      next.current += 1
      timer = setTimeout(tick, steps[next.current]?.dt ?? 0)
    }
    timer = setTimeout(tick, next.current === 0 ? 0 : (steps[next.current]?.dt ?? 0))
    return () => clearTimeout(timer)
  }, [playing, steps])
}

/** "12:04:31.043" for a time of day in milliseconds. */
export function clockText(ms: number) {
  return new Date(ms).toISOString().slice(11, 23)
}
