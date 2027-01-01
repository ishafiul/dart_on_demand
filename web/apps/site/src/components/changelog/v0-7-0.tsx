import { Advisories, AdvisoriesLink } from "@/components/changelog/advisories"
import { C, Code, H2, H3, List, Note, P } from "@/components/docs/prose"

export function Release070() {
  return (
    <>
      <H2 id="previews">Previews: try a change before it goes live</H2>
      <P>
        A <strong>preview</strong> is a copy of your app at its own address. The live app doesn't
        change. Show it to a teammate or test it, and when you're happy, make it live.
      </P>
      <Code>{`
dod deploy --preview                  # named after your git branch: feat/new-cart -> feat-new-cart
dod deploy --preview pr-12            # or a name you choose; deploying it again updates it
dod deploy --preview --share-data     # use the app's own variables and KV data
dod deploy --preview --days 30        # delete it after 30 days (1 to 90, default 7)
dod env set DB=... --previews         # variables only previews get, like a test database
dod preview list                      # every preview, its address and when it goes away
dod preview promote pr-12             # make that version live, without building it again
dod preview delete pr-12              # delete it now
`}</Code>
      <List>
        <li>
          <strong>Your real data is safe.</strong> A preview starts with its own empty storage,
          unless you add <C>--share-data</C>. Its cron jobs don't run, and it never takes the app's
          queue messages.
        </li>
        <li>
          <strong>In the console</strong>, each app has a <strong>Previews</strong> tab to list
          them, make one live, delete one, and set their variables.
        </li>
        <li>
          <strong>A preview for every pull request:</strong> a ready-made GitHub Action deploys a
          preview for each pull request, posts its address in a comment, updates it on every push,
          and deletes it when the pull request is closed. On your main branch it deploys the app
          itself.
        </li>
      </List>

      <H2 id="domains">Your own domains</H2>
      <P>
        An app can now live at <C>www.example.com</C> too, with up to 20 domains per app.
      </P>
      <Code>{`
dod domain add www.example.com     # prints two DNS records to create
dod domain check www.example.com   # once they exist, the app is served there
dod domain main www.example.com    # optional: the app's other addresses redirect here
dod domain list
dod domain remove www.example.com
`}</Code>
      <List>
        <li>
          HTTPS certificates are created automatically, and the server keeps trying until the
          certificate works.
        </li>
        <li>
          A small DNS check (a <C>TXT</C> record) proves the domain is yours, so nobody else on the
          server can take it.
        </li>
        <li>
          Domains belong to the app, so deploys and rollbacks keep them. You can also manage them
          under the app's <strong>Settings → Domains</strong> in the console.
        </li>
      </List>

      <H2 id="cron">Cron jobs: run now, pause, and see past runs</H2>
      <P>
        Until now you could only look at a cron job. To try one you had to wait for its time, to
        stop one you had to deploy again, and only the last run was shown.
      </P>
      <Code>{`
dod cron list                # when each job runs next, and how its last run went
dod cron runs cleanup        # its last 20 runs
dod cron run cleanup         # run it right now
dod cron pause cleanup       # stop it from running on its schedule
dod cron resume cleanup
`}</Code>
      <List>
        <li>
          <strong>Run a job now</strong>, even a paused one, to test it. Its schedule doesn't
          change. A job never runs twice at the same time.
        </li>
        <li>
          <strong>Pause and resume.</strong> A paused job stays paused through deploys, and when
          another machine takes over.
        </li>
        <li>
          <strong>Past runs:</strong> each job keeps its last 20 runs, with the error if it failed,
          how long it took, which try it was, and whether someone started it by hand.
        </li>
        <li>
          <strong>Safe on many machines:</strong> a run is saved before it starts, so if the
          machine dies halfway, another one finishes it.
        </li>
        <li>
          <strong>In the console</strong>, each job has its own page with its runs and buttons to
          run and pause it.
        </li>
      </List>

      <H2 id="queues">Queues: pause, retry, delete and send</H2>
      <P>
        Until now queues could only be looked at. When messages failed, the only fix was to write
        code. Now you can act on them from outside the app, in the console or with <C>dod</C>:
      </P>
      <Code>{`
dod queue list                                  # the app's queues, and what waits in them
dod queue messages failed-emails                # the messages, with their ids
dod queue send emails '{"to": "ada@example.com"}' --delay 60
dod queue retry failed-emails 1f3a… 7c02…       # try them again
`}</Code>
      <List>
        <li>
          <strong>Pause and resume</strong> a queue, for example while a partner's API is down. The
          app can still add messages; nothing is handed to it until you resume.
        </li>
        <li>
          <strong>Retry</strong> failed messages (dead letters) one by one, or all of them. They go
          back to the queue they came from.
        </li>
        <li>
          <strong>Delete</strong> messages, or empty a whole queue. Messages the app is working on
          at that moment are left alone.
        </li>
        <li>
          <strong>Send</strong> a message yourself, with an optional delay.
        </li>
      </List>

      <H2 id="kv">KV storage: edit your app's data</H2>
      <P>
        The console could show what an app stored, but not change it. Now both <C>dod</C> and the
        console can:
      </P>
      <Code>{`
dod kv list                                 # the app's stores
dod kv list CACHE --prefix user:            # keys in a store
dod kv get CACHE user:1                     # read a value
dod kv set CACHE user:1 '{"name": "Ada"}' --ttl 3600
dod kv set CACHE logo --file logo.png       # values can be files too
`}</Code>
      <P>
        You can also <strong>delete</strong> keys, and <strong>export</strong> and{" "}
        <strong>import</strong> a whole store. Changing data, queues and cron jobs needs a new
        permission, <C>data:write</C>, so a token that can only read can't change anything.
      </P>

      <H2 id="logs">Logs, stats and metrics</H2>
      <List>
        <li>
          <strong>App output:</strong> <C>dod logs</C> (or the <strong>Logs</strong> page in the
          console) shows what your app prints, and when it started, stopped or crashed. Add{" "}
          <C>--follow</C> to watch it live, or <C>--errors</C> to see only errors.
        </li>
        <li>
          <strong>Stats:</strong> <C>dod stats my-app --range 7d</C> shows requests, errors, speed,
          CPU and memory.
        </li>
        <li>
          <strong>Log drains:</strong> send your logs on to Grafana, Datadog, New Relic, Honeycomb,
          Axiom, Better Stack or any service that takes OpenTelemetry or JSON, to keep them longer.
        </li>
        <li>
          <strong>Prometheus metrics:</strong> each machine and the deploy service can report their
          numbers: requests, errors, speed, crashes, memory, CPU, WebSockets and more.
        </li>
        <li>
          <strong>Keep secrets out of logs:</strong> an app can hide more values from its request
          log, or keep none at all:
        </li>
      </List>
      <Code>{`
[log]
hide = ["email", "phone"]   # hide these values too
query = false               # or leave out query strings altogether
requests = false            # or keep no request log at all
`}</Code>

      <H2 id="alerts">Alerts: get told when something breaks</H2>
      <P>
        The server checks for problems every 30 seconds and tells the right people by{" "}
        <strong>email, Slack, Discord or any webhook</strong>, and again when the problem is over:
      </P>
      <List>
        <li>a machine has been offline for 3 minutes (admins)</li>
        <li>an app keeps crashing, or answers with many errors (the team's owners)</li>
        <li>a team or app reached a limit (the team's owners)</li>
        <li>an HTTPS certificate is missing or about to end</li>
        <li>the daily backup failed or is late (admins)</li>
      </List>
      <P>
        <strong>Crashing apps behave better too.</strong> An app that keeps crashing now waits a
        little longer before each restart (1 second, then 2, 4… up to 30) instead of restarting
        non-stop. The console marks it <strong>Crashing</strong> and shows why.
      </P>

      <H2 id="backups">Backups, restore and takeover</H2>
      <P>
        The deploy server holds things that exist nowhere else: accounts, teams, tokens, domains and
        the key to your app secrets.
      </P>
      <List>
        <li>
          <strong>Daily encrypted backups</strong>, keeping the last 14. Only your{" "}
          <strong>recovery key</strong> can open them. Print it once and keep it somewhere safe:{" "}
          <C>sudo dod-server backup key</C>.
        </li>
        <li>
          <strong>Restore</strong> with one command: <C>sudo dod-server restore latest</C>.
        </li>
        <li>
          <strong>Take over from a lost server:</strong> if the main server's machine dies, another
          machine that joined can become the new main server in a few minutes, with all accounts,
          domains and secrets. Your apps keep serving the whole time.
        </li>
      </List>
      <Code>{`curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash -s -- --take-over`}</Code>
      <P>
        Changes are copied to your bucket within a minute, so you lose very little. If the old
        server comes back, it sees it was replaced and stops by itself.
      </P>

      <H2 id="accounts">Safer accounts and teams</H2>
      <List>
        <li>
          <strong>Two-step sign-in</strong> with any authenticator app, with recovery codes. Admins
          can require it.
        </li>
        <li>
          <strong>Sign in with GitHub, Google</strong> or your company's sign-in service (OpenID
          Connect).
        </li>
        <li>
          <strong>Forgot your password?</strong> Get a reset link by email. You can also change your
          email address.
        </li>
        <li>
          <strong>See where you're signed in</strong>, and sign out other browsers.
        </li>
        <li>
          <strong>Tokens for one team or one app</strong>, so a CI job can only deploy what it
          should: <C>dod token create ci --app shop --scope "apps:read apps:deploy"</C>
        </li>
        <li>
          <strong>Audit log:</strong> who did what and when, for the whole server and for each
          team, including sign-ins and lockouts.
        </li>
        <li>
          <strong>Rename and delete teams, and move apps</strong> between teams (<C>dod move</C>).
          A moved app keeps its address, domains, versions, secrets, logs and data.
        </li>
      </List>

      <H2 id="limits">Fair limits on a shared server</H2>
      <List>
        <li>
          <strong>Maximums</strong> for every app's memory, CPU, processes, open files, disk and
          bandwidth. A deploy that asks for more is refused.
        </li>
        <li>
          <strong>Team quotas:</strong> how many apps, how much memory, builds, stored data and KV
          writes each team gets.
        </li>
        <li>
          <strong>Rate limits:</strong> how many requests a minute an app accepts, per visitor and
          in total.
        </li>
        <li>
          <strong>Disk and bandwidth limits</strong> per app, in <C>app.toml</C>.
        </li>
        <li>
          <strong>Private network protection:</strong> on new installs, apps can't reach the other
          machines on your network, like your database or storage server.
        </li>
      </List>

      <H2 id="cleanup">Deleting and cleaning up</H2>
      <List>
        <li>
          <strong>Delete an app or one version</strong> with <C>dod delete</C> or in the console.
        </li>
        <li>Old versions and unused files are removed every day.</li>
        <li>
          <strong>Taking an app offline keeps its data.</strong> Deleting data is its own action:{" "}
          <C>dod erase my-app</C>.
        </li>
      </List>

      <H2 id="serving">Faster static files and smoother deploys</H2>
      <List>
        <li>Text, scripts, JSON and SVG files are sent gzip-compressed automatically.</li>
        <li>Partial downloads work, so videos play in Safari and broken downloads can resume.</li>
        <li>
          Each app can set its own request time limit, up to an hour (<C>request_timeout</C>).
        </li>
        <li>
          <strong>Deploys without a pause:</strong> the new version starts next to the old one and
          takes over when it's ready. Before, one slow request could pause an app for up to 30
          seconds during a deploy.
        </li>
      </List>

      <H2 id="fixes">Bug fixes</H2>
      <List>
        <li>
          Taking an app offline deleted its stored data, though the console said a rollback would
          bring it back.
        </li>
        <li>A machine that started with an empty or wrong bucket deleted the data of every app.</li>
        <li>An app's output stopped after one line that wasn't valid UTF-8.</li>
        <li>
          The request log showed <C>127.0.0.1</C> as every visitor's address behind the proxy.
        </li>
        <li>A machine used a full CPU core when it ran out of file descriptors.</li>
        <li>WebSockets handed to durable objects ignored the chosen subprotocol.</li>
        <li>Requests could be counted twice when a machine's report timed out.</li>
        <li>Uploading the same build twice at once failed.</li>
        <li>Stopping the deploy service cut off uploads and deploys in progress.</li>
        <li>A first deploy that failed halfway left a live app with no team.</li>
        <li>Rolling back to a short version name that matched several versions now asks which.</li>
        <li>
          A huge KV <C>ttl</C> crashed the request instead of returning an error.
        </li>
        <li>Files over 10 MB from S3 weren't read whole, and big uploads stopped after 10 minutes.</li>
        <li>Old sessions, invitations and events were never deleted.</li>
      </List>

      <H2 id="security">Security</H2>
      <H3>Hardening</H3>
      <List>
        <li>
          A <strong>security policy</strong> (<C>SECURITY.md</C>) explains how to report a problem.
        </li>
        <li>
          <strong>Releases are verified:</strong> when the GitHub CLI is signed in, the installer
          checks that this project's release pipeline built the release.
        </li>
        <li>The machine service runs with extra systemd protections.</li>
      </List>
      <H3>Fixed</H3>
      <P>
        Details are on the <AdvisoriesLink>security advisories</AdvisoriesLink> page.
      </P>
      <Advisories
        items={[
          {
            id: "GHSA-4485-366v-ffwf",
            severity: "Medium",
            summary:
              "An admin's limited or expiring token could get a machine token that never expires.",
          },
        ]}
      />

      <Note title="Before you use the new features">
        <P>
          Update every machine first: editing KV data, the queue and cron controls, your own domains
          and the <C>[log]</C> settings need every machine on 0.7.0. Older machines refuse these
          actions or ignore them.
        </P>
        <P>
          Then save your recovery key with <C>sudo dod-server backup key</C>. Without it, no backup
          can be opened.
        </P>
      </Note>
    </>
  )
}
