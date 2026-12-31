import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import {
  getGetQuotasQueryKey,
  getGetTeamQuotaQueryKey,
  useGetTeamQuota,
  useSetDefaultQuota,
  useSetTeamQuota,
} from "@workspace/api/endpoints/quotas"
import type { Quota, TeamQuota } from "@workspace/api/model"
import { Button } from "@workspace/ui/components/button"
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
import { Progress } from "@workspace/ui/components/progress"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@workspace/ui/components/select"

import { ApiErrorAlert } from "@/components/api-error"
import { bytes, count } from "@/lib/format"

const MB = 1024 * 1024
const inBytes = (mb: number) => bytes(mb * MB)

/** What a quota limits, in the order it's shown. */
export const kinds = [
  {
    key: "apps",
    label: "Apps",
    unit: "",
    hint: "Apps the team has, offline ones too.",
    used: (t: TeamQuota) => t.used.apps,
    show: count,
    limit: count,
  },
  {
    key: "memory_mb",
    label: "Memory",
    unit: " (MB)",
    hint: "The memory limits of its live apps added up, one copy of each.",
    used: (t: TeamQuota) => t.used.memory_bytes / MB,
    show: inBytes,
    limit: inBytes,
  },
  {
    key: "builds_mb",
    label: "Builds",
    unit: " (MB)",
    hint: "Builds, static files and native libraries its versions use.",
    used: (t: TeamQuota) => t.used.builds_bytes / MB,
    show: inBytes,
    limit: inBytes,
  },
  {
    key: "stored_mb",
    label: "Stored data",
    unit: " (MB)",
    hint: "KV, durable objects and queues.",
    used: (t: TeamQuota) => t.used.stored_bytes / MB,
    show: inBytes,
    limit: inBytes,
  },
  {
    key: "kv_writes",
    label: "KV writes",
    unit: " a month",
    hint: "KV and durable object writes in a calendar month (UTC).",
    used: (t: TeamQuota) => t.used.kv_writes,
    show: count,
    limit: count,
  },
] as const

type Kind = (typeof kinds)[number]

/** `3 of 10`, or `3` without a limit. */
export function used(kind: Kind, team: TeamQuota) {
  const max = team.limits[kind.key]
  const now = kind.show(kind.used(team))
  return max == null ? now : `${now} of ${kind.limit(max)}`
}

export function atLimit(kind: Kind, team: TeamQuota) {
  const max = team.limits[kind.key]
  return max != null && kind.used(team) >= max
}

/** What a team uses, and how much it may, for its members. */
export function TeamUsage({ team }: { team: string }) {
  const quota = useGetTeamQuota(team)
  if (quota.isLoadingError) return <ApiErrorAlert error={quota.error} />
  if (!quota.data) return null
  const t = quota.data
  return (
    <section aria-label={`What ${team} uses`}>
      <dl className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-5">
        {kinds.map((kind) => {
          const max = t.limits[kind.key]
          const label =
            kind.key === "kv_writes" ? "KV writes this month" : kind.label
          return (
            <div key={kind.key} className="flex flex-col gap-1">
              <dt className="text-sm text-muted-foreground">{label}</dt>
              <dd className="flex flex-col gap-2 text-sm tabular-nums">
                {used(kind, t)}
                {max != null && (
                  <Progress
                    aria-label={`${label}: ${used(kind, t)}`}
                    value={
                      max === 0
                        ? 100
                        : Math.min(100, (kind.used(t) / max) * 100)
                    }
                  />
                )}
                {atLimit(kind, t) && (
                  <span className="font-medium text-destructive">
                    At the limit
                  </span>
                )}
              </dd>
            </div>
          )
        })}
      </dl>
    </section>
  )
}

type Choice = "default" | "none" | "limit"

