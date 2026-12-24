import { useSyncExternalStore } from "react"
import { useMe } from "@workspace/api/endpoints/users"

const KEY = "team"
const listeners = new Set<() => void>()
// Kept here too: storage can be blocked.
let chosen: string | undefined

function read() {
  if (chosen === undefined) {
    try {
      chosen = localStorage.getItem(KEY) ?? ""
    } catch {
      chosen = ""
    }
  }
  return chosen
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/** Shows only this team's apps and resources from now on; undefined: every team's. */
export function chooseTeam(team: string | undefined) {
  chosen = team ?? ""
  try {
    if (team) localStorage.setItem(KEY, team)
    else localStorage.removeItem(KEY)
  } catch {
    // Storage blocked: the choice still counts until the page is reloaded.
  }
  listeners.forEach((l) => l())
}

/** Your teams, and the one chosen in the sidebar (undefined: all of them). */
export function useTeam() {
  const stored = useSyncExternalStore(subscribe, read, () => "")
  const teams = useMe().data?.teams.map((t) => t.name) ?? []
  // A team you left, or another account's: all.
  const team = teams.includes(stored) ? stored : undefined
  return { teams, team, /** Lists mix several teams. */ mixed: team === undefined && teams.length > 1 }
}
