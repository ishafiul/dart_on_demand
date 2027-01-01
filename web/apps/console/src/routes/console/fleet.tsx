import { useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import { createFileRoute } from "@tanstack/react-router"
import {
  getFleetQueryKey,
  getListNodesQueryKey,
  useCreateNode,
  useFleet,
  useListNodes,
  useRemoveNode,
  useReplaceNodeToken,
  useStorage,
  useUpdateFleet,
  useUpdateNode,
} from "@workspace/api/endpoints/nodes"
import { useGetDomains } from "@workspace/api/endpoints/domains"
import {
  getGetUpdatesQueryKey,
  useCheckUpdates,
  useGetUpdates,
  useStartUpdate,
  useStopUpdate,
} from "@workspace/api/endpoints/updates"
import { useMe } from "@workspace/api/endpoints/users"
import type { NodeDto, UpdatesDto } from "@workspace/api/model"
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
import { Checkbox } from "@workspace/ui/components/checkbox"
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
import {
  CircleAlert,
  CircleArrowUp,
  HardDrive,
  Plus,
  Split,
} from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { GithubServer } from "@/components/console/github"
import { CopyField } from "@/components/copy-field"
import { PageHeader } from "@/components/page-header"
import { ago, cpu, megabytes } from "@/lib/format"
import { linkState } from "@/lib/links"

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
  // Checked by the server every hour; often while an update runs.
  const updates = useGetUpdates({
    query: {
      enabled: admin,
      refetchInterval: (q) => (q.state.data?.target ? 5000 : 60_000),
    },
  })
  const target = updates.data?.target ?? undefined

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
      {updates.data && nodes.data && (
        <VersionCard updates={updates.data} nodes={nodes.data} />
      )}
      <StorageCard />
      {nodes.data && nodes.data.length > 1 && (
        <SharingCard nodes={nodes.data} />
      )}
      {nodes.isPending ? (
        <Skeleton className="h-32 w-full" />
      ) : nodes.isLoadingError ? (
        <ApiErrorAlert error={nodes.error} />
      ) : (
        <Card>
          <CardContent>
            <Table>
              <TableCaption>
                {nodes.data.some((n) => n.live?.online && n.live.plain_http) &&
                  "Nodes marked Plain HTTP send their token, and get app secrets, unencrypted: give the console a domain (under Domains) and they move to HTTPS by themselves. "}
                Paused nodes stop their apps and take no requests.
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
                  nodes.data.map((n) => (
                    <NodeRow
                      key={n.name}
                      node={n}
                      nodes={nodes.data}
                      target={target}
                    />
                  ))
                )}
              </TableBody>
            </Table>
          </CardContent>
        </Card>
      )}
      {admin && <GithubServer />}
    </div>
  )
}

/** Online machines that run `version`. */
function runs(nodes: NodeDto[], version: string) {
  return nodes.filter((n) => n.live?.online && n.live.version === version)
}

/** The server's release when this page was loaded. */
let loadedWith: string | undefined

function firstSeen(current: string) {
  loadedWith ??= current
  return loadedWith
}

