import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import {
  useGithubSignIn,
  useGithubStatus,
  useListGithubRepos,
  useMakeGithubApp,
  useRemoveGithubApp,
} from "@workspace/api/endpoints/github"
import { useMe } from "@workspace/api/endpoints/users"
import type { ConnectRepo } from "@workspace/api/model"
import { Alert, AlertDescription, AlertTitle } from "@workspace/ui/components/alert"
import { Button } from "@workspace/ui/components/button"
import { Card, CardContent } from "@workspace/ui/components/card"
import { Checkbox } from "@workspace/ui/components/checkbox"
import { Field, FieldDescription, FieldGroup, FieldLabel } from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
import { Skeleton } from "@workspace/ui/components/skeleton"
import { Textarea } from "@workspace/ui/components/textarea"

import { ApiErrorAlert } from "@/components/api-error"
import { Confirm } from "@/components/console/confirm"
import { docsUrl } from "@/lib/docs"

/** The page to come back to from GitHub. */
const here = () => window.location.pathname + window.location.search

/** Sends the browser to GitHub, and back to this page. */
const useSignIn = () =>
  useGithubSignIn({ mutation: { onSuccess: ({ url }) => window.location.assign(url) } })

/**
 * What it takes before someone can choose a repository: the server's GitHub
 * App, then signing in with GitHub. With both, the children.
 */
export function GithubSteps({ children }: { children: React.ReactNode }) {
  const status = useGithubStatus()
  const signIn = useSignIn()
  if (status.isPending) return <Skeleton className="h-24 w-full" />
  if (status.isLoadingError) return <ApiErrorAlert error={status.error} />
  const { app, signed_in_as, local_only } = status.data
  return (
    <div className="flex flex-col gap-6">
      {local_only && (
        <Alert>
          <AlertTitle>GitHub can&apos;t reach this server</AlertTitle>
          <AlertDescription>
            Deploys run on GitHub and come from there. Give the server a domain first; on this
            address you can only look around.
          </AlertDescription>
        </Alert>
      )}
      {!app ? (
        <MakeApp />
      ) : !signed_in_as ? (
        <div className="flex flex-col gap-4">
          <div className="flex flex-wrap items-center justify-between gap-4">
            <p className="max-w-xl text-sm text-muted-foreground">
              Sign in with GitHub to choose one of the repositories you can push to.
            </p>
            <Button
              disabled={signIn.isPending || signIn.isSuccess}
              onClick={() => signIn.mutate({ data: { next: here() } })}
            >
              Continue with GitHub
            </Button>
          </div>
          {signIn.isError && <ApiErrorAlert error={signIn.error} />}
        </div>
      ) : (
        children
      )}
    </div>
  )
}

/** An admin makes the server's GitHub App: GitHub takes what it's to be like
 * as a form from the browser. */
function MakeApp() {
  const me = useMe()
  const make = useMakeGithubApp({
    mutation: {
      onSuccess: ({ url, manifest }) => {
        const form = document.createElement("form")
        form.method = "post"
        form.action = url
        const field = document.createElement("input")
        field.type = "hidden"
        field.name = "manifest"
        field.value = manifest
        form.append(field)
        document.body.append(form)
        form.submit()
      },
    },
  })
  const [organization, setOrganization] = useState("")
  if (me.data && !me.data.admin) {
    return (
      <p className="text-sm text-muted-foreground">
        This server has no GitHub App yet. Ask an admin to make one: it takes a minute, once.
      </p>
    )
  }
  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(e) => {
        e.preventDefault()
        make.mutate({ data: { organization, next: here() } })
      }}
    >
      <p className="max-w-xl text-sm text-muted-foreground">
        First make this server&apos;s own GitHub App, once for everyone here. GitHub asks you to
        confirm it and sends you back.
      </p>
      <div className="flex flex-wrap items-end gap-2">
        <Field className="min-w-48 flex-1">
          <FieldLabel htmlFor="github-organization">Organization (optional)</FieldLabel>
          <Input
            id="github-organization"
            autoCapitalize="none"
            autoComplete="off"
            spellCheck={false}
            placeholder="Your own account"
            pattern="[A-Za-z0-9\-]+"
            maxLength={39}
            value={organization}
            onChange={(e) => setOrganization(e.target.value)}
          />
        </Field>
        <Button type="submit" disabled={make.isPending || make.isSuccess}>
          {make.isPending || make.isSuccess ? "Going to GitHub…" : "Make GitHub App"}
        </Button>
      </div>
      {make.isError && <ApiErrorAlert error={make.error} />}
    </form>
  )
}

