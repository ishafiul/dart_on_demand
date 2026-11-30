import { Link } from "@tanstack/react-router"
import { Button } from "@workspace/ui/components/button"

import { ThemeToggle } from "@/components/theme-toggle"
import { landingOnly } from "@/lib/site"

export function Logo() {
  return (
    <Link to="/" className="flex items-center gap-2 font-semibold whitespace-nowrap">
      <span className="grid size-6 place-items-center rounded-md bg-primary text-xs font-bold text-primary-foreground">
        d
      </span>
      Dart on Demand
    </Link>
  )
}

export function SiteHeader() {
  return (
    <header className="sticky top-0 z-10 border-b bg-background/85 backdrop-blur">
      <div className="mx-auto flex h-15 max-w-6xl items-center justify-between gap-4 px-6">
        <Logo />
        <nav className="flex items-center gap-1">
          <Button asChild variant="ghost" className="hidden sm:inline-flex">
            <Link to="/" hash="how">
              How it works
            </Link>
          </Button>
          <Button asChild variant="ghost">
            <Link to="/docs">Docs</Link>
          </Button>
          <ThemeToggle />
          {!landingOnly && (
            <Button asChild variant="ghost" className="hidden sm:inline-flex">
              <Link to="/console">Sign in</Link>
            </Button>
          )}
          <Button asChild>
            <Link to="/request-invite">Request an invite</Link>
          </Button>
        </nav>
      </div>
    </header>
  )
}