/** This server's release, a newer one, and updating every machine to it. */
function VersionCard({
  updates,
  nodes,
}: {
  updates: UpdatesDto
  nodes: NodeDto[]
}) {
  const online = nodes.filter((n) => n.live?.online)
  const versions = new Set(online.map((n) => n.live?.version))
  const target = updates.target
  const done = target ? runs(nodes, target).length : 0
  // Only offline machines are left, which update when they're back.
  const waiting =
    target !== undefined &&
    target !== null &&
    updates.current === target &&
    online.length > 0 &&
    done === online.length
  const offline = nodes.filter((n) => !n.live?.online && n.last_seen_at)
  const [loaded] = useState(() => firstSeen(updates.current))
  const byHand = nodes.filter(
    (n) =>
      n.live?.online &&
      !n.live.can_update &&
      n.live.version !== (target ?? updates.latest)
  )
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <CircleArrowUp aria-hidden className="mr-2 inline size-4" />
          Version
        </CardTitle>
        <CardDescription>
          This server runs <code className="font-mono">{updates.current}</code>.{" "}
          {updates.latest
            ? `The latest release is ${updates.latest}.`
            : updates.check_error
              ? "Couldn't check for a newer release lately."
              : "Checks for newer releases are off (API_UPDATE_CHECK)."}{" "}
          {updates.checked_at && `Checked ${ago(updates.checked_at)}.`}
        </CardDescription>
      </CardHeader>
      <CardContent>
        {/* Announced as machines finish. */}
        <div role="status" className="flex flex-col gap-4">
          {loaded !== updates.current && (
            <Alert>
              <CircleAlert />
              <AlertTitle>The console was updated</AlertTitle>
              <AlertDescription>
                <p>This page is still the one from {loaded}.</p>
                <Button
                  variant="outline"
                  className="w-fit"
                  onClick={() => window.location.reload()}
                >
                  Reload
                </Button>
              </AlertDescription>
            </Alert>
          )}
          {waiting && offline.length > 0 ? (
            <Alert>
              <CircleArrowUp />
              <AlertTitle>Every online machine runs {target}</AlertTitle>
              <AlertDescription>
                <p>
                  {offline.map((n) => n.name).join(", ")}{" "}
                  {offline.length === 1 ? "updates" : "update"} when back
                  online. Remove machines that won't come back.
                </p>
              </AlertDescription>
            </Alert>
          ) : waiting ? null : target ? (
            <Alert>
              <CircleArrowUp />
              <AlertTitle>
                Updating every machine to {target}: {done} of {online.length}{" "}
                done
              </AlertTitle>
              <AlertDescription>
                <p>
                  Machines that joined go first, then this server, which
                  restarts the console: it comes back by itself within a minute.
                  Each machine restarts its apps once. Offline machines update
                  when they're back.
                </p>
              </AlertDescription>
            </Alert>
          ) : updates.available && updates.latest ? (
            <Alert>
              <CircleArrowUp />
              <AlertTitle>{updates.latest} is available</AlertTitle>
              <AlertDescription>
                <p>
                  Update every machine from here: each runs the installer for{" "}
                  {updates.latest} by itself, checked like a manual install.
                </p>
              </AlertDescription>
            </Alert>
          ) : versions.size > 1 ? (
            <Alert>
              <CircleAlert />
              <AlertTitle>Machines run different versions</AlertTitle>
              <AlertDescription>
                <p>
                  {[...versions].filter(Boolean).join(", ")}. Run the installer
                  again on the older ones, so all of them build and run apps the
                  same way.
                </p>
              </AlertDescription>
            </Alert>
          ) : null}
          {byHand.length > 0 && (
            <p className="text-sm text-muted-foreground">
              {byHand.map((n) => n.name).join(", ")}{" "}
              {byHand.length === 1 ? "was" : "were"} installed before updates
              from the console: run the installer there once, and from then on
              {byHand.length === 1 ? " it updates" : " they update"} from here.
            </p>
          )}
          {target
            ? (!waiting || offline.length > 0) && <StopUpdate />
            : updates.available &&
              updates.latest && <StartUpdate version={updates.latest} />}
          {!target && updates.checked_at && (
            <CheckForUpdate failed={updates.check_error} />
          )}
        </div>
      </CardContent>
    </Card>
  )
}

