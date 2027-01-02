import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import {
  useAppGithub,
  useChangeGithub,
  useConnectGithub,
  useDisconnectGithub,
  useGithubStatus,
  useOpenGithubPullRequest,
} from "@workspace/api/endpoints/github"
import type { AppDto, ConnectedRepo } from "@workspace/api/model"
import { Alert, AlertDescription, AlertTitle } from "@workspace/ui/components/alert"
import { Button } from "@workspace/ui/components/button"
import { Card, CardContent } from "@workspace/ui/components/card"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@workspace/ui/components/dialog"
import { FieldGroup } from "@workspace/ui/components/field"
import { Skeleton } from "@workspace/ui/components/skeleton"
import { CircleCheck, GitPullRequest } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { Confirm } from "@/components/console/confirm"
import { BranchAndFolder, BuildField, GithubSteps, PreviewsField, RepoForm } from "@/components/console/github"
import { docsUrl } from "@/lib/docs"
import { ago } from "@/lib/format"

/** The repository an app is deployed from: connect one, change it, disconnect it. */
export function AppGithub({ app }: { app: AppDto }) {
  const github = useAppGithub(app.name)
  const connected = github.data?.connected
  const connect = useConnectGithub()
  const queryClient = useQueryClient()
  return (
    <section className="flex flex-col gap-4">
      <h2 className="font-heading text-lg font-semibold">GitHub</h2>
      <p className="max-w-xl text-sm text-muted-foreground">
        Connect a repository, and every push to its branch deploys the app. There&apos;s no token
        to store.{" "}
        <a href={docsUrl("github")} target="_blank" rel="noreferrer" className="underline underline-offset-4">
          How it works
        </a>
      </p>
      <Card>
        <CardContent>
          {github.isPending ? (
            <Skeleton className="h-24 w-full" />
          ) : github.isLoadingError ? (
            <ApiErrorAlert error={github.error} />
          ) : connected ? (
            <Connected app={app} repo={connected} />
          ) : (
            <GithubSteps>
              <RepoForm
                action="Connect"
                pending={connect.isPending}
                error={connect.error}
                onSubmit={(data) =>
                  connect.mutate(
                    { name: app.name, data },
                    { onSuccess: () => void queryClient.invalidateQueries() }
                  )
                }
              />
            </GithubSteps>
          )}
        </CardContent>
      </Card>
    </section>
  )
}

function Connected({ app, repo }: { app: AppDto; repo: ConnectedRepo }) {
  const open = useOpenGithubPullRequest()
  const disconnect = useDisconnectGithub()
  const queryClient = useQueryClient()
  const refresh = () => void queryClient.invalidateQueries()
  const pull = open.data ? open.data.url : repo.pull_request
  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-wrap items-start justify-between gap-4">
        <div>
          <a href={repo.url} target="_blank" rel="noreferrer" className="font-medium underline-offset-4 hover:underline">
            {repo.repo}
          </a>
          <p className="text-sm text-muted-foreground">
            Connected {ago(repo.since)}
            {repo.by && ` by ${repo.by}`}
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          <ChangeRepo app={app} repo={repo} />
          <Confirm
            trigger={<Button variant="outline">Disconnect</Button>}
            action="Disconnect"
            title={`Disconnect ${repo.repo}?`}
            text={`Pushes don't deploy ${app.label} any more. It stays live. Delete ${repo.workflow} in the repository too, or its runs fail.`}
            pending={disconnect.isPending}
            error={disconnect.error}
            reset={disconnect.reset}
            run={(done) =>
              disconnect.mutate(
                { name: app.name },
                {
                  onSuccess: () => {
                    refresh()
                    done()
                  },
                }
              )
            }
          />
        </div>
      </div>
      <dl className="flex flex-wrap gap-x-8 gap-y-4">
        <Detail label="Branch" value={repo.branch} />
        <Detail label="Folder" value={repo.path || "The whole repository"} />
        <Detail label="Build command" value={repo.build || "None"} />
        <Detail label="Previews" value={repo.previews ? "For each pull request" : "Off"} />
        <Detail label="Last run" value={repo.used_at ? ago(repo.used_at) : "None yet"} />
      </dl>
      <div className="flex flex-wrap items-center justify-between gap-4 border-t pt-6">
        <div>
          <p className="font-medium">Workflow</p>
          <p className="max-w-xl text-sm text-muted-foreground">
            A GitHub Actions workflow builds and deploys the app. Open a pull request that adds it,
            or brings it up to date after a change here, then merge it.
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          {pull && (
            <Button variant="outline" asChild>
              <a href={pull} target="_blank" rel="noreferrer">
                <GitPullRequest />
                View pull request
              </a>
            </Button>
          )}
          <Button
            variant={repo.used_at || pull ? "outline" : "default"}
            disabled={open.isPending}
            onClick={() => open.mutate({ name: app.name }, { onSuccess: refresh })}
          >
            {open.isPending ? "Opening…" : pull ? "Update pull request" : "Open pull request"}
          </Button>
        </div>
      </div>
      <div aria-live="polite">
        {open.isError && <ApiErrorAlert error={open.error} />}
        {open.data && (
          <Alert>
            <CircleCheck />
            <AlertTitle>{open.data.url ? "The pull request is ready" : "Nothing to change"}</AlertTitle>
            <AlertDescription>
              {open.data.url
                ? `Merge it, and ${repo.branch} deploys from then on.`
                : `${repo.branch} has the workflow already.`}
            </AlertDescription>
          </Alert>
        )}
      </div>
    </div>
  )
}

function Detail({ label, value }: { label: string; value: string }) {
  return (
    <div>
      <dt className="text-sm text-muted-foreground">{label}</dt>
      <dd className="font-medium break-words whitespace-pre-wrap">{value}</dd>
    </div>
  )
}

function ChangeRepo({ app, repo }: { app: AppDto; repo: ConnectedRepo }) {
  const [open, setOpen] = useState(false)
  const [previews, setPreviews] = useState(repo.previews)
  const change = useChangeGithub()
  const signedIn = Boolean(useGithubStatus().data?.signed_in_as)
  const queryClient = useQueryClient()
  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget)
    const text = (name: string) => String(form.get(name) ?? "").trim()
    change.mutate(
      {
        name: app.name,
        data: {
          branch: text("branch"),
          path: text("path"),
          // Left out, it stays: changing it takes being signed in with GitHub
          build: signedIn ? text("build") : undefined,
          previews,
        },
      },
      {
        onSuccess: () => {
          void queryClient.invalidateQueries()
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
        setPreviews(repo.previews)
        change.reset()
      }}
    >
      <DialogTrigger asChild>
        <Button variant="outline">Change</Button>
      </DialogTrigger>
      <DialogContent>
        <form onSubmit={submit} className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>Change what {app.label} is deployed from</DialogTitle>
            <DialogDescription>
              The workflow in the repository has these too: update its pull request after this.
            </DialogDescription>
          </DialogHeader>
          {change.isError && <ApiErrorAlert error={change.error} />}
          <FieldGroup>
            <BranchAndFolder branch={repo.branch} path={repo.path} />
            <BuildField build={repo.build} locked={!signedIn} />
            <PreviewsField on={previews} onChange={setPreviews} />
          </FieldGroup>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={change.isPending}>
              {change.isPending ? "Saving…" : "Save"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