/** Changes a team's own quotas, or without `team` those of every other team. */
export function EditQuota({
  team,
  own,
  base,
}: {
  team?: string
  own: Quota
  base?: Quota
}) {
  const [open, setOpen] = useState(false)
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogTrigger asChild>
        <Button
          variant="outline"
          size="sm"
          aria-label={`Change ${team ?? "the default"}`}
        >
          Change
        </Button>
      </DialogTrigger>
      <DialogContent className="max-h-dvh overflow-y-auto">
        <QuotaForm
          team={team}
          own={own}
          base={base}
          onDone={() => setOpen(false)}
        />
      </DialogContent>
    </Dialog>
  )
}

function QuotaForm({
  team,
  own,
  base,
  onDone,
}: {
  team?: string
  own: Quota
  base?: Quota
  onDone: () => void
}) {
  const [choices, setChoices] = useState(
    () =>
      Object.fromEntries(
        kinds.map(({ key }) => {
          const n = own[key]
          const choice: Choice =
            n == null ? (team ? "default" : "none") : n < 0 ? "none" : "limit"
          return [key, choice]
        })
      ) as Record<Kind["key"], Choice>
  )
  const setTeam = useSetTeamQuota()
  const setDefault = useSetDefaultQuota()
  const queryClient = useQueryClient()
  const error = setTeam.error ?? setDefault.error
  const pending = setTeam.isPending || setDefault.isPending

  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget)
    const data: Quota = {}
    for (const { key } of kinds) {
      const choice = choices[key]
      data[key] =
        choice === "limit"
          ? Number(form.get(key))
          : choice === "none"
            ? -1
            : null
    }
    const onSuccess = () => {
      void queryClient.invalidateQueries({ queryKey: getGetQuotasQueryKey() })
      if (team) {
        void queryClient.invalidateQueries({
          queryKey: getGetTeamQuotaQueryKey(team),
        })
      }
      onDone()
    }
    if (team) setTeam.mutate({ team, data }, { onSuccess })
    else setDefault.mutate({ data }, { onSuccess })
  }

  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      <DialogHeader>
        <DialogTitle>
          {team ? `Quotas of ${team}` : "Default quotas"}
        </DialogTitle>
        <DialogDescription>
          {team
            ? "For all of the team's apps together."
            : "For each team that has none of its own, personal teams too."}{" "}
          A team that goes over keeps what it has, but can't add more.
        </DialogDescription>
      </DialogHeader>
      {error && <ApiErrorAlert error={error} />}
      <FieldGroup>
        {kinds.map((kind) => {
          const id = `quota-${team ?? "default"}-${kind.key}`
          const inherited = base?.[kind.key]
          const n = own[kind.key]
          return (
            <Field key={kind.key}>
              <FieldLabel htmlFor={id}>
                {kind.label}
                {kind.unit}
              </FieldLabel>
              <div className="grid grid-cols-2 gap-2">
                <Select
                  value={choices[kind.key]}
                  onValueChange={(c) =>
                    setChoices((all) => ({ ...all, [kind.key]: c as Choice }))
                  }
                >
                  <SelectTrigger
                    id={id}
                    className="w-full"
                    aria-describedby={`${id}-hint`}
                  >
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {team && (
                      <SelectItem value="default">
                        Default (
                        {inherited == null || inherited < 0
                          ? "no limit"
                          : kind.limit(inherited)}
                        )
                      </SelectItem>
                    )}
                    <SelectItem value="none">No limit</SelectItem>
                    <SelectItem value="limit">At most</SelectItem>
                  </SelectContent>
                </Select>
                {choices[kind.key] === "limit" && (
                  <Input
                    name={kind.key}
                    type="number"
                    inputMode="numeric"
                    min={0}
                    step={1}
                    required
                    defaultValue={n != null && n >= 0 ? n : undefined}
                    aria-label={`Most ${kind.label}${kind.unit}`}
                  />
                )}
              </div>
              <FieldDescription id={`${id}-hint`}>{kind.hint}</FieldDescription>
            </Field>
          )
        })}
      </FieldGroup>
      <DialogFooter>
        <Button type="button" variant="outline" onClick={onDone}>
          Cancel
        </Button>
        <Button type="submit" disabled={pending}>
          {pending ? "Saving…" : "Save"}
        </Button>
      </DialogFooter>
    </form>
  )
}
