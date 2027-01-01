import { useEffect, useRef, useState } from "react"
import { useQueryClient } from "@tanstack/react-query"
import {
  Link,
  Outlet,
  createFileRoute,
  useNavigate,
  useRouterState,
} from "@tanstack/react-router"
import { useSignOut } from "@workspace/api/endpoints/session"
import { useMe } from "@workspace/api/endpoints/users"
import { ApiError } from "@workspace/api/fetcher"
import { Button } from "@workspace/ui/components/button"
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
  SheetTrigger,
} from "@workspace/ui/components/sheet"
import { Skeleton } from "@workspace/ui/components/skeleton"
import {
  AppWindow,
  Archive,
  BellRing,
  Bot,
  Building2,
  Box,
  Clock,
  Database,
  Forward,
  Gauge,
  Globe,
  KeyRound,
  Layers,
  LogOut,
  Menu,
  ScrollText,
  Server,
  UserRound,
  Users,
  UsersRound,
} from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { ConnectionLost } from "@/components/connection-lost"
import { Logo } from "@/components/logo"
import { BackupAlert } from "@/components/console/backup-alert"
import { TeamSwitcher } from "@/components/console/team-switcher"
import { TwoStepFirst } from "@/components/console/two-step"
import { UpdateBadge } from "@/components/console/update-badge"
import { ThemeToggle } from "@/components/theme-toggle"

export const Route = createFileRoute("/console")({
  head: () => ({ meta: [{ title: "Console · Dart on Demand" }] }),
  component: ConsoleLayout,
})

const groups = [
  {
    label: "Build",
    links: [
      { to: "/console", label: "Apps", icon: AppWindow, exact: true, admin: false },
      { to: "/console/alerts", label: "Alerts", icon: BellRing, exact: false, admin: false },
      { to: "/console/assistants", label: "AI assistants", icon: Bot, exact: false, admin: false },
    ],
  },
  {
    label: "Storage",
    links: [
      { to: "/console/kv", label: "KV", icon: Database, exact: false, admin: false },
      { to: "/console/objects", label: "Durable objects", icon: Box, exact: false, admin: false },
    ],
  },
  {
    label: "Messaging & jobs",
    links: [
      { to: "/console/queues", label: "Queues", icon: Layers, exact: false, admin: false },
      { to: "/console/cron", label: "Cron jobs", icon: Clock, exact: false, admin: false },
    ],
  },
  {
    label: "Platform",
    links: [
      { to: "/console/fleet", label: "Fleet", icon: Server, exact: false, admin: true },
      { to: "/console/domains", label: "Domains", icon: Globe, exact: false, admin: true },
      { to: "/console/quotas", label: "Quotas", icon: Gauge, exact: false, admin: true },
      { to: "/console/audit-log", label: "Audit log", icon: ScrollText, exact: false, admin: true },
      { to: "/console/backups", label: "Backups", icon: Archive, exact: false, admin: true },
    ],
  },
  {
    label: "Settings",
    links: [
      { to: "/console/teams", label: "Teams", icon: UsersRound, exact: false, admin: false },
      { to: "/console/all-teams", label: "All teams", icon: Building2, exact: false, admin: true },
      { to: "/console/users", label: "Users", icon: Users, exact: false, admin: true },
      { to: "/console/log-drains", label: "Log drains", icon: Forward, exact: false, admin: false },
      { to: "/console/tokens", label: "Tokens", icon: KeyRound, exact: false, admin: false },
      { to: "/console/account", label: "Account", icon: UserRound, exact: false, admin: false },
    ],
  },
] as const

