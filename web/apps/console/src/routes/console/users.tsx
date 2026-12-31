import { useId, useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { createFileRoute, useNavigate } from "@tanstack/react-router"
import {
  getListUsersQueryKey,
  useCreateUser,
  useDeleteUser,
  useInviteUser,
  useListUsers,
  useMe,
  useUpdateUser,
} from "@workspace/api/endpoints/users"
import {
  useGetTwoStepRule,
  useResetTwoStep,
  useSetTwoStepRule,
} from "@workspace/api/endpoints/two-step"
import type { Account, Required } from "@workspace/api/model"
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
import { Card, CardContent } from "@workspace/ui/components/card"
import { Checkbox } from "@workspace/ui/components/checkbox"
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
  TableCaption,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@workspace/ui/components/table"
import { UserPlus } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { CopyField } from "@/components/copy-field"
import { PageHeader } from "@/components/page-header"
import { ago } from "@/lib/format"

export const Route = createFileRoute("/console/users")({
  // ?invite=bob@example.com opens the invite form for them (the link in an
  // invite request's email).
  validateSearch: (s: Record<string, unknown>): { invite?: string } =>
    typeof s.invite === "string" ? { invite: s.invite } : {},
  head: () => ({ meta: [{ title: "Users · Dart on Demand" }] }),
  component: Users,
})

function Users() {
  const me = useMe()
  const users = useListUsers({ query: { enabled: me.data?.admin === true } })

  if (me.data && !me.data.admin) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title="Users" description="Accounts on this server." />
        <Alert>
          <AlertDescription>
            Only admins manage accounts. Ask an admin to invite people.
          </AlertDescription>
        </Alert>
      </div>
    )
  }

  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        title="Users"
        description="Everyone who can sign in. Each person gets a personal team; invite links work once, for 7 days."
        action={<InviteUser />}
      />
      <TwoStepRule />
      {users.isPending ? (
        <Skeleton className="h-32 w-full" />
      ) : users.isLoadingError ? (
        <ApiErrorAlert error={users.error} />
      ) : (
        <Card>
          <CardContent>
            <Table>
              <TableCaption>
                {users.data.length} {users.data.length === 1 ? "account" : "accounts"}
              </TableCaption>
              <TableHeader>
                <TableRow>
                  <TableHead>Email</TableHead>
                  <TableHead>Status</TableHead>
                  <TableHead>Teams</TableHead>
                  <TableHead>Added</TableHead>
                  <TableHead>
                    <span className="sr-only">Actions</span>
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {users.data.map((u) => (
                  <UserRow key={u.id} user={u} isMe={u.id === me.data?.id} />
                ))}
              </TableBody>
            </Table>
          </CardContent>
        </Card>
      )}
    </div>
  )
}

function UserRow({ user, isMe }: { user: Account; isMe: boolean }) {
  return (
    <TableRow>
      <TableHead scope="row">
        <span className="font-medium">{user.email}</span>
        {isMe && <span className="text-muted-foreground"> (you)</span>}
      </TableHead>
      <TableCell>
        <div className="flex flex-wrap gap-1">
          {user.admin && <Badge>Admin</Badge>}
          {user.has_password || user.signs_in_with.length > 0 ? (
            <Badge variant="outline">Active</Badge>
          ) : (
            <Badge variant="secondary">Invited</Badge>
          )}
          {user.signs_in_with.map((s) => (
            <Badge key={s} variant="outline">
              {s}
            </Badge>
          ))}
          {user.two_step && <Badge variant="outline">Two-step</Badge>}
        </div>
      </TableCell>
      <TableCell>
        <span className="text-muted-foreground">
          {user.teams.length ? user.teams.join(", ") : "None"}
        </span>
      </TableCell>
      <TableCell>
        <span className="text-muted-foreground">{ago(user.created_at)}</span>
      </TableCell>
      <TableCell className="text-right">
        <div className="flex flex-wrap justify-end gap-1">
          <NewLink email={user.email} invited={!user.has_password} />
          <NewAddress email={user.email} />
          {!isMe && user.two_step && <ResetTwoStep email={user.email} />}
          {!isMe && <ToggleAdmin user={user} />}
          {!isMe && <RemoveUser user={user} />}
        </div>
      </TableCell>
    </TableRow>
  )
}

