import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { createFileRoute } from "@tanstack/react-router"
import {
  getListInvitationsQueryKey,
  getListTeamsQueryKey,
  useAcceptInvitation,
  useCreateTeam,
  useDeclineInvitation,
  useListInvitations,
  useListTeams,
} from "@workspace/api/endpoints/teams"
import { getMeQueryKey } from "@workspace/api/endpoints/users"
import type { InvitationDto } from "@workspace/api/model"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import { Badge } from "@workspace/ui/components/badge"
import { Button } from "@workspace/ui/components/button"
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@workspace/ui/components/dialog"
import { Field, FieldDescription, FieldLabel } from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
import { Skeleton } from "@workspace/ui/components/skeleton"
import { Plus } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { TeamCard, useRefresh } from "@/components/console/team-card"
import { PageHeader } from "@/components/page-header"
import { ago } from "@/lib/format"

export const Route = createFileRoute("/console/teams")({
  head: () => ({ meta: [{ title: "Teams · Dart on Demand" }] }),
  component: Teams,
})

function Teams() {
  const teams = useListTeams()
  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        title="Teams"
        description="Teams own apps. Members deploy, roll back and set secrets; owners also manage who's in."
        action={<NewTeam />}
      />
      <Invitations />
      {teams.isPending ? (
        <Skeleton className="h-40 w-full" />
      ) : teams.isLoadingError ? (
        <ApiErrorAlert error={teams.error} />
      ) : teams.data.length === 0 ? (
        <Card>
          <CardContent>
            <p className="text-sm text-muted-foreground">
              You're not in any team. Create one, or ask a team's owner to add you.
            </p>
          </CardContent>
        </Card>
      ) : (
        teams.data.map((t) => <TeamCard key={t.name} team={t} />)
      )}
    </div>
  )
}

/** Teams that added you: nothing of theirs is yours until you accept. */
function Invitations() {
  const invitations = useListInvitations()
  if (invitations.isLoadingError) return <ApiErrorAlert error={invitations.error} />
  return invitations.data?.map((i) => <InvitationCard key={i.team} invitation={i} />)
}

function InvitationCard({ invitation }: { invitation: InvitationDto }) {
  const { team, role, owners, invited_at } = invitation
  const refreshTeam = useRefresh(team)
  const queryClient = useQueryClient()
  const onSuccess = () => {
    refreshTeam()
    void queryClient.invalidateQueries({ queryKey: getListInvitationsQueryKey() })
  }
  const accept = useAcceptInvitation()
  const decline = useDeclineInvitation()
  const error = accept.error ?? decline.error
  const busy = accept.isPending || decline.isPending
  return (
    <Card>
      <CardHeader>
        <CardTitle className="max-sm:col-span-full">
          Join {team}? <Badge variant="outline">{role === "owner" ? "Owner" : "Member"}</Badge>
        </CardTitle>
        <CardDescription className="max-sm:col-span-full">
          {owners.join(", ") || "Its owner"} added you {ago(invited_at)}. Only join a team you
          know: its members can see and change the apps you deploy to it.
        </CardDescription>
        <CardAction className="max-sm:col-span-full max-sm:col-start-1 max-sm:row-span-1 max-sm:row-start-3 max-sm:mt-2 max-sm:justify-self-start">
          <div className="flex flex-wrap gap-2 sm:justify-end">
            <Button
              variant="outline"
              size="sm"
              disabled={busy}
              onClick={() => decline.mutate({ team }, { onSuccess })}
            >
              Decline
            </Button>
            <Button
              size="sm"
              disabled={busy}
              onClick={() => accept.mutate({ team }, { onSuccess })}
            >
              Join team
            </Button>
          </div>
        </CardAction>
      </CardHeader>
      {error && (
        <CardContent>
          <ApiErrorAlert error={error} />
        </CardContent>
      )}
    </Card>
  )
}

function NewTeam() {
  const [open, setOpen] = useState(false)
  const create = useCreateTeam()
  const queryClient = useQueryClient()

  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const name = String(new FormData(e.currentTarget).get("name") ?? "").trim()
    create.mutate(
      { data: { name } },
      {
        onSuccess: () => {
          void queryClient.invalidateQueries({ queryKey: getListTeamsQueryKey() })
          void queryClient.invalidateQueries({ queryKey: getMeQueryKey() })
          setOpen(false)
        },
      }
    )
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        setOpen(o)
        if (o) create.reset()
      }}
    >
      <DialogTrigger asChild>
        <Button>
          <Plus />
          New team
        </Button>
      </DialogTrigger>
      <DialogContent>
        <form onSubmit={submit} className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>New team</DialogTitle>
            <DialogDescription>
              You'll be its owner. Deploy to it with{" "}
              <code className="font-mono">dod deploy --team &lt;name&gt;</code>.
            </DialogDescription>
          </DialogHeader>
          {create.isError && (
            <Alert variant="destructive">
              <AlertDescription>{create.error.message}</AlertDescription>
            </Alert>
          )}
          <Field>
            <FieldLabel htmlFor="team-name">Name</FieldLabel>
            <FieldDescription id="team-name-hint">
              Letters, digits, - and _. At most 64.
            </FieldDescription>
            <Input
              id="team-name"
              name="name"
              font="mono"
              required
              maxLength={64}
              pattern="[A-Za-z0-9_\-]+"
              aria-describedby="team-name-hint"
              spellCheck={false}
              autoComplete="off"
              placeholder="acme"
            />
          </Field>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={create.isPending}>
              {create.isPending ? "Creating…" : "Create team"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
