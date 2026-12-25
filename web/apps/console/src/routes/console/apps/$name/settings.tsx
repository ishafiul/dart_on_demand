import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { createFileRoute, useNavigate } from "@tanstack/react-router"
import { useDeleteApp, useEraseData, useGetApp, useRemove } from "@workspace/api/endpoints/apps"
import { useMe } from "@workspace/api/endpoints/users"
import type { AppDto } from "@workspace/api/model"
import { Alert, AlertDescription, AlertTitle } from "@workspace/ui/components/alert"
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
import { Button } from "@workspace/ui/components/button"
import { Card, CardContent } from "@workspace/ui/components/card"
import { CircleCheck, Undo2 } from "lucide-react"

import { AppDomains } from "@/components/console/app-domains"
import { ByName } from "@/components/console/by-name"
import { MoveApp, RenameApp } from "@/components/console/change-app"
import { EnvVariables } from "@/components/console/env-variables"
import { RollbackDialog } from "@/components/console/rollback-dialog"

export const Route = createFileRoute("/console/apps/$name/settings")({
  component: Settings,
})

function Settings() {
  const { name } = Route.useParams()
  const app = useGetApp(name)
  const [rolledBack, setRolledBack] = useState<string>()
  return (
    <div className="flex flex-col gap-10">
      {/* A preview gets its variables from its app, and has no domains. */}
      {app.data && !app.data.preview && (
        <>
          <EnvVariables app={name} />
          <AppDomains app={name} />
          <NameAndTeam app={app.data} />
        </>
      )}
      <section className="flex flex-col gap-4">
        <h2 className="font-heading text-lg font-semibold">Live version</h2>
        {rolledBack && (
          <Alert>
            <CircleCheck />
            <AlertTitle>Rolled back</AlertTitle>
            <AlertDescription>
              Version {rolledBack} is live again. It took over once requests in flight finished.
            </AlertDescription>
          </Alert>
        )}
        <Card>
          <CardContent>
            <div className="flex flex-col gap-6">
              <Action
                title="Roll back"
                text="Make an earlier version live again. You can also roll forward."
              >
                <RollbackDialog
                  app={name}
                  onDone={setRolledBack}
                  trigger={
                    <Button variant="outline">
                      <Undo2 />
                      Roll back
                    </Button>
                  }
                />
              </Action>
              {app.data?.live && (
                <Action
                  title="Take offline"
                  text="Nodes stop serving the app. Its versions and data stay, so a roll back brings it back."
                >
                  <TakeOffline app={name} />
                </Action>
              )}
              {app.data && !app.data.live && (
                <Action
                  title="Delete data"
                  text="Delete everything the app stored: KV stores, durable objects and queues. Its versions stay."
                >
                  <DeleteData app={name} />
                </Action>
              )}
              {app.data && !app.data.live && !app.data.preview && (
                <Action
                  title="Delete app"
                  text="Delete the app for good, with its versions, secrets, logs and data. For owners of its team."
                >
                  <DeleteApp app={name} />
                </Action>
              )}
            </div>
          </CardContent>
        </Card>
      </section>
    </div>
  )
}

function Action({
  title,
  text,
  children,
}: {
  title: string
  text: string
  children: React.ReactNode
}) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-4">
      <div>
        <p className="font-medium">{title}</p>
        <p className="text-sm text-muted-foreground">{text}</p>
      </div>
      {children}
    </div>
  )
}

/** What the app is called and whose it is; its owners can change both. */
function NameAndTeam({ app }: { app: AppDto }) {
  const me = useMe()
  const mine = me.data?.teams.find((t) => t.name === app.team)
  const canChange = mine?.role === "owner" || me.data?.admin === true
  return (
    <section className="flex flex-col gap-4">
      <h2 className="font-heading text-lg font-semibold">Name and team</h2>
      <Card>
        <CardContent>
          <div className="flex flex-wrap items-center justify-between gap-4">
            <dl className="flex flex-wrap gap-8">
              <div>
                <dt className="text-sm text-muted-foreground">Name</dt>
                <dd className="font-medium">{app.label}</dd>
              </div>
              <div>
                <dt className="text-sm text-muted-foreground">Team</dt>
                <dd className="font-medium">{app.team}</dd>
              </div>
            </dl>
            {canChange ? (
              <div className="flex flex-wrap gap-2">
                <RenameApp app={app} />
                <MoveApp app={app} />
              </div>
            ) : (
              <p className="text-sm text-muted-foreground">Only an owner of its team can change these.</p>
            )}
          </div>
        </CardContent>
      </Card>
    </section>
  )
}

function TakeOffline({ app }: { app: string }) {
  const remove = useRemove()
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  return (
    <AlertDialog>
      <AlertDialogTrigger asChild>
        <Button variant="outline">Take offline</Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Take {app} offline?</AlertDialogTitle>
          <AlertDialogDescription>
            Nodes stop serving it within a few seconds. Its versions and data
            stay, so a roll back brings it back.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            onClick={() =>
              remove.mutate(
                { name: app },
                {
                  onSuccess: () => {
                    void queryClient.invalidateQueries()
                    void navigate({ to: "/console/apps/$name", params: { name: app } })
                  },
                }
              )
            }
          >
            Take offline
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}

function DeleteData({ app }: { app: string }) {
  const erase = useEraseData()
  const queryClient = useQueryClient()
  return (
    <ByName
      name={app}
      action="Delete data"
      title={`Delete what ${app} stored?`}
      text="This deletes its KV stores, durable objects and queues for good. A roll back starts it with nothing stored."
      pending={erase.isPending}
      error={erase.error}
      reset={erase.reset}
      run={(done) =>
        erase.mutate(
          { name: app },
          {
            onSuccess: () => {
              void queryClient.invalidateQueries()
              done()
            },
          }
        )
      }
    />
  )
}

function DeleteApp({ app }: { app: string }) {
  const remove = useDeleteApp()
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  return (
    <ByName
      name={app}
      action="Delete app"
      title={`Delete ${app}?`}
      text="This deletes its versions, secrets, logs and everything it stored for good. Its address stops working, and a new deploy gets a new one."
      pending={remove.isPending}
      error={remove.error}
      reset={remove.reset}
      run={() =>
        remove.mutate(
          { name: app },
          {
            // Leave its pages first: nothing there can be loaded any more.
            onSuccess: async () => {
              await navigate({ to: "/console" })
              void queryClient.invalidateQueries()
            },
          }
        )
      }
    />
  )
}
