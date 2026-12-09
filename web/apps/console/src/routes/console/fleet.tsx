import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { createFileRoute } from "@tanstack/react-router"
import {
  getListNodesQueryKey,
  useCreateNode,
  useListNodes,
  useRemoveNode,
  useStorage,
  useUpdateNode,
} from "@workspace/api/endpoints/nodes"
import { useMe } from "@workspace/api/endpoints/users"
import type { NodeDto } from "@workspace/api/model"
import {
  Alert,
  AlertDescription,
  AlertTitle,
} from "@workspace/ui/components/alert"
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
  FieldLabel,
} from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"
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
import { CircleAlert, HardDrive, Plus } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { CopyField } from "@/components/copy-field"
import { PageHeader } from "@/components/page-header"
import { ago, cpu, megabytes } from "@/lib/format"

export const Route = createFileRoute("/console/fleet")({
  head: () => ({ meta: [{ title: "Fleet · Dart on Demand" }] }),
  component: Fleet,
})

function Fleet() {
  const me = useMe()
  const admin = me.data?.admin === true
  // Nodes report every 2 s.
  const nodes = useListNodes({
    query: { enabled: admin, refetchInterval: 3000 },
  })
  const storage = useStorage({ query: { enabled: admin } })

  if (me.data && !admin) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title="Fleet" description="The machines that run apps." />
        <Alert>
          <AlertDescription>Only admins manage the fleet.</AlertDescription>
        </Alert>
      </div>
    )
  }

  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        title="Fleet"
        description="The machines that run your apps, and where the apps are stored."
        action={<AddNode shared={storage.data?.shared === true} />}
      />
      <StorageCard />
      {nodes.isPending ? (
        <Skeleton className="h-32 w-full" />
      ) : nodes.isError ? (
        <ApiErrorAlert error={nodes.error} />
      ) : (
        <Card>
          <CardContent>
            <Table>
              <TableCaption>
                Paused nodes stop their apps and answer 503, so a load balancer
                sends traffic to the others.
              </TableCaption>
              <TableHeader>
                <TableRow>
                  <TableHead>Node</TableHead>
                  <TableHead>Status</TableHead>
                  <TableHead>Apps running</TableHead>
                  <TableHead>CPU</TableHead>
                  <TableHead>Memory</TableHead>
                  <TableHead>
                    <span className="sr-only">Actions</span>
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {nodes.data.length === 0 ? (
                  <TableRow>
                    <TableCell colSpan={6}>
                      <span className="text-muted-foreground">
                        No nodes yet.
                      </span>
                    </TableCell>
                  </TableRow>
                ) : (
                  nodes.data.map((n) => <NodeRow key={n.name} node={n} />)
                )}
              </TableBody>
            </Table>
          </CardContent>
        </Card>
      )}
    </div>
  )
}

function StorageCard() {
  // The same query as the page's: fetched once.
  const storage = useStorage()
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <HardDrive aria-hidden className="mr-2 inline size-4" />
          Storage
        </CardTitle>
        <CardDescription>
          Every node reads apps from here. It's set in the server's{" "}
          <code className="font-mono">dod.env</code>, which both services read
          when they start.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-4">
          {storage.isPending ? (
            <Skeleton className="h-6 w-64" />
          ) : storage.isError ? (
            <ApiErrorAlert error={storage.error} />
          ) : (
            <>
              <p className="flex flex-wrap items-center gap-2 text-sm">
                <code className="font-mono">{storage.data.bucket}</code>
                {storage.data.endpoint && (
                  <span className="text-muted-foreground">
                    at {storage.data.endpoint}
                  </span>
                )}
                {storage.data.shared ? (
                  <Badge variant="outline">
                    Shared: other machines can join
                  </Badge>
                ) : (
                  <Badge variant="secondary">This server only</Badge>
                )}
              </p>
              {!storage.data.shared && (
                <Alert>
                  <CircleAlert />
                  <AlertTitle>
                    To run apps on more machines, move them to S3 first
                  </AlertTitle>
                  <AlertDescription>
                    <p>
                      The apps are in a folder on this server's disk, which
                      other machines can't read. Any S3-compatible bucket works:
                      RustFS, Cloudflare R2, AWS S3. On this server, run the
                      command below. It asks for the endpoint and keys, copies
                      every app (checking each file), switches the settings and
                      restarts. Apps are unavailable while it copies.
                    </p>
                  </AlertDescription>
                </Alert>
              )}
              {!storage.data.shared && (
                <CopyField
                  label="bucket move command"
                  value="sudo dod-server bucket move s3://apps"
                />
              )}
            </>
          )}
        </div>
      </CardContent>
    </Card>
  )
}

