/** The security advisories a release fixed, most severe first. */
import type { ReactNode } from "react"
import { Badge } from "@workspace/ui/components/badge"

const advisoriesUrl = "https://github.com/ishafiul/dart_on_demand/security/advisories"

export type Advisory = {
  id: string
  severity: "Critical" | "High" | "Medium" | "Low"
  summary: ReactNode
}

export function Advisories({ items }: { items: Array<Advisory> }) {
  return (
    <ul className="my-6 divide-y rounded-xl border">
      {items.map((a) => (
        <li key={a.id} className="flex flex-col gap-2 p-4 sm:flex-row sm:items-start sm:gap-4">
          <Badge
            variant={a.severity === "Critical" || a.severity === "High" ? "destructive" : "secondary"}
            className="sm:mt-0.5"
          >
            {a.severity}
          </Badge>
          <div className="min-w-0 flex-1">
            <p className="leading-6">{a.summary}</p>
            <a
              href={`${advisoriesUrl}/${a.id}`}
              className="font-mono text-sm text-muted-foreground underline underline-offset-4"
            >
              {a.id}
            </a>
          </div>
        </li>
      ))}
    </ul>
  )
}

/** The page that lists every advisory. */
export function AdvisoriesLink({ children }: { children: ReactNode }) {
  return (
    <a href={advisoriesUrl} className="underline underline-offset-4">
      {children}
    </a>
  )
}
