import { C, Code, H2, List, Note, P } from "@/components/docs/prose"

export function Release082() {
  return (
    <>
      <H2 id="new-in-dod">New in dod</H2>
      <List>
        <li>
          <strong>
            <C>dod init my_app</C>
          </strong>{" "}
          starts a project, from a plain, Shelf or static site template.
        </li>
        <li>
          <strong>
            <C>dod deploy --check</C>
          </strong>{" "}
          starts the new version first, and makes it live only if it starts.
        </li>
        <li>
          <strong>
            <C>dod deploy -m "New prices"</C>
          </strong>{" "}
          keeps a note with the version. <C>dod versions</C> and the console
          also show its commit and who deployed it.
        </li>
        <li>
          <strong>
            <C>dod restart my_app</C>
          </strong>{" "}
          gives an app a new process with the same version.
        </li>
        <li>
          <strong>
            <C>dod logs --requests</C>
          </strong>{" "}
          shows requests, with <C>--status</C>, <C>--since</C> and{" "}
          <C>--search</C>.
        </li>
        <li>
          <strong>
            <C>dod env set --file .env</C>
          </strong>{" "}
          sets every variable of a file.
        </li>
        <li>
          <strong>
            <C>dod update</C>
          </strong>{" "}
          gets the newest <C>dod</C>, and <C>dod</C> says when the server is
          newer.
        </li>
        <li>
          <strong>
            <C>--json</C>
          </strong>{" "}
          works on the commands that list things, for scripts.
        </li>
      </List>
      <H2 id="cron-jobs-in-your-time-zone">Cron jobs in your time zone</H2>
      <Code>{`
[[cron]]
name = "cleanup"
schedule = "0 3 * * *"
timezone = "Europe/Berlin"
`}</Code>
      <P>
        Without <C>timezone</C>, a job runs in UTC as before.
      </P>
      <H2 id="in-the-console">In the console</H2>
      <List>
        <li>
          <strong>New releases show sooner:</strong> the server checks every
          hour, <strong>Fleet</strong> has a <strong>Check now</strong> button,
          and the menu marks it when there is a newer release.
        </li>
        <li>
          <strong>Restart</strong> an app from its page.
        </li>
        <li>
          <strong>
            Paste a whole <C>.env</C> file
          </strong>{" "}
          into the name of a new variable to add everything in it.
        </li>
        <li>A secret keeps its line breaks, and its name keeps its case.</li>
      </List>
      <H2 id="github-action">GitHub Action</H2>
      <List>
        <li>
          <C>check: "true"</C> makes a version live only if it starts.
        </li>
        <li>Each version keeps the commit and the pull request's title.</li>
      </List>
      <H2 id="bug-fixes">Bug fixes</H2>
      <List>
        <li>
          <strong>Rollback:</strong> each <C>dod rollback</C> goes one version
          further back. A second one no longer brings back the version you left.
        </li>
        <li>
          <strong>WebSockets</strong> count as successful requests, not as
          server errors.
        </li>
        <li>
          <strong>Durable objects:</strong> requests that wait after a failed
          load share one instance, so no write is lost.
        </li>
        <li>
          <strong>Postgres pool:</strong> a new <C>max_connections</C> applies
          with the deploy.
        </li>
        <li>
          <strong>Stopping a machine</strong> no longer waits for open
          WebSockets.
        </li>
        <li>
          <strong>Slow downloads</strong> hold up only their own site or build.
        </li>
        <li>
          <strong>Memory:</strong> large files go to the bucket without being
          read into memory, and machines free the memory of stores and objects
          nobody uses.
        </li>
        <li>
          With <C>dod_platform</C>, an answer can set several cookies.
        </li>
      </List>
      <Note title="Before you update">
        This release has security fixes, so update every machine soon. A machine
        with a mistyped time or number in its <C>RUNTIME_*</C> settings now
        refuses to start and names the setting. After the update, get the new{" "}
        <C>dod_platform</C> and deploy your apps with durable objects again.
      </Note>
    </>
  )
}