/** Chooses a repository, and what of it to deploy. */
export function RepoForm({
  action,
  pending,
  error,
  more,
  onRepo,
  onSubmit,
}: {
  /** What its button says. */
  action: string
  pending: boolean
  error: unknown
  /** Fields of the page's own. */
  more?: React.ReactNode
  onRepo?: (repo: string) => void
  onSubmit: (from: ConnectRepo) => void
}) {
  const status = useGithubStatus()
  // Also after giving the App more repositories in another tab.
  const repos = useListGithubRepos({ query: { refetchOnWindowFocus: "always" } })
  const [repo, setRepo] = useState("")
  const [previews, setPreviews] = useState(true)
  const chosen = repos.data?.find((r) => r.repo.toLowerCase() === repo.trim().toLowerCase())
  const app = status.data?.app
  const install = app && `${app.install_url}?state=${encodeURIComponent(here())}`

  if (repos.isPending) return <Skeleton className="h-24 w-full" />
  if (repos.isLoadingError) return <ApiErrorAlert error={repos.error} />
  if (repos.data.length === 0) {
    return (
      <div className="flex flex-wrap items-center justify-between gap-4">
        <p className="max-w-xl text-sm text-muted-foreground">
          The GitHub App can&apos;t reach any repository that {status.data?.signed_in_as} can push
          to yet. Choose which ones it may use.
        </p>
        {install && (
          <Button asChild>
            <a href={install}>Choose repositories</a>
          </Button>
        )}
      </div>
    )
  }
  return (
    <form
      className="flex flex-col gap-6"
      onSubmit={(e) => {
        e.preventDefault()
        const form = new FormData(e.currentTarget)
        const text = (name: string) => String(form.get(name) ?? "").trim()
        onSubmit({ repo: repo.trim(), branch: text("branch") || null, path: text("path"), build: text("build"), previews })
      }}
    >
      <FieldGroup>
        <Field>
          <FieldLabel htmlFor="github-repo">Repository</FieldLabel>
          <Input
            id="github-repo"
            list="github-repos"
            required
            autoCapitalize="none"
            autoComplete="off"
            spellCheck={false}
            placeholder="owner/name"
            value={repo}
            onChange={(e) => {
              setRepo(e.target.value)
              onRepo?.(e.target.value.trim())
            }}
            aria-describedby="github-repo-hint"
          />
          <datalist id="github-repos">
            {repos.data.map((r) => (
              <option key={r.repo} value={r.repo}>
                {r.private ? "Private" : "Public"}
              </option>
            ))}
          </datalist>
          <FieldDescription id="github-repo-hint">
            One of {repos.data.length} that {status.data?.signed_in_as} can push to.{" "}
            {install && <a href={install}>Choose more on GitHub</a>}
          </FieldDescription>
        </Field>
        {more}
        <BranchAndFolder branch="" path="" placeholder={chosen?.default_branch ?? "The repository's default"} />
        <BuildField build="" />
        <PreviewsField on={previews} onChange={setPreviews} />
      </FieldGroup>
      {error != null && <ApiErrorAlert error={error} />}
      <div className="flex justify-end">
        <Button type="submit" disabled={pending || repo.trim() === ""}>
          {pending ? "One moment…" : action}
        </Button>
      </div>
    </form>
  )
}

