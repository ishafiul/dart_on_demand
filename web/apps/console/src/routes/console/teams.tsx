import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { Link, createFileRoute } from "@tanstack/react-router"
import {
  getListInvitationsQueryKey,
  getListMembersQueryKey,
  getListTeamsQueryKey,
  useAcceptInvitation,
  useAddMember,
  useCreateTeam,
  useDeclineInvitation,
  useListInvitations,
  useListMembers,
  useListTeams,
  useRemoveMember,
} from "@workspace/api/endpoints/teams"
import { getMeQueryKey, useMe } from "@workspace/api/endpoints/users"
import type { InvitationDto, MemberDto, TeamDto } from "@workspace/api/model"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@workspace/ui/components/alert-dialog"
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
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@workspace/ui/components/select"
import { Skeleton } from "@workspace/ui/components/skeleton"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@workspace/ui/components/table"
import { Plus, UserPlus } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { TeamUsage } from "@/components/console/quotas"
import { PageHeader } from "@/components/page-header"
import { ago } from "@/lib/format"
import { chooseTeam } from "@/lib/team"

export const Route = createFileRoute("/console/teams")({
  head: () => ({ meta: [{ title: "Teams · Dart on Demand" }] }),
  component: Teams,
})

type Role = "owner" | "member"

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
      ) : teams.isError ? (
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
  if (invitations.isError) return <ApiErrorAlert error={invitations.error} />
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
        <CardTitle>
          Join {team}? <Badge variant="outline">{role === "owner" ? "Owner" : "Member"}</Badge>
        </CardTitle>
        <CardDescription>
          {owners.join(", ") || "Its owner"} added you {ago(invited_at)}. Only join a team you
          know: its members can see and change the apps you deploy to it.
        </CardDescription>
        <CardAction>
          <div className="flex flex-wrap justify-end gap-2">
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

function useRefresh(team: string) {
  const queryClient = useQueryClient()
  return () => {
    void queryClient.invalidateQueries({ queryKey: getListMembersQueryKey(team) })
    void queryClient.invalidateQueries({ queryKey: getListTeamsQueryKey() })
    void queryClient.invalidateQueries({ queryKey: getMeQueryKey() })
  }
}

function TeamCard({ team }: { team: TeamDto }) {
  const me = useMe()
  const members = useListMembers(team.name)
  // Lists show only the apps of teams you are in, admins included.
  const mine = me.data?.teams.some((t) => t.name === team.name)
  // Admins act as owners of every team.
  const canManage = team.role === "owner" || me.data?.admin === true
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          {team.name} <Badge variant="outline">{team.role === "owner" ? "Owner" : "Member"}</Badge>
        </CardTitle>
        <CardDescription>
          {members.data
            ? `${members.data.length} ${members.data.length === 1 ? "person" : "people"}`
            : "Loading members…"}
        </CardDescription>
        <CardAction>
          <div className="flex flex-wrap justify-end gap-2">
            {mine && (
              <Button asChild variant="outline" size="sm">
                <Link to="/console" onClick={() => chooseTeam(team.name)}>
                  Show apps
                </Link>
              </Button>
            )}
            {canManage && <AddMember team={team.name} />}
          </div>
        </CardAction>
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-6">
        {members.isPending ? (
          <Skeleton className="h-20 w-full" />
        ) : members.isError ? (
          <ApiErrorAlert error={members.error} />
        ) : (
          <Table aria-label={`Members of ${team.name}`}>
            <TableHeader>
              <TableRow>
                <TableHead>Email</TableHead>
                <TableHead>Role</TableHead>
                <TableHead>Added</TableHead>
                <TableHead>
                  <span className="sr-only">Actions</span>
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {members.data.map((m) => (
                <MemberRow
                  key={m.email}
                  team={team.name}
                  member={m}
                  isMe={m.email === me.data?.email}
                  canManage={canManage}
                />
              ))}
            </TableBody>
          </Table>
        )}
        <TeamUsage team={team.name} />
        </div>
      </CardContent>
    </Card>
  )
}

