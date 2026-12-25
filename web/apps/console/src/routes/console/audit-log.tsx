import { Link, createFileRoute } from "@tanstack/react-router"
import { useMe } from "@workspace/api/endpoints/users"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"

import { AuditLog } from "@/components/console/audit-log"
import { PageHeader } from "@/components/page-header"

export const Route = createFileRoute("/console/audit-log")({
  // ?team=acme: that team's, for its owners.
  validateSearch: (s: Record<string, unknown>): { team?: string } =>
    typeof s.team === "string" ? { team: s.team } : {},
  head: () => ({ meta: [{ title: "Audit log · Dart on Demand" }] }),
  component: Log,
})

function Log() {
  const { team } = Route.useSearch()
  const me = useMe()
  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        title={team ? `Audit log of ${team}` : "Audit log"}
        description={
          team
            ? "Who changed the team and its apps, newest first."
            : "Who signed in and who changed what on this server, newest first."
        }
      />
      {!team && me.data && !me.data.admin ? (
        <Alert>
          <AlertDescription>
            Only admins see the server's log. A team's own is on the{" "}
            <Link to="/console/teams">Teams page</Link>, for its owners.
          </AlertDescription>
        </Alert>
      ) : (
        me.data && <AuditLog key={team} team={team} />
      )}
    </div>
  )
}