/** Online, offline, paused, or on its way to either. */
function NodeStatus({ node }: { node: NodeDto }) {
  const live = node.live
  if (!live) return <Badge variant="secondary">Never reported</Badge>
  if (!live.online)
    return (
      <span className="flex flex-col gap-1">
        <Badge variant="destructive">Offline</Badge>
        <span className="text-xs text-muted-foreground">
          last seen {ago(live.reported_at)}
        </span>
      </span>
    )
  if (node.paused !== live.paused)
    return (
      <Badge variant="secondary">
        {node.paused ? "Pausing…" : "Resuming…"}
      </Badge>
    )
  return node.paused ? (
    <Badge variant="secondary">Paused</Badge>
  ) : (
    <Badge variant="outline">Online</Badge>
  )
}

function NodeRow({ node }: { node: NodeDto }) {
  const live = node.live
  return (
    <TableRow>
      <TableHead scope="row">
        <span className="font-medium">{node.name}</span>
        {node.main && (
          <Badge variant="outline" className="ml-2">
            Main
          </Badge>
        )}
        {live && (
          <span className="block text-xs font-normal text-muted-foreground">
            {[
              live.version,
              live.target,
              live.dart && `Dart ${live.dart}`,
              `${live.cores} cores`,
            ]
              .filter(Boolean)
              .join(" · ")}
          </span>
        )}
      </TableHead>
      <TableCell>
        <NodeStatus node={node} />
      </TableCell>
      <TableCell>
        {live ? `${live.apps_running} of ${live.apps}` : "–"}
      </TableCell>
      <TableCell>{live?.online ? cpu(live.cpu_percent) : "–"}</TableCell>
      <TableCell>{live?.online ? megabytes(live.mem_bytes) : "–"}</TableCell>
      <TableCell className="text-right">
        <div className="flex justify-end gap-1">
          {node.main ? (
            // The deploy service's own machine: always serving.
            <span className="text-xs text-muted-foreground">
              Runs the console and API
            </span>
          ) : (
            <>
              <PauseNode node={node} />
              <RemoveNode name={node.name} />
            </>
          )}
        </div>
      </TableCell>
    </TableRow>
  )
}

