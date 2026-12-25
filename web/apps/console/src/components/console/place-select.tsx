import { useState } from "react"
import { useMe } from "@workspace/api/endpoints/users"
import { Field, FieldLabel } from "@workspace/ui/components/field"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@workspace/ui/components/select"

import { useTeam } from "@/lib/team"

// Not a name a team can have.
const SERVER = "*"

/** Whose settings you may change: each team you own, and for admins the server's. */
export function usePlace() {
  const me = useMe()
  const { team } = useTeam()
  const [picked, pick] = useState<string>()
  const owned = me.data?.teams.filter((t) => t.role === "owner").map((t) => t.name) ?? []
  const places = [...owned, ...(me.data?.admin ? [SERVER] : [])]
  const place = [picked, team, places[0]].find((p) => p && places.includes(p))
  return {
    places,
    place,
    pick,
    /** For the API: none is the server. */
    team: place === SERVER ? undefined : place,
  }
}

/** Chooses between them, if there are several. */
export function PlaceSelect({
  label,
  server,
  of,
}: {
  label: string
  /** What the server's are about. */
  server: string
  of: ReturnType<typeof usePlace>
}) {
  if (of.places.length < 2) return null
  return (
    <Field className="w-72">
      <FieldLabel htmlFor="place">{label}</FieldLabel>
      <Select value={of.place} onValueChange={of.pick}>
        <SelectTrigger id="place">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {of.places.map((p) => (
            <SelectItem key={p} value={p}>
              {p === SERVER ? server : p}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </Field>
  )
}
