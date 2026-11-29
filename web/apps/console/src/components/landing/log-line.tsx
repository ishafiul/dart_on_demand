import { TerminalLine } from "@workspace/ui/components/terminal"

/** One line of node log output, in the runtime's format. */
export type Log = {
  id: number
  time: string
  ev: "req" | "start" | "stop" | "info" | "skip"
  app: string
  msg: string
  /** Highlighted text after the message, such as "cold start". */
  hl?: string
}

export function LogLine({ line }: { line: Log }) {
  if (line.ev === "skip") {
    return <TerminalLine tone="muted">· · · {line.msg} · · ·</TerminalLine>
  }
  return (
    <TerminalLine>
      <span className="hidden text-terminal-muted tabular-nums sm:inline">
        {line.time}
      </span>
      <span
        data-ev={line.ev}
        className="w-10 shrink-0 data-[ev=info]:text-terminal-info data-[ev=start]:text-terminal-success data-[ev=stop]:text-terminal-warning"
      >
        {line.ev}
      </span>
      <span className="hidden w-20 shrink-0 text-terminal-muted sm:inline">
        {line.app}
      </span>
      <span className="min-w-0 flex-1 truncate">
        {line.msg}
        {line.hl && <span className="text-terminal-success"> {line.hl}</span>}
      </span>
    </TerminalLine>
  )
}