function MemberRow({
  team,
  member,
  isMe,
  canManage,
}: {
  team: string
  member: MemberDto
  isMe: boolean
  canManage: boolean
}) {
  const setRole = useAddMember()
  const refresh = useRefresh(team)
  return (
    <TableRow>
      <TableHead scope="row">
        <span className="font-medium">{member.email}</span>
        {isMe && <span className="text-muted-foreground"> (you)</span>}
        {member.pending && (
          <Badge variant="secondary" className="ml-2">
            Hasn't accepted yet
          </Badge>
        )}
      </TableHead>
      <TableCell>
        {canManage ? (
          <div className="flex flex-col gap-1">
            <Select
              value={member.role}
              disabled={setRole.isPending}
              onValueChange={(role) =>
                setRole.mutate(
                  { team, data: { email: member.email, role: role as Role } },
                  { onSuccess: refresh }
                )
              }
            >
              <SelectTrigger size="sm" aria-label={`Role of ${member.email}`}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="member">Member</SelectItem>
                <SelectItem value="owner">Owner</SelectItem>
              </SelectContent>
            </Select>
            {setRole.isError && (
              <p role="alert" className="text-xs text-destructive">
                {setRole.error.message}
              </p>
            )}
          </div>
        ) : (
          <span className="text-muted-foreground">
            {member.role === "owner" ? "Owner" : "Member"}
          </span>
        )}
      </TableCell>
      <TableCell>
        <span className="text-muted-foreground">{ago(member.added_at)}</span>
      </TableCell>
      <TableCell className="text-right">
        {(isMe || canManage) && <RemoveMember team={team} email={member.email} isMe={isMe} />}
      </TableCell>
    </TableRow>
  )
}

function RemoveMember({ team, email, isMe }: { team: string; email: string; isMe: boolean }) {
  const remove = useRemoveMember()
  const refresh = useRefresh(team)
  return (
    <AlertDialog onOpenChange={(o) => o && remove.reset()}>
      <AlertDialogTrigger asChild>
        <Button variant="ghost" size="sm">
          {isMe ? "Leave" : "Remove"}
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>
            {isMe ? `Leave ${team}?` : `Remove ${email} from ${team}?`}
          </AlertDialogTitle>
          <AlertDialogDescription>
            {isMe
              ? "You lose access to its apps until an owner adds you again."
              : "They lose access to its apps. Their account stays."}
          </AlertDialogDescription>
        </AlertDialogHeader>
        {remove.isError && <ApiErrorAlert error={remove.error} />}
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            variant="destructive"
            disabled={remove.isPending}
            onClick={(e) => {
              e.preventDefault()
              remove.mutate({ team, email }, { onSuccess: refresh })
            }}
          >
            {isMe ? "Leave team" : "Remove"}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}

function AddMember({ team }: { team: string }) {
  const [open, setOpen] = useState(false)
  const [role, setRole] = useState<Role>("member")
  const add = useAddMember()
  const refresh = useRefresh(team)

  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const email = String(new FormData(e.currentTarget).get("email") ?? "")
    add.mutate(
      { team, data: { email, role } },
      {
        onSuccess: () => {
          refresh()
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
        if (o) {
          add.reset()
          setRole("member")
        }
      }}
    >
      <DialogTrigger asChild>
        <Button variant="outline" size="sm">
          <UserPlus />
          Add person
        </Button>
      </DialogTrigger>
      <DialogContent>
        <form onSubmit={submit} className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>Add someone to {team}</DialogTitle>
            <DialogDescription>
              They need an account on this server. Admins invite new people
              under Users. They're in once they accept, on their Teams page.
            </DialogDescription>
          </DialogHeader>
          {add.isError && (
            <Alert variant="destructive">
              <AlertDescription>{add.error.message}</AlertDescription>
            </Alert>
          )}
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor={`add-${team}-email`}>Email</FieldLabel>
              <Input
                id={`add-${team}-email`}
                name="email"
                type="email"
                required
                spellCheck={false}
                autoComplete="off"
              />
            </Field>
            <Field>
              <FieldLabel htmlFor={`add-${team}-role`}>Role</FieldLabel>
              <Select value={role} onValueChange={(r) => setRole(r as Role)}>
                <SelectTrigger id={`add-${team}-role`}>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="member">Member: deploys and manages apps</SelectItem>
                  <SelectItem value="owner">Owner: also manages members</SelectItem>
                </SelectContent>
              </Select>
            </Field>
          </FieldGroup>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={add.isPending}>
              {add.isPending ? "Adding…" : "Add to team"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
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
