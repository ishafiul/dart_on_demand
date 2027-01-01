import { useGetUpdates } from "@workspace/api/endpoints/updates"
import { useMe } from "@workspace/api/endpoints/users"
import { Badge } from "@workspace/ui/components/badge"

/** Marks the Fleet link when there's a newer release, for admins. */
export function UpdateBadge() {
  const me = useMe().data
  const updates = useGetUpdates({
    query: {
      enabled: me?.admin === true && !me.two_step_setup,
      refetchInterval: 5 * 60_000,
    },
  }).data
  if (!updates?.available || updates.target) return null
  return (
    <Badge variant="secondary" className="ml-auto">
      Update
    </Badge>
  )
}
