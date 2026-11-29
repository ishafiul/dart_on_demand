import type { QueryClient } from "@tanstack/react-query"
import {
  HeadContent,
  Link,
  ScriptOnce,
  Scripts,
  createRootRouteWithContext,
} from "@tanstack/react-router"
import { Button } from "@workspace/ui/components/button"

import appCss from "@workspace/ui/globals.css?url"
import { themeScript } from "@/components/theme-toggle"

export const Route = createRootRouteWithContext<{ queryClient: QueryClient }>()(
  {
    head: () => ({
      meta: [
        { charSet: "utf-8" },
        { name: "viewport", content: "width=device-width, initial-scale=1" },
        { title: "Dart on Demand" },
        {
          name: "description",
          content:
            "Deploy Dart servers that start in milliseconds and cost nothing while idle.",
        },
      ],
      links: [{ rel: "stylesheet", href: appCss }],
    }),
    notFoundComponent: NotFound,
    shellComponent: RootDocument,
  }
)

function NotFound() {
  return (
    <main className="mx-auto flex min-h-svh max-w-md flex-col items-center justify-center gap-4 p-6 text-center">
      <h1 className="font-heading text-2xl font-semibold">Page not found</h1>
      <p className="text-muted-foreground">There's nothing at this address.</p>
      <Button asChild variant="outline">
        <Link to="/">Back home</Link>
      </Button>
    </main>
  )
}

function RootDocument({ children }: { children: React.ReactNode }) {
  return (
    // The theme script sets the `dark` class before the page paints, so the
    // server's markup and the browser's differ on <html> by design.
    <html lang="en" suppressHydrationWarning>
      <head>
        <ScriptOnce>{themeScript}</ScriptOnce>
        <HeadContent />
      </head>
      <body className="bg-background text-foreground antialiased">
        {children}
        <Scripts />
      </body>
    </html>
  )
}
