import { Link, Outlet, createFileRoute, redirect } from "@tanstack/react-router"

import { landingOnly } from "@/lib/site"

export const Route = createFileRoute("/console")({
  // The public landing-page build has no console.
  beforeLoad: () => {
    if (landingOnly) throw redirect({ to: "/" })
  },
  head: () => ({ meta: [{ title: "Console · Dart on Demand" }] }),
  component: ConsoleLayout,
})

function ConsoleLayout() {
  return (
    <div className="flex min-h-svh flex-col">
      <header className="border-b">
        <div className="mx-auto flex h-14 max-w-6xl items-center gap-6 px-6">
          <Link to="/" className="font-heading font-semibold">
            Dart on Demand
          </Link>
          <nav className="flex items-center gap-4 text-sm">
            <Link
              to="/console"
              activeOptions={{ exact: true }}
              className="text-muted-foreground data-[status=active]:text-foreground"
            >
              Apps
            </Link>
          </nav>
        </div>
      </header>
      <main className="mx-auto w-full max-w-6xl flex-1 px-6 py-10">
        <Outlet />
      </main>
    </div>
  )
}
