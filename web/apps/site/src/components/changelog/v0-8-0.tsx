import { C, Code, H2, List, Note, P } from "@/components/docs/prose"

export function Release080() {
  return (
    <>
      <H2 id="ai-assistants">AI assistants</H2>
      <List>
        <li>
          <strong>
            <C>dod mcp</C>
          </strong>{" "}
          gives an AI assistant the <C>dod</C> commands as tools, except
          following logs. It can also set your server's address and start the
          sign-in, which you finish in your browser. Add <C>--read-only</C> to
          leave out every tool that changes something.
        </li>
        <li>
          <strong>A skill</strong> teaches the assistant to make a new app,
          convert an existing one and use each feature.
        </li>
      </List>
      <P>Set them up in Claude Code:</P>
      <Code>{`
claude mcp add --scope user dod -- dod mcp
npx skills add ishafiul/dart_on_demand -g
`}</Code>
      <P>
        For Codex, Cursor and VS Code, see the <strong>AI assistants</strong>{" "}
        page in the console, or{" "}
        <a
          href="https://github.com/ishafiul/dart_on_demand/blob/main/docs/ai.md"
          className="underline underline-offset-4"
        >
          the guide
        </a>
        , which also says what an assistant may do.
      </P>
      <H2 id="in-the-console">In the console</H2>
      <List>
        <li>
          <strong>Apps</strong> are cards, last deployed first, with their CPU,
          memory and requests, and a menu to visit them or open their analytics,
          logs and settings.
        </li>
        <li>
          <strong>While the server can't be reached</strong>, such as during an
          update, pages keep what they loaded and what you typed, and recover by
          themselves.
        </li>
        <li>
          <strong>When an action fails</strong>, its dialog stays open and says
          why.
        </li>
        <li>
          <strong>Charts</strong> show errors in color and have readable labels.
        </li>
        <li>
          <strong>Logs</strong> show the date of older entries, and the address
          keeps your filters, so you can share or reload it.
        </li>
        <li>
          <strong>On phones</strong>, tabs and team cards fit better.
        </li>
      </List>
      <Note title="Before you update">
        There is nothing to change. Update <C>dod</C> on developers' machines
        for the AI assistant tools, and the main server for the new console.
      </Note>
    </>
  )
}