function InviteUser() {
  const { invite } = Route.useSearch()
  const navigate = useNavigate()
  const [open, setOpen] = useState(invite !== undefined)
  const create = useCreateUser()
  const queryClient = useQueryClient()

  const change = (o: boolean) => {
    setOpen(o)
    if (o) create.reset()
    // Opened from an invite request's link: drop it from the address.
    if (!o && invite !== undefined) void navigate({ to: "/console/users", search: {}, replace: true })
  }

  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget)
    create.mutate(
      { data: { email: String(form.get("email") ?? ""), admin: form.get("admin") === "on" } },
      { onSuccess: () => void queryClient.invalidateQueries({ queryKey: getListUsersQueryKey() }) }
    )
  }

  return (
    <Dialog open={open} onOpenChange={change}>
      <DialogTrigger asChild>
        <Button>
          <UserPlus />
          Invite someone
        </Button>
      </DialogTrigger>
      <DialogContent>
        {create.isSuccess ? (
          <>
            <DialogHeader>
              <DialogTitle>{create.data.user.email} is invited</DialogTitle>
              <DialogDescription>
                {create.data.emailed
                  ? "We emailed them this link to set a password. You can also send it yourself."
                  : "Send them this link to set a password. This server doesn't send email."}
              </DialogDescription>
            </DialogHeader>
            <CopyField label="invite link" value={create.data.setup_url} />
            <DialogFooter>
              <Button onClick={() => change(false)}>Done</Button>
            </DialogFooter>
          </>
        ) : (
          <form onSubmit={submit} className="flex flex-col gap-4">
            <DialogHeader>
              <DialogTitle>Invite someone</DialogTitle>
              <DialogDescription>
                They get an account with a personal team, and a link to set
                their password.
              </DialogDescription>
            </DialogHeader>
            {create.isError && (
              <Alert variant="destructive">
                <AlertDescription>{create.error.message}</AlertDescription>
              </Alert>
            )}
            <FieldGroup>
              <Field>
                <FieldLabel htmlFor="invite-email">Email</FieldLabel>
                <Input
                  id="invite-email"
                  name="email"
                  type="email"
                  required
                  spellCheck={false}
                  autoComplete="off"
                  defaultValue={invite ?? ""}
                />
              </Field>
              <Field orientation="horizontal">
                <Checkbox id="invite-admin" name="admin" />
                <FieldLabel htmlFor="invite-admin">
                  Admin: can manage accounts and every team
                </FieldLabel>
              </Field>
            </FieldGroup>
            <DialogFooter>
              <Button type="button" variant="outline" onClick={() => change(false)}>
                Cancel
              </Button>
              <Button type="submit" disabled={create.isPending}>
                {create.isPending ? "Inviting…" : "Send invite"}
              </Button>
            </DialogFooter>
          </form>
        )}
      </DialogContent>
    </Dialog>
  )
}

/** A new link to set (or reset) their password. */
function NewLink({ email, invited }: { email: string; invited: boolean }) {
  const [open, setOpen] = useState(false)
  const invite = useInviteUser()
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        setOpen(o)
        if (o) invite.reset()
      }}
    >
      <DialogTrigger asChild>
        <Button variant="ghost" size="sm">
          {invited ? "New invite link" : "Reset password"}
        </Button>
      </DialogTrigger>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>
            {invited ? "A new invite link" : "Reset the password"} for {email}
          </DialogTitle>
          <DialogDescription>
            {invited
              ? "For when the first link expired or got lost. Older links keep working until they expire."
              : "They set a new password from the link. Their current password works until then."}
          </DialogDescription>
        </DialogHeader>
        {invite.isError && <ApiErrorAlert error={invite.error} />}
        {invite.isSuccess ? (
          <>
            <FieldDescription>
              {invite.data.emailed
                ? "Emailed to them. You can also send it yourself:"
                : "Send them this link (good for 7 days):"}
            </FieldDescription>
            <CopyField label={`password link for ${email}`} value={invite.data.setup_url} />
            <DialogFooter>
              <Button onClick={() => setOpen(false)}>Done</Button>
            </DialogFooter>
          </>
        ) : (
          <DialogFooter>
            <Button variant="outline" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button disabled={invite.isPending} onClick={() => invite.mutate({ email })}>
              {invite.isPending ? "Making it…" : "Make the link"}
            </Button>
          </DialogFooter>
        )}
      </DialogContent>
    </Dialog>
  )
}

/** Changes the address they sign in with, without a link. */
function NewAddress({ email }: { email: string }) {
  const [open, setOpen] = useState(false)
  const update = useUpdateUser()
  const queryClient = useQueryClient()
  const id = useId()

  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget)
    update.mutate(
      { email, data: { email: String(form.get("email") ?? "").trim() } },
      { onSuccess: () => void queryClient.invalidateQueries() }
    )
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        setOpen(o)
        if (o) update.reset()
      }}
    >
      <DialogTrigger asChild>
        <Button variant="ghost" size="sm">
          Change email
        </Button>
      </DialogTrigger>
      <DialogContent>
        <form onSubmit={submit} className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>Change the address of {email}</DialogTitle>
            <DialogDescription>
              They sign in with the new one at once. Check that it&apos;s
              theirs: whoever reads its mail can reset the password.
            </DialogDescription>
          </DialogHeader>
          {update.isError && <ApiErrorAlert error={update.error} />}
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor={id}>New address</FieldLabel>
              <Input id={id} name="email" type="email" autoComplete="off" spellCheck={false} required />
            </Field>
          </FieldGroup>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={update.isPending}>
              Change it
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

