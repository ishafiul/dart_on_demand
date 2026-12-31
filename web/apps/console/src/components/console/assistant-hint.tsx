import { Link } from "@tanstack/react-router"
import { Terminal, TerminalLine } from "@workspace/ui/components/terminal"

/** The short way to deploy with an AI assistant, for when there are no apps yet. */
export function AssistantHint({ team }: { team?: string | null }) {
  return (
    <>
      <p className="text-sm text-muted-foreground">
        Or let an AI assistant do it. Give it dod's tools and the skill (Claude Code here;{" "}
        <Link to="/console/assistants" className="underline underline-offset-4">
          other assistants
        </Link>
        ):
      </p>
      <Terminal size="auto">
        <TerminalLine tone="muted">$ claude mcp add --scope user dod -- dod mcp</TerminalLine>
        <TerminalLine tone="muted">$ npx skills add ishafiul/dart_on_demand -g</TerminalLine>
      </Terminal>
      <p className="text-sm text-muted-foreground">
        Then ask it: “Set up dod for {window.location.origin} and deploy this project
        {team ? ` to the team ${team}` : ""}.”
      </p>
    </>
  )
}
