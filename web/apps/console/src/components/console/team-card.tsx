import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { Link } from "@tanstack/react-router"
import {
  getListMembersQueryKey,
  getListTeamsQueryKey,
  useAddMember,
  useListMembers,
  useDeleteTeam,
  useRemoveMember,
  useRenameTeam,
} from "@workspace/api/endpoints/teams"
import { getMeQueryKey, useMe } from "@workspace/api/endpoints/users"
import type { MemberDto, TeamDto } from "@workspace/api/model"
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
import { Field, FieldDescription, FieldGroup, FieldLabel } from "@workspace/ui/components/field"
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
import { UserPlus } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { ByName } from "@/components/console/by-name"
import { TeamUsage } from "@/components/console/quotas"
import { ago } from "@/lib/format"
import { chooseTeam, useTeam } from "@/lib/team"

type Role = "owner" | "member"

/** After a change to a team: who is in it, and your teams. */
export function useRefresh(team: string) {
  const queryClient = useQueryClient()
  return () => {
    void queryClient.invalidateQueries({ queryKey: getListMembersQueryKey(team) })
    void queryClient.invalidateQueries({ queryKey: getListTeamsQueryKey() })
    void queryClient.invalidateQueries({ queryKey: getMeQueryKey() })
  }
}

/** A team: who is in it, and what its owners can change. */
export function TeamCard({ team }: { team: TeamDto }) {
  const me = useMe()
  const members = useListMembers(team.name)
  // Lists show only the apps of teams you are in, admins included.
  const mine = me.data?.teams.some((t) => t.name === team.name)
  // Admins act as owners of every team.
  const canManage = team.role === "owner" || me.data?.admin === true
  return (
    <Card>
      <CardHeader>
        <CardTitle className="max-sm:col-span-full">
          {team.name} <Badge variant="outline">{team.role === "owner" ? "Owner" : "Member"}</Badge>
        </CardTitle>
        <CardDescription className="max-sm:col-span-full">
          {members.data
            ? `${members.data.length} ${members.data.length === 1 ? "person" : "people"}`
            : "Loading members…"}
        </CardDescription>
        <CardAction className="max-sm:col-span-full max-sm:col-start-1 max-sm:row-span-1 max-sm:row-start-3 max-sm:mt-2 max-sm:justify-self-start">
          <div className="flex flex-wrap gap-2 sm:justify-end">
            {mine && (
              <Button asChild variant="outline" size="sm">
                <Link to="/console" onClick={() => chooseTeam(team.name)}>
                  Show apps
                </Link>
              </Button>
            )}
            {canManage && (
              <Button asChild variant="outline" size="sm">
                <Link to="/console/audit-log" search={{ team: team.name }}>
                  Audit log
                </Link>
              </Button>
            )}
            {canManage && <AddMember team={team.name} />}
            {canManage && <RenameTeam team={team.name} />}
            {canManage && <DeleteTeam team={team.name} />}
          </div>
        </CardAction>
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-6">
        {members.isPending ? (
          <Skeleton className="h-20 w-full" />
        ) : members.isLoadingError ? (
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

function RenameTeam({ team }: { team: string }) {
  const [open, setOpen] = useState(false)
  const rename = useRenameTeam()
  const queryClient = useQueryClient()
  const chosen = useTeam().team === team
  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const name = String(new FormData(e.currentTarget).get("name") ?? "").trim()
    rename.mutate(
      { team, data: { name } },
      {
        onSuccess: () => {
          if (chosen) chooseTeam(name)
          setOpen(false)
          void queryClient.invalidateQueries()
        },
      }
    )
  }
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        setOpen(o)
        rename.reset()
      }}
    >
      <DialogTrigger asChild>
        <Button variant="outline" size="sm">
          Rename
        </Button>
      </DialogTrigger>
      <DialogContent>
        <form onSubmit={submit} className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>Rename {team}</DialogTitle>
            <DialogDescription>
              Its apps keep their addresses. Commands with{" "}
              <code className="font-mono">--team {team}</code>, also in CI, need the new name.
            </DialogDescription>
          </DialogHeader>
          {rename.isError && <ApiErrorAlert error={rename.error} />}
          <Field>
            <FieldLabel htmlFor="new-team-name">Name</FieldLabel>
            <FieldDescription id="new-team-name-hint">Letters, digits, - and _. At most 64.</FieldDescription>
            <Input
              id="new-team-name"
              name="name"
              font="mono"
              required
              maxLength={64}
              pattern="[A-Za-z0-9_\-]+"
              aria-describedby="new-team-name-hint"
              spellCheck={false}
              autoComplete="off"
              defaultValue={team}
            />
          </Field>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={rename.isPending}>
              {rename.isPending ? "Renaming…" : "Rename"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function DeleteTeam({ team }: { team: string }) {
  const remove = useDeleteTeam()
  const queryClient = useQueryClient()
  return (
    <ByName
      name={team}
      size="sm"
      action="Delete team"
      title={`Delete ${team}?`}
      text="Everyone in it leaves it, and API tokens for it stop working. A team that still has apps can't be deleted: move or delete them first."
      pending={remove.isPending}
      error={remove.error}
      reset={remove.reset}
      run={() =>
        remove.mutate({ team }, { onSuccess: () => void queryClient.invalidateQueries() })
      }
    />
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

