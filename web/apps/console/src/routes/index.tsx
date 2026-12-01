import { createFileRoute, redirect } from "@tanstack/react-router"

// The console is all this app serves; its home is the app list.
export const Route = createFileRoute("/")({
  beforeLoad: () => {
    throw redirect({ to: "/console", replace: true })
  },
})
