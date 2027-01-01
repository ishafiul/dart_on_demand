import { Link, Outlet, createFileRoute } from "@tanstack/react-router"

import { releases } from "@/components/changelog/releases"
import { SiteHeader } from "@/components/site-header"

export const Route = createFileRoute("/changelog")({
  head: () => ({ meta: [{ title: "Changelog · Dart on Demand" }] }),
  component: ChangelogLayout,
})

const linkClass =
  "block rounded-md px-3 py-1.5 text-sm text-muted-foreground hover:bg-muted hover:text-foreground data-[status=active]:bg-muted data-[status=active]:font-medium data-[status=active]:text-foreground"

function ChangelogLayout() {
  return (
    <div className="flex min-h-svh flex-col">
      <SiteHeader />
      <div className="mx-auto grid w-full max-w-6xl flex-1 gap-10 px-6 py-10 md:grid-cols-4">
        <nav aria-label="Releases" className="md:col-span-1">
          <p className="mb-3 text-xs font-medium tracking-wider text-muted-foreground uppercase">
            Changelog
          </p>
          <ul className="flex flex-wrap gap-1 md:flex-col">
            <li>
              <Link to="/changelog" activeOptions={{ exact: true }} className={linkClass}>
                All releases
              </Link>
            </li>
            {releases.map((r) => (
              <li key={r.version}>
                <Link to="/changelog/$version" params={{ version: r.version }} className={linkClass}>
                  {r.version}
                </Link>
              </li>
            ))}
          </ul>
        </nav>
        <main className="min-w-0 md:col-span-3">
          <article className="max-w-3xl">
            <Outlet />
          </article>
        </main>
      </div>
    </div>
  )
}
