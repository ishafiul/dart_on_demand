import { C, H2, List, Note, P } from "@/components/docs/prose"

export function Release0100() {
  return (
    <>
      <H2 id="deploy-from-github">Deploy from GitHub</H2>
      <P>
        Connect an app to a repository in the console, and every push to its
        branch deploys it. There is no <C>DOD_TOKEN</C> to make or store.
      </P>
      <List>
        <li>
          <strong>An app you have:</strong> connect it in its{" "}
          <strong>Settings</strong>, under <strong>GitHub</strong>, however it
          was deployed until now. <C>dod deploy</C> keeps working.
        </li>
        <li>
          <strong>A new app:</strong> use <strong>Import from GitHub</strong>{" "}
          on the <strong>Apps</strong> page.
        </li>
        <li>
          <strong>The workflow is written for you.</strong>{" "}
          <strong>Open pull request</strong> adds one for your project: Dart,
          Dart Frog, Flutter or plain files. Merge it, and that push is the
          first deploy.
        </li>
        <li>
          <strong>Previews:</strong> each pull request can get one at its own
          address.
        </li>
        <li>
          <strong>Several apps in one repository</strong> work too: each has its
          own folder and branch.
        </li>
      </List>
      <P>
        Before the first one, an admin presses <strong>Make GitHub App</strong>{" "}
        there or on the <strong>Fleet</strong> page, once for the whole server.{" "}
        <a
          href="https://github.com/ishafiul/dart_on_demand/blob/main/docs/github.md"
          className="underline underline-offset-4"
        >
          The guide
        </a>{" "}
        has every step.
      </P>
      <H2 id="where-it-builds">Where it builds</H2>
      <P>
        GitHub Actions builds the app and sends the result to your server, which
        only runs it. Each run proves which repository it is in, and gets access
        to its one app for an hour.
      </P>
      <H2 id="who-can-deploy">Who can deploy</H2>
      <List>
        <li>
          <strong>Connecting</strong> takes a GitHub account that can push to
          the repository.
        </li>
        <li>
          <strong>The connected branch</strong> deploys the app. Anyone who can
          push to it can deploy, so protect it on GitHub if that is too many
          people.
        </li>
        <li>
          <strong>Pull requests and other branches</strong> can only deploy
          previews, without the app's data. Those from forks and from Dependabot
          get nothing.
        </li>
        <li>
          <strong>The audit log</strong> shows each time a run got access.
        </li>
      </List>
      <H2 id="github-action">GitHub Action</H2>
      <List>
        <li>
          <C>token</C> is optional for an app that is connected to the
          repository: give the job <C>id-token: write</C> instead. Workflows
          with a <C>DOD_TOKEN</C> keep working as they are.
        </li>
      </List>
      <H2 id="good-to-know">Good to know</H2>
      <List>
        <li>
          It was tested against a stand-in for GitHub, not yet with github.com
          itself. Try it with an app that isn't critical first.
        </li>
      </List>
      <Note title="Before you update">
        Update the main server first. GitHub has to be able to reach it, so it
        needs a domain or a public address: on <C>localhost</C> you can't open
        the pull request with the workflow.
      </Note>
    </>
  )
}
