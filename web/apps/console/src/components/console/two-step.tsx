import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import {
  useConfirmTwoStep,
  useGetTwoStep,
  useNewRecoveryCodes,
  useStartTwoStep,
  useTurnOffTwoStep,
} from "@workspace/api/endpoints/two-step"
import { Alert, AlertDescription } from "@workspace/ui/components/alert"
import { Badge } from "@workspace/ui/components/badge"
import { Button } from "@workspace/ui/components/button"
import {
  Card,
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
import { Field, FieldGroup, FieldLabel } from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
import { QrCode } from "@workspace/ui/components/qr-code"
import { Skeleton } from "@workspace/ui/components/skeleton"

import { ApiErrorAlert } from "@/components/api-error"
import { CodeField } from "@/components/code-field"
import { CopyField } from "@/components/copy-field"
import { counted } from "@/lib/format"

/** Two-step sign-in for your own account: set it up, new codes, turn it off. */
export function TwoStep({ email }: { email: string }) {
  const twoStep = useGetTwoStep()
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          Two-step sign-in {twoStep.data?.on && <Badge>On</Badge>}
        </CardTitle>
        <CardDescription>
          Signing in then takes your password and a code from an authenticator
          app on your phone, so a stolen password isn&apos;t enough. API tokens
          keep working without a code.
        </CardDescription>
      </CardHeader>
      <CardContent>
        {twoStep.isPending ? (
          <Skeleton className="h-9 w-40" />
        ) : twoStep.isLoadingError ? (
          <ApiErrorAlert error={twoStep.error} />
        ) : twoStep.data.on ? (
          <div className="flex flex-col gap-4">
            <p className="text-sm text-muted-foreground">
              {counted(twoStep.data.recovery_codes, "recovery code")} left.
              {twoStep.data.required && " This server requires two-step sign-in for your account."}
            </p>
            <div className="flex flex-wrap gap-2">
              <NewCodes email={email} hasPassword={twoStep.data.password} />
              {!twoStep.data.required && <TurnOff email={email} hasPassword={twoStep.data.password} />}
            </div>
          </div>
        ) : (
          <SetUp email={email} hasPassword={twoStep.data.password} />
        )}
      </CardContent>
    </Card>
  )
}

function Password({ id, email }: { id: string; email: string }) {
  return (
    <Field>
      {/* For password managers: which account this password is for. */}
      <input type="email" name="username" autoComplete="username" value={email} readOnly hidden />
      <FieldLabel htmlFor={id}>Your password</FieldLabel>
      <Input id={id} name="password" type="password" autoComplete="current-password" required />
    </Field>
  )
}

function SetUp({ email, hasPassword }: { email: string; hasPassword: boolean }) {
  const [open, setOpen] = useState(false)
  const start = useStartTwoStep()
  const confirm = useConfirmTwoStep()
  const queryClient = useQueryClient()

  const change = (o: boolean) => {
    setOpen(o)
    if (o) {
      start.reset()
      confirm.reset()
    } else if (confirm.isSuccess) {
      // Only now: the card would replace this dialog, with the codes in it.
      void queryClient.invalidateQueries()
    }
  }
  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget)
    if (start.isSuccess) confirm.mutate({ data: { code: String(form.get("code") ?? "") } })
    else start.mutate({ data: { password: String(form.get("password") ?? "") } })
  }

  return (
    <Dialog open={open} onOpenChange={change}>
      <DialogTrigger asChild>
        <Button>Set up two-step sign-in</Button>
      </DialogTrigger>
      <DialogContent>
        {confirm.isSuccess ? (
          <Codes codes={confirm.data.codes} title="Two-step sign-in is on" onDone={() => change(false)} />
        ) : (
          <form onSubmit={submit} className="flex flex-col gap-4">
            <DialogHeader>
              <DialogTitle>Set up two-step sign-in</DialogTitle>
              <DialogDescription>
                {start.isSuccess
                  ? "Scan this with an authenticator app, then enter the code it shows."
                  : hasPassword
                    ? "Any authenticator app works. First, confirm it's you."
                    : "You need an authenticator app on your phone. Any works."}
              </DialogDescription>
            </DialogHeader>
            {start.isError && <ApiErrorAlert error={start.error} />}
            {confirm.isError && <ApiErrorAlert error={confirm.error} />}
            <FieldGroup>
              {start.isSuccess ? (
                <>
                  <QrCode
                    size={start.data.qr_size}
                    path={start.data.qr_path}
                    label="QR code for your authenticator app"
                    className="self-center"
                  />
                  <Field>
                    <FieldLabel>Can&apos;t scan it? Type this into the app</FieldLabel>
                    <CopyField label="setup key" value={start.data.secret} />
                  </Field>
                  <CodeField recovery={false} autoFocus />
                </>
              ) : (
                hasPassword && <Password id="two-step-password" email={email} />
              )}
            </FieldGroup>
            <DialogFooter>
              <Button type="button" variant="outline" onClick={() => change(false)}>
                Cancel
              </Button>
              <Button type="submit" disabled={start.isPending || confirm.isPending}>
                {start.isSuccess ? "Turn it on" : "Next"}
              </Button>
            </DialogFooter>
          </form>
        )}
      </DialogContent>
    </Dialog>
  )
}

