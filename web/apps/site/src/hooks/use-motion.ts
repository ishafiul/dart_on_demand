import { useEffect, useRef, useState } from "react"

/** True when the user asked the system for less motion. False during SSR. */
export function useReducedMotion() {
  const [reduce, setReduce] = useState(false)
  useEffect(() => {
    const query = matchMedia("(prefers-reduced-motion: reduce)")
    const update = () => setReduce(query.matches)
    update()
    query.addEventListener("change", update)
    return () => query.removeEventListener("change", update)
  }, [])
  return reduce
}

/** Becomes true the first time the element is at least 30% on screen. */
export function useSeen<T extends Element>() {
  const ref = useRef<T>(null)
  const [seen, setSeen] = useState(false)
  useEffect(() => {
    const el = ref.current
    if (!el) return
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          setSeen(true)
          observer.disconnect()
        }
      },
      { threshold: 0.3 }
    )
    observer.observe(el)
    return () => observer.disconnect()
  }, [])
  return [ref, seen] as const
}

/** A demo's play/pause state: it plays once it's been seen, unless the user
 * paused it or asked for reduced motion. */
export function useDemo<T extends Element>() {
  const reduce = useReducedMotion()
  const [ref, seen] = useSeen<T>()
  const [paused, setPaused] = useState(false)
  return {
    ref,
    reduce,
    playing: seen && !paused && !reduce,
    paused,
    toggle: () => setPaused((p) => !p),
  }
}
