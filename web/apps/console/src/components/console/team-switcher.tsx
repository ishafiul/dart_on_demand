import { useNavigate } from "@tanstack/react-router"
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectSeparator,
  SelectTrigger,
  SelectValue,
} from "@workspace/ui/components/select"

import { chooseTeam, useTeam } from "@/lib/team"

// Not names a team can have.
const ALL = "*"
const MANAGE = "+"

/** Which team's apps and resources the console shows. */
export function TeamSwitcher({ onNavigate }: { onNavigate?: () => void }) {
  const { teams, team } = useTeam()
  const navigate = useNavigate()
  // With one team there is nothing to mix.
  const value = team ?? (teams.length === 1 ? teams[0] : ALL)
  return (
    <Select
      value={value}
      onValueChange={(v) => {
        if (v === MANAGE) {
          onNavigate?.()
          void navigate({ to: "/console/teams" })
        } else {
          chooseTeam(v === ALL ? undefined : v)
        }
      }}
    >
      <SelectTrigger aria-label="Team" className="w-full">
        <SelectValue />
      </SelectTrigger>
      <SelectContent position="popper" align="start">
        <SelectGroup>
          <SelectLabel>Show apps of</SelectLabel>
          {teams.length !== 1 && <SelectItem value={ALL}>All teams</SelectItem>}
          {teams.map((t) => (
            <SelectItem key={t} value={t}>
              {t}
            </SelectItem>
          ))}
        </SelectGroup>
        <SelectSeparator />
        <SelectGroup>
          <SelectItem value={MANAGE}>Create or manage teams…</SelectItem>
        </SelectGroup>
      </SelectContent>
    </Select>
  )
}