/** Recovery codes, shown once. */
function Codes({ codes, title, onDone }: { codes: Array<string>; title: string; onDone: () => void }) {
  const text = codes.join("\n")
  const [copied, setCopied] = useState("")
  const copy = () =>
    navigator.clipboard.writeText(text).then(
      () => setCopied("Copied"),
      // No clipboard outside HTTPS or localhost, or permission denied.
      () => setCopied("Copy failed: select the codes and copy them yourself")
    )
  return (
    <>
      <DialogHeader>
        <DialogTitle>{title}</DialogTitle>
        <DialogDescription>
          Save these recovery codes somewhere safe, but not only on your phone.
          Each one signs you in once if you lose your app. They&apos;re shown
          only now.
        </DialogDescription>
      </DialogHeader>
      <ul
        aria-label="Recovery codes"
        className="grid grid-cols-2 gap-2 rounded-lg border p-4 text-center font-mono text-sm select-all"
      >
        {codes.map((c) => (
          <li key={c}>{c}</li>
        ))}
      </ul>
      <p role="status" className="min-h-4 text-xs text-muted-foreground">
        {copied}
      </p>
      <DialogFooter>
        <Button variant="outline" onClick={() => void copy()}>
          Copy
        </Button>
        <Button onClick={onDone}>I saved them</Button>
      </DialogFooter>
    </>
  )
}

function proof(e: React.FormEvent<HTMLFormElement>) {
  e.preventDefault()
  const form = new FormData(e.currentTarget)
  return { password: String(form.get("password") ?? ""), code: String(form.get("code") ?? "") }
}

function NewCodes({ email, hasPassword }: { email: string; hasPassword: boolean }) {
  const [open, setOpen] = useState(false)
  const renew = useNewRecoveryCodes()
  const queryClient = useQueryClient()
  const change = (o: boolean) => {
    setOpen(o)
    if (o) renew.reset()
  }
  return (
    <Dialog open={open} onOpenChange={change}>
      <DialogTrigger asChild>
        <Button variant="outline">New recovery codes</Button>
      </DialogTrigger>
      <DialogContent>
        {renew.isSuccess ? (
          <Codes codes={renew.data.codes} title="Your new recovery codes" onDone={() => change(false)} />
        ) : (
          <form
            className="flex flex-col gap-4"
            onSubmit={(e) =>
              renew.mutate({ data: proof(e) }, { onSuccess: () => void queryClient.invalidateQueries() })
            }
          >
            <DialogHeader>
              <DialogTitle>Make new recovery codes?</DialogTitle>
              <DialogDescription>The ones you have stop working.</DialogDescription>
            </DialogHeader>
            {renew.isError && <ApiErrorAlert error={renew.error} />}
            <FieldGroup>
              {hasPassword && <Password id="codes-password" email={email} />}
              <CodeField />
            </FieldGroup>
            <DialogFooter>
              <Button type="button" variant="outline" onClick={() => change(false)}>
                Cancel
              </Button>
              <Button type="submit" disabled={renew.isPending}>
                Make new codes
              </Button>
            </DialogFooter>
          </form>
        )}
      </DialogContent>
    </Dialog>
  )
}

function TurnOff({ email, hasPassword }: { email: string; hasPassword: boolean }) {
  const [open, setOpen] = useState(false)
  const off = useTurnOffTwoStep()
  const queryClient = useQueryClient()
  const change = (o: boolean) => {
    setOpen(o)
    if (o) off.reset()
  }
  return (
    <Dialog open={open} onOpenChange={change}>
      <DialogTrigger asChild>
        <Button variant="outline">Turn it off</Button>
      </DialogTrigger>
      <DialogContent>
        <form
          className="flex flex-col gap-4"
          onSubmit={(e) =>
            off.mutate({ data: proof(e) }, { onSuccess: () => void queryClient.invalidateQueries() })
          }
        >
          <DialogHeader>
            <DialogTitle>Turn off two-step sign-in?</DialogTitle>
            <DialogDescription>
              Your password alone then signs you in. To use another app, turn it
              off and set it up again.
            </DialogDescription>
          </DialogHeader>
          {off.isError && <ApiErrorAlert error={off.error} />}
          <FieldGroup>
            {hasPassword && <Password id="off-password" email={email} />}
            <CodeField />
          </FieldGroup>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => change(false)}>
              Cancel
            </Button>
            <Button type="submit" variant="destructive" disabled={off.isPending}>
              Turn it off
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

/** In place of every page, while a required two-step sign-in isn't set up. */
export function TwoStepFirst({ email }: { email: string }) {
  return (
    <div className="flex flex-col gap-6">
      <Alert>
        <AlertDescription>
          This server requires two-step sign-in. Set it up to use the console.
        </AlertDescription>
      </Alert>
      <TwoStep email={email} />
    </div>
  )
}
