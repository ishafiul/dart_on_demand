import { Link, createFileRoute } from "@tanstack/react-router"

import { C, Code, H2, P, PageTitle } from "@/components/docs/prose"

export const Route = createFileRoute("/docs/cli")({
  head: () => ({ meta: [{ title: "CLI · Docs · Dart on Demand" }] }),
  component: CliDocs,
})

function CliDocs() {
  return (
    <>
      <PageTitle lead="Everything dod does, on one page. Run dod <command> --help for the details of any of them.">
        CLI
      </PageTitle>
      <P>
        Install it and sign in as in{" "}
        <Link to="/docs/start" className="underline underline-offset-4">
          Get started
        </Link>
        . In a project folder, commands that need an app use the name in <C>pubspec.yaml</C>.
      </P>

      <H2 id="account">Your account</H2>
      <Code>{`
dod login --api https://deploy.craftiq.studio   # sign in (opens the browser)
dod update                                       # get the newest dod
dod whoami                                       # who you are, your teams, what you may do
dod logout                                       # sign out and revoke this machine's token
`}</Code>

      <H2 id="apps">Apps</H2>
      <Code>{`
dod init my_app             # start a project (--template plain, shelf or site)
dod deploy                  # build this folder for the server, upload, make it live
dod deploy --check          # make it live only if it starts
dod deploy -m "New prices"  # with a note, for dod versions and the console
dod build                   # build only, into .dart_tool/dod/<name>/
dod apps                    # your apps and their live versions
dod versions demo           # an app's versions, newest first (* = live)
dod rollback demo           # make the version before live again
dod rollback demo 3f2a      # or a version by its id (a prefix is enough)
dod restart demo            # a new process with the same version
dod logs demo --requests --status 5xx --since 1h   # the last hour's failed requests
dod history demo            # who deployed, rolled back or removed it
dod remove demo             # take it offline (it can be rolled back)
dod erase demo              # delete what an offline app stored
`}</Code>

      <H2 id="env">Settings and secrets</H2>
      <P>
        Values are encrypted and can't be read back. The app restarts with them, and reads them
        as normal environment variables (<C>Platform.environment['API_KEY']</C>).
      </P>
      <Code>{`
dod env set API_KEY         # type the value without it showing
dod env set MODE=prod       # or give it here
dod env set --file .env     # every variable of a file
dod env list                # names only, never values
dod env unset MODE
`}</Code>

      <H2 id="ai">AI assistants</H2>
      <P>
        <C>dod mcp</C> gives an assistant these commands as tools, and the docs to use them. Add it,
        then ask the assistant to set up dod, or to make or convert an app. All the steps are in{" "}
        <Link to="/docs/start" hash="ai" className="underline underline-offset-4">
          Get started
        </Link>
        .
      </P>
      <Code>{`
claude mcp add --scope user dod -- dod mcp      # Claude Code
codex mcp add dod -- dod mcp                    # Codex
npx skills add ishafiul/dart_on_demand -g   # the skill: how to use it
dod mcp --read-only                             # only the tools that change nothing
`}</Code>

      <H2 id="teams">Teams</H2>
      <P>Apps belong to teams. You start with your own; make one to share apps.</P>
      <Code>{`
dod team create acme
dod team add acme friend@example.com   # --owner to let them add people
dod team accept acme                   # join a team that added you
dod team members acme
dod team rename acme acme-inc
dod team delete acme-inc               # one without apps
dod move shop --to acme                # an app, with its address, secrets and data
dod deploy --team acme                 # a new app goes to this team
`}</Code>

      <H2 id="tokens">Tokens for CI</H2>
      <Code>{`
dod token create github-actions --expires 90   # shown once
dod token create shop-ci --app shop --scope "apps:read apps:deploy"   # for one app only (--team for one team)
DOD_API=https://deploy.craftiq.studio DOD_TOKEN=<token> dod deploy
dod token list
dod token revoke 3
`}</Code>
    </>
  )
}