export function BranchAndFolder({
  branch,
  path,
  placeholder,
}: {
  branch: string
  path: string
  /** Shown for no branch. */
  placeholder?: string
}) {
  return (
    <>
      <Field>
        <FieldLabel htmlFor="github-branch">Branch</FieldLabel>
        <Input
          id="github-branch"
          name="branch"
          autoCapitalize="none"
          autoComplete="off"
          spellCheck={false}
          required={placeholder === undefined}
          placeholder={placeholder}
          defaultValue={branch}
          aria-describedby="github-branch-hint"
        />
        <FieldDescription id="github-branch-hint">Every push to it deploys the app.</FieldDescription>
      </Field>
      <Field>
        <FieldLabel htmlFor="github-path">Folder</FieldLabel>
        <Input
          id="github-path"
          name="path"
          autoCapitalize="none"
          autoComplete="off"
          spellCheck={false}
          placeholder="The whole repository"
          defaultValue={path}
          aria-describedby="github-path-hint"
        />
        <FieldDescription id="github-path-hint">
          Where the project is, if the repository has more than one: apps/server.
        </FieldDescription>
      </Field>
    </>
  )
}

/** What the workflow runs before it deploys. To change it, someone has to be
 * signed in with GitHub: it runs in their repository. */
export function BuildField({ build, locked = false }: { build: string; locked?: boolean }) {
  const signIn = useSignIn()
  return (
    <Field>
      <FieldLabel htmlFor="github-build">Build command (optional)</FieldLabel>
      <Textarea
        id="github-build"
        name="build"
        rows={2}
        maxLength={2000}
        autoCapitalize="none"
        autoComplete="off"
        autoCorrect="off"
        spellCheck={false}
        placeholder="npm ci && npm run build"
        defaultValue={build}
        readOnly={locked}
        aria-describedby="github-build-hint"
      />
      <FieldDescription id="github-build-hint">
        Runs in the project&apos;s folder on GitHub before each deploy, for files that aren&apos;t in
        the repository. Dart and Flutter apps are compiled without it.{" "}
        <a href={docsUrl("githubBuild")} target="_blank" rel="noreferrer">
          Examples
        </a>
      </FieldDescription>
      {locked && (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <p className="text-sm text-muted-foreground">Sign in with GitHub to change it.</p>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={signIn.isPending || signIn.isSuccess}
            onClick={() => signIn.mutate({ data: { next: here() } })}
          >
            Continue with GitHub
          </Button>
        </div>
      )}
      {signIn.isError && <ApiErrorAlert error={signIn.error} />}
    </Field>
  )
}

export function PreviewsField({ on, onChange }: { on: boolean; onChange: (on: boolean) => void }) {
  return (
    <Field orientation="horizontal">
      <Checkbox id="github-previews" checked={on} onCheckedChange={(c) => onChange(c === true)} />
      <FieldLabel htmlFor="github-previews">Give each pull request a preview</FieldLabel>
    </Field>
  )
}

/** The server's GitHub App, for admins. */
export function GithubServer() {
  const status = useGithubStatus()
  const remove = useRemoveGithubApp()
  const queryClient = useQueryClient()
  const app = status.data?.app
  return (
    <section className="flex flex-col gap-4">
      <h2 className="font-heading text-lg font-semibold">GitHub</h2>
      <p className="max-w-xl text-sm text-muted-foreground">
        With a GitHub App, apps are deployed from their repositories without anyone storing a
        token.{" "}
        <a href={docsUrl("github")} target="_blank" rel="noreferrer" className="underline underline-offset-4">
          How it works
        </a>
      </p>
      <Card>
        <CardContent>
          {status.isPending ? (
            <Skeleton className="h-12 w-full" />
          ) : status.isLoadingError ? (
            <ApiErrorAlert error={status.error} />
          ) : !app ? (
            <MakeApp />
          ) : (
            <div className="flex flex-wrap items-center justify-between gap-4">
              <a href={app.url} target="_blank" rel="noreferrer" className="font-medium underline-offset-4 hover:underline">
                {app.name}
              </a>
              <Confirm
                trigger={<Button variant="outline">Remove</Button>}
                action="Remove"
                title={`Remove ${app.name}?`}
                text="Pushes stop deploying apps until there's another one with access to their repositories. Apps stay live. Delete it on GitHub too."
                pending={remove.isPending}
                error={remove.error}
                reset={remove.reset}
                run={(done) =>
                  remove.mutate(undefined, {
                    onSuccess: () => {
                      void queryClient.invalidateQueries()
                      done()
                    },
                  })
                }
              />
            </div>
          )}
        </CardContent>
      </Card>
    </section>
  )
}
