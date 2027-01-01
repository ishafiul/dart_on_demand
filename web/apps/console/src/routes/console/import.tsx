import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { createFileRoute, useNavigate } from "@tanstack/react-router"
import { useImportGithubRepo } from "@workspace/api/endpoints/github"
import { Card, CardContent } from "@workspace/ui/components/card"
import { Field, FieldDescription, FieldLabel } from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@workspace/ui/components/select"

import { GithubSteps, RepoForm } from "@/components/console/github"
import { useTeam } from "@/lib/team"

export const Route = createFileRoute("/console/import")({
  head: () => ({ meta: [{ title: "Import from GitHub · Dart on Demand" }] }),
  component: Import,
})

/** A new app, deployed from a repository from the start. */
function Import() {
  const { teams, team: shown } = useTeam()
  const [picked, pick] = useState<string>()
  const team = picked ?? shown ?? teams.at(0)
  const [repo, setRepo] = useState("")
  // The repository's name, until someone writes another.
  const [typed, setTyped] = useState<string>()
  const name = typed ?? (repo.split("/").at(1) ?? "").replace(/[^A-Za-z0-9_-]+/g, "-")
  const add = useImportGithubRepo()
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  return (
    <div className="flex flex-col gap-6">
      <div>
        <h1 className="font-heading text-2xl font-semibold">Import from GitHub</h1>
        <p className="max-w-xl text-muted-foreground">
          Make an app from a repository. To connect one you have already, go to its settings.
        </p>
      </div>
      <Card>
        <CardContent>
          <GithubSteps>
            <RepoForm
              action="Make app"
              pending={add.isPending}
              error={add.error}
              onRepo={setRepo}
              more={
                <>
                  <Field>
                    <FieldLabel htmlFor="import-name">App name</FieldLabel>
                    <Input
                      id="import-name"
                      required
                      maxLength={64}
                      pattern="[A-Za-z0-9_\-]+"
                      autoCapitalize="none"
                      autoComplete="off"
                      spellCheck={false}
                      value={name}
                      onChange={(e) => setTyped(e.target.value)}
                      aria-describedby="import-name-hint"
                    />
                    <FieldDescription id="import-name-hint">Letters, digits, - and _. At most 64.</FieldDescription>
                  </Field>
                  {teams.length > 1 && (
                    <Field>
                      <FieldLabel htmlFor="import-team">Team</FieldLabel>
                      <Select value={team} onValueChange={pick}>
                        <SelectTrigger id="import-team">
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                          {teams.map((t) => (
                            <SelectItem key={t} value={t}>
                              {t}
                            </SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                    </Field>
                  )}
                </>
              }
              onSubmit={(from) =>
                add.mutate(
                  { data: { ...from, name, team } },
                  {
                    onSuccess: ({ app }) => {
                      void queryClient.invalidateQueries()
                      // The next step is there: the pull request with the workflow.
                      void navigate({ to: "/console/apps/$name/settings", params: { name: app } })
                    },
                  }
                )
              }
            />
          </GithubSteps>
        </CardContent>
      </Card>
    </div>
  )
}