/** For someone who lost their app and their recovery codes. */
function ResetTwoStep({ email }: { email: string }) {
  const reset = useResetTwoStep()
  const queryClient = useQueryClient()
  return (
    <AlertDialog onOpenChange={(o) => o && reset.reset()}>
      <AlertDialogTrigger asChild>
        <Button variant="ghost" size="sm">
          Reset two-step
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Turn off two-step sign-in for {email}?</AlertDialogTitle>
          <AlertDialogDescription>
            For when they lost their authenticator app and their recovery codes.
            Make sure it&apos;s really them asking: their password alone then
            signs in, until they set it up again.
          </AlertDialogDescription>
        </AlertDialogHeader>
        {reset.isError && <ApiErrorAlert error={reset.error} />}
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            variant="destructive"
            disabled={reset.isPending}
            onClick={(e) => {
              e.preventDefault()
              reset.mutate(
                { email },
                { onSuccess: () => void queryClient.invalidateQueries({ queryKey: getListUsersQueryKey() }) }
              )
            }}
          >
            Turn it off
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}

/** Who must use two-step sign-in, saved as it's picked. */
function TwoStepRule() {
  const rule = useGetTwoStepRule()
  const set = useSetTwoStepRule()
  const queryClient = useQueryClient()
  if (!rule.data) return null
  return (
    <Card>
      <CardContent>
        <Field>
          <FieldLabel htmlFor="two-step-rule">Require two-step sign-in</FieldLabel>
          <FieldDescription id="two-step-rule-hint">
            People it applies to can&apos;t use the console or{" "}
            <code className="font-mono">dod login</code> until they set up an
            authenticator app. API tokens keep working.
          </FieldDescription>
          <Select
            value={set.isPending ? set.variables.data.required : rule.data.required}
            disabled={set.isPending}
            onValueChange={(required) =>
              set.mutate(
                { data: { required: required as Required } },
                { onSuccess: () => void queryClient.invalidateQueries() }
              )
            }
          >
            <SelectTrigger id="two-step-rule" aria-describedby="two-step-rule-hint" className="w-48">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="nobody">For nobody</SelectItem>
              <SelectItem value="admins">For admins</SelectItem>
              <SelectItem value="everyone">For everyone</SelectItem>
            </SelectContent>
          </Select>
          {set.isError && <ApiErrorAlert error={set.error} />}
        </Field>
      </CardContent>
    </Card>
  )
}

/** They saw these nodes' tokens, which keep working without them. */
function TheirNodes({ user }: { user: Account }) {
  if (!user.admin || user.nodes.length === 0) return null
  return (
    <Alert>
      <AlertDescription>
        They added {user.nodes.join(", ")} and may still have {user.nodes.length === 1 ? "its token" : "their tokens"},
        which can read app secrets. Replace {user.nodes.length === 1 ? "it" : "them"} afterwards, under Fleet.
      </AlertDescription>
    </Alert>
  )
}

function ToggleAdmin({ user }: { user: Account }) {
  const update = useUpdateUser()
  const queryClient = useQueryClient()
  const make = !user.admin
  return (
    <AlertDialog onOpenChange={(o) => o && update.reset()}>
      <AlertDialogTrigger asChild>
        <Button variant="ghost" size="sm">
          {make ? "Make admin" : "Remove admin"}
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>
            {make ? `Make ${user.email} an admin?` : `${user.email} stops being an admin?`}
          </AlertDialogTitle>
          <AlertDialogDescription>
            {make
              ? "Admins manage every account and act as owners of every team."
              : "They keep their teams and apps, but can no longer manage accounts or other teams. Password links they made for others stop working."}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <TheirNodes user={user} />
        {update.isError && <ApiErrorAlert error={update.error} />}
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            onClick={(e) => {
              // Stay open on an error, so it can be read.
              e.preventDefault()
              update.mutate(
                { email: user.email, data: { admin: make } },
                {
                  onSuccess: () => {
                    void queryClient.invalidateQueries({ queryKey: getListUsersQueryKey() })
                  },
                }
              )
            }}
            disabled={update.isPending || update.isSuccess}
          >
            {update.isSuccess ? "Done" : make ? "Make admin" : "Remove admin"}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}

function RemoveUser({ user }: { user: Account }) {
  const { email } = user
  const remove = useDeleteUser()
  const queryClient = useQueryClient()
  return (
    <AlertDialog onOpenChange={(o) => o && remove.reset()}>
      <AlertDialogTrigger asChild>
        <Button variant="ghost" size="sm">
          Remove
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Remove {email}?</AlertDialogTitle>
          <AlertDialogDescription>
            They're signed out everywhere, their tokens stop working, and they
            leave their teams. Their personal team goes too if nothing is left
            in it. This can't be undone, but you can invite them again.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <TheirNodes user={user} />
        {remove.isError && <ApiErrorAlert error={remove.error} />}
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            variant="destructive"
            disabled={remove.isPending}
            onClick={(e) => {
              e.preventDefault()
              remove.mutate(
                { email },
                { onSuccess: () => void queryClient.invalidateQueries({ queryKey: getListUsersQueryKey() }) }
              )
            }}
          >
            {remove.isPending ? "Removing…" : "Remove account"}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
