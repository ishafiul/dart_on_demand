import { Link, Outlet, createFileRoute } from "@tanstack/react-router"

import { SiteHeader } from "@/components/site-header"

export const Route = createFileRoute("/docs")({
  head: () => ({ meta: [{ title: "Docs · Dart on Demand" }] }),
  component: DocsLayout,
})

const pages = [
  { to: "/docs", label: "Overview", exact: true },
  { to: "/docs/start", label: "Get started", exact: false },
  { to: "/docs/cli", label: "CLI", exact: false },
  { to: "/docs/runner", label: "How the runner works", exact: false },
  { to: "/docs/kv", label: "Storing data (KV)", exact: false },
  { to: "/docs/objects", label: "Durable objects", exact: false },
] as const

function DocsLayout() {
  return (
    <div className="flex min-h-svh flex-col">
      <SiteHeader />
      <div className="mx-auto grid w-full max-w-6xl flex-1 gap-10 px-6 py-10 md:grid-cols-4">
        <nav aria-label="Docs" className="md:col-span-1">
          <p className="mb-3 text-xs font-medium tracking-wider text-muted-foreground uppercase">
            Docs
          </p>
          <ul className="flex flex-wrap gap-1 md:flex-col">
            {pages.map((p) => (
              <li key={p.to}>
                <Link
                  to={p.to}
                  activeOptions={{ exact: p.exact }}
                  className="block rounded-md px-3 py-1.5 text-sm text-muted-foreground hover:bg-muted hover:text-foreground data-[status=active]:bg-muted data-[status=active]:font-medium data-[status=active]:text-foreground"
                >
                  {p.label}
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