/** For a release from a moment ago, before the server's next check. */
function CheckForUpdate({ failed }: { failed?: string | null }) {
  const check = useCheckUpdates()
  const queryClient = useQueryClient()
  return (
    <div className="flex flex-col gap-2">
      {check.isError && <ApiErrorAlert error={check.error} />}
      {failed && (
        <p className="text-sm break-words text-muted-foreground">
          The last check failed: {failed}
        </p>
      )}
      <Button
        variant="outline"
        className="w-fit"
        disabled={check.isPending}
        onClick={() =>
          check.mutate(undefined, {
            onSuccess: (data) =>
              queryClient.setQueryData(getGetUpdatesQueryKey(), data),
          })
        }
      >
        {check.isPending ? "Checking…" : "Check now"}
      </Button>
    </div>
  )
}

function StartUpdate({ version }: { version: string }) {
  const start = useStartUpdate()
  const queryClient = useQueryClient()
  return (
    <AlertDialog onOpenChange={(o) => o && start.reset()}>
      <AlertDialogTrigger asChild>
        <Button className="w-fit">Update every machine to {version}</Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>
            Update every machine to {version}?
          </AlertDialogTitle>
          <AlertDialogDescription>
            Each machine downloads {version}, checks it against the release's
            checksums, installs it and restarts, which restarts its apps: a few
            seconds without them on that machine. Machines that joined go first,
            one at a time. This server goes last, and the console reconnects by
            itself.
          </AlertDialogDescription>
        </AlertDialogHeader>
        {start.isError && <ApiErrorAlert error={start.error} />}
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            disabled={start.isPending}
            onClick={(e) => {
              e.preventDefault()
              start.mutate(
                { data: { version } },
                {
                  onSuccess: (data) =>
                    queryClient.setQueryData(getGetUpdatesQueryKey(), data),
                }
              )
            }}
          >
            {start.isSuccess ? "Started" : "Update"}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}

function StopUpdate() {
  const stop = useStopUpdate()
  const queryClient = useQueryClient()
  return (
    <div className="flex flex-col gap-2">
      {stop.isError && <ApiErrorAlert error={stop.error} />}
      <Button
        variant="outline"
        className="w-fit"
        disabled={stop.isPending}
        onClick={() =>
          stop.mutate(undefined, {
            onSuccess: (data) =>
              queryClient.setQueryData(getGetUpdatesQueryKey(), data),
          })
        }
      >
        Stop updating
      </Button>
    </div>
  )
}

/** Where a machine is with the update in progress, if any. */
function UpdateState({ node, target }: { node: NodeDto; target?: string }) {
  const live = node.live
  const failed = live?.update_status?.startsWith("failed")
  if (live?.online && failed && live.version !== target)
    return (
      <span className="block text-xs font-normal text-destructive">
        Update {live.update_status}
      </span>
    )
  if (!target || !live?.online || live.version === target) return null
  if (!live.can_update) return <Badge variant="secondary">Update by hand</Badge>
  if (live.update_status === `updating ${target}`)
    return <Badge variant="secondary">Updating…</Badge>
  return (
    <Badge variant="secondary">
      {node.main ? "Updates last" : "Update queued"}
    </Badge>
  )
}

/** Whether the main machine passes visitors' requests on to the others. */
function SharingCard({ nodes }: { nodes: NodeDto[] }) {
  const fleet = useFleet()
  const update = useUpdateFleet()
  const queryClient = useQueryClient()
  const on = fleet.data?.share_requests === true
  const open = nodes.filter(
    (n) => !n.main && n.live?.online && n.live.open_port
  )
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <Split aria-hidden className="mr-2 inline size-4" />
          Requests
        </CardTitle>
        <CardDescription>
          Visitors reach this server, and it picks the machine that runs their
          app or has the most room for it.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="flex flex-col gap-4">
          {fleet.isLoadingError && <ApiErrorAlert error={fleet.error} />}
          {update.isError && <ApiErrorAlert error={update.error} />}
          <Field orientation="horizontal">
            <Checkbox
              id="share-requests"
              checked={on}
              disabled={!fleet.data || update.isPending}
              onCheckedChange={(checked) =>
                update.mutate(
                  { data: { share_requests: checked === true } },
                  {
                    onSuccess: (data) =>
                      queryClient.setQueryData(getFleetQueryKey(), data),
                  }
                )
              }
            />
            <FieldLabel htmlFor="share-requests">
              Share requests between machines
            </FieldLabel>
          </Field>
          <p className="text-sm text-muted-foreground">
            An app runs on one machine at a time, unless its{" "}
            <code className="font-mono">app.toml</code> sets{" "}
            <code className="font-mono">max_nodes</code>.
          </p>
          {on && open.length > 0 && (
            <Alert>
              <CircleAlert />
              <AlertTitle>
                Apps can be reached directly on{" "}
                {open.map((n) => n.name).join(", ")}
              </AlertTitle>
              <AlertDescription>
                <p>
                  Requests come through this server now. If nothing else sends
                  traffic there, close the port: in{" "}
                  <code className="font-mono">/etc/dod/dod.env</code> on that
                  machine, replace{" "}
                  <code className="font-mono">RUNTIME_LISTEN=…</code> with{" "}
                  <code className="font-mono">RUNTIME_PORT=8080</code>, then run{" "}
                  <code className="font-mono">
                    sudo systemctl restart dod-node
                  </code>
                  .
                </p>
              </AlertDescription>
            </Alert>
          )}
        </div>
      </CardContent>
    </Card>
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
          ) : storage.isLoadingError ? (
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

/** Whether it reaches the other machines, and what to do if not. */
function LinkState({ node, nodes }: { node: NodeDto; nodes: NodeDto[] }) {
  const state = linkState(node, nodes)
  if (!state) return null
  if (state.problems.length > 0)
    return state.problems.map((p) => (
      <span
        key={p}
        className="max-w-sm text-xs font-normal break-words whitespace-normal text-destructive"
      >
        {p}
      </span>
    ))
  return (
    <span className="text-xs font-normal text-muted-foreground">
      {state.note}
    </span>
  )
}

function NodeRow({
  node,
  nodes,
  target,
}: {
  node: NodeDto
  nodes: NodeDto[]
  target?: string
}) {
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
        <span className="flex flex-col items-start gap-1">
          <NodeStatus node={node} />
          {live?.online && live.plain_http && (
            <Badge variant="destructive">Plain HTTP</Badge>
          )}
          {node.replace_token && (
            <Badge variant="destructive">Replace its token</Badge>
          )}
          <UpdateState node={node} target={target} />
          <LinkState node={node} nodes={nodes} />
        </span>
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
              <ReplaceToken node={node} />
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

/** A new token, and the command that puts it on the machine. */
function ReplaceToken({ node }: { node: NodeDto }) {
  const [open, setOpen] = useState(false)
  const [allowHttp, setAllowHttp] = useState(false)
  const replace = useReplaceNodeToken()
  const queryClient = useQueryClient()
  const domains = useGetDomains({ query: { enabled: open } })
  const plain = domains.data?.public_url.startsWith("http://") === true
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        setOpen(o)
        if (o) {
          replace.reset()
          setAllowHttp(false)
        }
      }}
    >
      <DialogTrigger asChild>
        <Button variant="ghost" size="sm">
          New token
        </Button>
      </DialogTrigger>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>
            {replace.isSuccess
              ? `Run this on ${node.name}`
              : `A new token for ${node.name}`}
          </DialogTitle>
          <DialogDescription>
            {replace.isSuccess
              ? "As root. The old token no longer works, and this one is shown only now."
              : "The old one stops working at once. Until you run the new command on the machine, its apps keep running, but it hears of no deploys or changed secrets and the other machines don't let it in."}
          </DialogDescription>
        </DialogHeader>
        {node.replace_token && !replace.isSuccess && (
          <Alert>
            <CircleAlert />
            <AlertDescription>
              Whoever added this machine has seen its token and isn&apos;t an
              admin any more.
            </AlertDescription>
          </Alert>
        )}
        {replace.isError && <ApiErrorAlert error={replace.error} />}
        {replace.isSuccess ? (
          <>
            <CopyField label="join command" value={replace.data.join_command} />
            <DialogFooter>
              <Button onClick={() => setOpen(false)}>Done</Button>
            </DialogFooter>
          </>
        ) : (
          <>
            {plain && (
              <Field orientation="horizontal">
                <Checkbox
                  id={`replace-http-${node.name}`}
                  checked={allowHttp}
                  onCheckedChange={(on) => setAllowHttp(on === true)}
                />
                <FieldLabel htmlFor={`replace-http-${node.name}`}>
                  This server has no HTTPS: both machines are on a private
                  network
                </FieldLabel>
              </Field>
            )}
            <DialogFooter>
              <Button variant="outline" onClick={() => setOpen(false)}>
                Cancel
              </Button>
              <Button
                disabled={
                  replace.isPending || !domains.data || (plain && !allowHttp)
                }
                onClick={() =>
                  replace.mutate(
                    {
                      name: node.name,
                      data: { allow_http: plain && allowHttp },
                    },
                    {
                      onSuccess: () =>
                        void queryClient.invalidateQueries({
                          queryKey: getListNodesQueryKey(),
                        }),
                    }
                  )
                }
              >
                {replace.isPending ? "Replacing…" : "Replace the token"}
              </Button>
            </DialogFooter>
          </>
        )}
      </DialogContent>
    </Dialog>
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
            Its token stops working at once, and the key that opens app secrets
            in the bucket is replaced, so it can&apos;t read new ones. It stops
            its apps, and the other machines take over their data. Uninstall it
            there when you&apos;re ready (install.sh --uninstall).
          </AlertDialogDescription>
        </AlertDialogHeader>
        <Alert>
          <CircleAlert />
          <AlertTitle>If the machine isn&apos;t yours any more</AlertTitle>
          <AlertDescription>
            <p>
              It still has the bucket&apos;s S3 keys, and the secrets of apps it
              ran. Make new S3 keys at your provider and run{" "}
              <code className="font-mono">sudo dod-server bucket keys</code> on
              the main server, then change those apps&apos; secrets.
            </p>
          </AlertDescription>
        </Alert>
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
  const domains = useGetDomains({ query: { enabled: open } })
  // The new machine would get the bucket's keys unencrypted.
  const plain = domains.data?.public_url.startsWith("http://") === true
  const [allowHttp, setAllowHttp] = useState(false)

  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const name = String(new FormData(e.currentTarget).get("name") ?? "").trim()
    create.mutate(
      { data: { name, allow_http: plain && allowHttp } },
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
        if (o) {
          create.reset()
          setAllowHttp(false)
        }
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
            {shared && plain && (
              <>
                <Alert>
                  <CircleAlert />
                  <AlertTitle>This server has no HTTPS yet</AlertTitle>
                  <AlertDescription>
                    <p>
                      The new machine gets the bucket&apos;s keys and app
                      secrets from {domains.data?.public_url}, which anyone on
                      the way could read. Set the console&apos;s domain first,
                      under Domains.
                    </p>
                  </AlertDescription>
                </Alert>
                <Field orientation="horizontal">
                  <Checkbox
                    id="allow-http"
                    checked={allowHttp}
                    onCheckedChange={(on) => setAllowHttp(on === true)}
                  />
                  <FieldLabel htmlFor="allow-http">
                    Join anyway: both machines are on a private network
                  </FieldLabel>
                </Field>
              </>
            )}
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setOpen(false)}
              >
                Cancel
              </Button>
              <Button
                type="submit"
                disabled={
                  create.isPending ||
                  !shared ||
                  !domains.data ||
                  (plain && !allowHttp)
                }
              >
                {create.isPending ? "Adding…" : "Get the join command"}
              </Button>
            </DialogFooter>
          </form>
        )}
      </DialogContent>
    </Dialog>
  )
}
