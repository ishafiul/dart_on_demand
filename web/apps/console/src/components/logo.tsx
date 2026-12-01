import { Link } from "@tanstack/react-router"

export function Logo() {
  return (
    <Link to="/console" className="flex items-center gap-2 font-semibold whitespace-nowrap">
      <span className="grid size-6 place-items-center rounded-md bg-primary text-xs font-bold text-primary-foreground">
        d
      </span>
      Dart on Demand
    </Link>
  )
}
