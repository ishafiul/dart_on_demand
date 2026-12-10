import { useEffect, useRef } from "react"
import { useQueryClient } from "@tanstack/react-query"
import {
  Link,
  Outlet,
  createFileRoute,
  useNavigate,
} from "@tanstack/react-router"
import { useSignOut } from "@workspace/api/endpoints/session"
import { useMe } from "@workspace/api/endpoints/users"
import { ApiError } from "@workspace/api/fetcher"
import { Button } from "@workspace/ui/components/button"
import { Skeleton } from "@workspace/ui/components/skeleton"
import { AppWindow, Globe, KeyRound, LogOut, Server, UserRound, Users, UsersRound } from "lucide-react"

import { ApiErrorAlert } from "@/components/api-error"
import { Logo } from "@/components/logo"
import { ThemeToggle } from "@/components/theme-toggle"

export const Route = createFileRoute("/console")({
  head: () => ({ meta: [{ title: "Console · Dart on Demand" }] }),
  component: ConsoleLayout,
})

const nav = [
  { to: "/console", label: "Apps", icon: AppWindow, exact: true, admin: false },
  { to: "/console/teams", label: "Teams", icon: UsersRound, exact: false, admin: false },
  { to: "/console/users", label: "Users", icon: Users, exact: false, admin: true },
  { to: "/console/fleet", label: "Fleet", icon: Server, exact: false, admin: true },
  { to: "/console/domains", label: "Domains", icon: Globe, exact: false, admin: true },
  { to: "/console/tokens", label: "Tokens", icon: KeyRound, exact: false, admin: false },
  { to: "/console/account", label: "Account", icon: UserRound, exact: false, admin: false },
] as const

function ConsoleLayout() {
  const me = useMe({ query: { retry: false } })
  const navigate = useNavigate()
  const signedOut = me.error instanceof ApiError && me.error.status === 401
  const redirected = useRef(false)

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
  if (me.isError) {
    return (
      <div className="mx-auto max-w-xl p-10">
        <ApiErrorAlert error={me.error} />
      </div>
    )
  }

  const team = me.data.teams[0]?.name
  // Users, Fleet and Domains are for admins only.
  const links = nav.filter((n) => !n.admin || me.data.admin)
  return (
    <div className="flex min-h-svh">
      <aside className="sticky top-0 hidden h-svh w-60 shrink-0 flex-col gap-6 border-r p-4 md:flex">
        <Logo />
        {team && (
          <p className="truncate text-sm text-muted-foreground">
            Team <span className="font-medium text-foreground">{team}</span>
          </p>
        )}
        <nav className="flex flex-col gap-1">
          {links.map((n) => (
            <Button key={n.to} asChild variant="ghost" className="justify-start">
              <Link
                to={n.to}
                activeOptions={{ exact: n.exact }}
                className="text-muted-foreground data-[status=active]:bg-muted data-[status=active]:text-foreground"
              >
                <n.icon />
                {n.label}
              </Link>
            </Button>
          ))}
        </nav>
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
          <div className="md:hidden">
            <Logo />
          </div>
          <div className="ml-auto flex items-center gap-1">
            <ThemeToggle />
            <div className="md:hidden">
              <SignOutButton />
            </div>
          </div>
        </header>
        <main className="mx-auto w-full max-w-5xl flex-1 px-6 py-8 pb-24 md:pb-8">
          <Outlet />
        </main>
      </div>
      <nav className="fixed inset-x-0 bottom-0 flex border-t bg-background md:hidden">
        {links.map((n) => (
          <Link
            key={n.to}
            to={n.to}
            activeOptions={{ exact: n.exact }}
            className="flex flex-1 flex-col items-center gap-1 py-2 text-xs text-muted-foreground data-[status=active]:text-foreground"
          >
            <n.icon className="size-5" />
            {n.label}
          </Link>
        ))}
      </nav>
    </div>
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