function ConsoleLayout() {
  const me = useMe({ query: { retry: false } })
  const navigate = useNavigate()
  const signedOut = me.error instanceof ApiError && me.error.status === 401
  const redirected = useRef(false)
  const onBackups = useRouterState({
    select: (s) => s.location.pathname.startsWith("/console/backups"),
  })

  // Signed out (or the session expired): sign in, then come back here.
  // Once: while the navigation runs this layout is still mounted, and the
  // address it would read is already the login page's.
  useEffect(() => {
    if (!signedOut || redirected.current) return
    redirected.current = true
    const next = window.location.pathname + window.location.search
    void navigate({ to: "/login", search: { next }, replace: true })
  }, [signedOut, navigate])

  if (me.isPending || signedOut) {
    return (
      <div className="mx-auto flex max-w-6xl flex-col gap-3 p-10">
        <Skeleton className="h-8 w-48" />
        <Skeleton className="h-32 w-full" />
      </div>
    )
  }
  if (me.isLoadingError) {
    return (
      <div className="mx-auto max-w-xl p-10">
        <ApiErrorAlert error={me.error} />
      </div>
    )
  }

  return (
    <div className="flex min-h-svh">
      <aside className="sticky top-0 hidden h-svh w-60 shrink-0 flex-col gap-6 overflow-y-auto border-r p-4 md:flex">
        <Logo />
        <TeamSwitcher />
        <Nav admin={me.data.admin} />
        <div className="mt-auto flex flex-col gap-2">
          <p className="truncate text-xs text-muted-foreground">
            {me.data.email}
            {me.data.admin ? " · admin" : ""}
          </p>
          <SignOutButton />
        </div>
      </aside>
      <div className="flex min-w-0 flex-1 flex-col">
        <header className="flex h-14 items-center justify-between gap-4 border-b px-6">
          <div className="flex items-center gap-2 md:hidden">
            <MobileMenu admin={me.data.admin} />
            <Logo />
          </div>
          <div className="ml-auto flex items-center gap-1">
            <ThemeToggle />
            <div className="md:hidden">
              <SignOutButton />
            </div>
          </div>
        </header>
        <main className="mx-auto w-full max-w-5xl flex-1 px-6 py-8">
          <ConnectionLost />
          {me.data.admin && !onBackups && !me.data.two_step_setup && (
            <div className="mb-6 empty:hidden">
              <BackupAlert />
            </div>
          )}
          {me.data.two_step_setup ? <TwoStepFirst email={me.data.email} /> : <Outlet />}
        </main>
      </div>
    </div>
  )
}

/** Every page, in groups; Users, Fleet and Domains are for admins only. */
function Nav({ admin, onNavigate }: { admin: boolean; onNavigate?: () => void }) {
  return (
    <nav aria-label="Console" className="flex flex-col gap-4">
      {groups.map((g) => {
        const links = g.links.filter((l) => !l.admin || admin)
        if (links.length === 0) return null
        return (
          <div key={g.label} className="flex flex-col gap-1">
            <p className="px-3 text-xs font-medium text-muted-foreground">{g.label}</p>
            {links.map((l) => (
              <Button key={l.to} asChild variant="ghost" className="justify-start">
                <Link
                  to={l.to}
                  activeOptions={{ exact: l.exact }}
                  onClick={onNavigate}
                  className="text-muted-foreground data-[status=active]:bg-muted data-[status=active]:text-foreground"
                >
                  <l.icon />
                  {l.label}
                  {l.to === "/console/fleet" && <UpdateBadge />}
                </Link>
              </Button>
            ))}
          </div>
        )
      })}
    </nav>
  )
}

/** The same pages on a phone, in a drawer. */
function MobileMenu({ admin }: { admin: boolean }) {
  const [open, setOpen] = useState(false)
  return (
    <Sheet open={open} onOpenChange={setOpen}>
      <SheetTrigger asChild>
        <Button variant="ghost" size="icon" aria-label="Menu">
          <Menu />
        </Button>
      </SheetTrigger>
      <SheetContent side="left">
        <SheetHeader>
          <SheetTitle>Console</SheetTitle>
          <SheetDescription className="sr-only">Go to a page</SheetDescription>
        </SheetHeader>
        <div className="flex flex-col gap-6 overflow-y-auto px-4 pb-4">
          <TeamSwitcher onNavigate={() => setOpen(false)} />
          <Nav admin={admin} onNavigate={() => setOpen(false)} />
        </div>
      </SheetContent>
    </Sheet>
  )
}

function SignOutButton() {
  const signOut = useSignOut()
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  return (
    <Button
      variant="ghost"
      size="sm"
      className="justify-start"
      disabled={signOut.isPending}
      onClick={() =>
        signOut.mutate(undefined, {
          onSettled: () => {
            queryClient.clear()
            void navigate({ to: "/login" })
          },
        })
      }
    >
      <LogOut />
      Sign out
    </Button>
  )
}