function PauseNode({ node }: { node: NodeDto }) {
  const update = useUpdateNode()
  const queryClient = useQueryClient()
  const pause = !node.paused
  const run = () =>
    update.mutate(
      { name: node.name, data: { paused: pause } },
      {
        onSuccess: () =>
          void queryClient.invalidateQueries({
            queryKey: getListNodesQueryKey(),
          }),
      }
    )
  // Resuming can't hurt anything: no need to confirm.
  if (!pause) {
    return (
      <Button
        variant="ghost"
        size="sm"
        disabled={update.isPending}
        onClick={run}
      >
        Resume
      </Button>
    )
  }
  return (
    <AlertDialog onOpenChange={(o) => o && update.reset()}>
      <AlertDialogTrigger asChild>
        <Button variant="ghost" size="sm">
          Pause
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Pause {node.name}?</AlertDialogTitle>
          <AlertDialogDescription>
            Within a few seconds it finishes the requests it's working on, stops
            every app, and answers new requests with 503 until you resume it.
            Use it before maintenance, or to take a machine out of rotation. If
            it's your only node, your apps are down while it's paused.
          </AlertDialogDescription>
        </AlertDialogHeader>
        {update.isError && <ApiErrorAlert error={update.error} />}
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            disabled={update.isPending}
            onClick={(e) => {
              e.preventDefault()
              run()
            }}
          >
            {update.isSuccess ? "Paused" : "Pause node"}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}

function RemoveNode({ name }: { name: string }) {
  const remove = useRemoveNode()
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
          <AlertDialogTitle>Remove {name}?</AlertDialogTitle>
          <AlertDialogDescription>
            Its token stops working at once: it can no longer report, hear about
            deploys or read app secrets. Apps with secrets stop working on it.
            The machine keeps running until you uninstall it there (install.sh
            --uninstall).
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
              remove.mutate(
                { name },
                {
                  onSuccess: () =>
                    void queryClient.invalidateQueries({
                      queryKey: getListNodesQueryKey(),
                    }),
                }
              )
            }}
          >
            Remove node
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}

function AddNode({ shared }: { shared: boolean }) {
  const [open, setOpen] = useState(false)
  const create = useCreateNode()
  const queryClient = useQueryClient()

  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const name = String(new FormData(e.currentTarget).get("name") ?? "").trim()
    create.mutate(
      { data: { name } },
      {
        onSuccess: () =>
          void queryClient.invalidateQueries({
            queryKey: getListNodesQueryKey(),
          }),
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
          Add a machine
        </Button>
      </DialogTrigger>
      <DialogContent>
        {create.isSuccess ? (
          <>
            <DialogHeader>
              <DialogTitle>Run this on the new machine</DialogTitle>
              <DialogDescription>
                As root, on Linux with systemd. It installs the node, gets the
                bucket's settings from this server and starts. The command holds
                the node's token: it's shown only now.
              </DialogDescription>
            </DialogHeader>
            <CopyField label="join command" value={create.data.join_command} />
            <FieldDescription>
              Add <code className="font-mono">--listen 0.0.0.0</code> to serve
              on every interface, for a load balancer in front. It appears below
              within seconds of starting.
            </FieldDescription>
            <DialogFooter>
              <Button onClick={() => setOpen(false)}>Done</Button>
            </DialogFooter>
          </>
        ) : (
          <form onSubmit={submit} className="flex flex-col gap-4">
            <DialogHeader>
              <DialogTitle>Add a machine</DialogTitle>
              <DialogDescription>
                Another server that runs the same apps. You'll get one command
                to run on it.
              </DialogDescription>
            </DialogHeader>
            {!shared && (
              <Alert>
                <CircleAlert />
                <AlertDescription>
                  The apps are still in a folder on this server, so a new
                  machine can't join yet. Move them to S3 first (see Storage).
                </AlertDescription>
              </Alert>
            )}
            {create.isError && (
              <Alert variant="destructive">
                <AlertDescription>{create.error.message}</AlertDescription>
              </Alert>
            )}
            <Field>
              <FieldLabel htmlFor="node-name">Name</FieldLabel>
              <FieldDescription id="node-name-hint">
                Letters, digits, - and _, like eu-1.
              </FieldDescription>
              <Input
                id="node-name"
                name="name"
                font="mono"
                required
                maxLength={64}
                pattern="[A-Za-z0-9_\-]+"
                aria-describedby="node-name-hint"
                autoComplete="off"
                spellCheck={false}
              />
            </Field>
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setOpen(false)}
              >
                Cancel
              </Button>
              <Button type="submit" disabled={create.isPending || !shared}>
                {create.isPending ? "Adding…" : "Get the join command"}
              </Button>
            </DialogFooter>
          </form>
        )}
      </DialogContent>
    </Dialog>
  )
}
