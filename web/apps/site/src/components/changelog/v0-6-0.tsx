import { Advisories, AdvisoriesLink } from "@/components/changelog/advisories"
import { C, H2, List, Note, P } from "@/components/docs/prose"

export function Release060() {
  return (
    <>
      <H2 id="new">What's new</H2>
      <List>
        <li>
          <strong>Team switcher:</strong> at the top of the console's sidebar, pick whose apps,
          stores, queues and cron jobs you see: one team's, or all of yours.
        </li>
        <li>
          <strong>Joining a machine uses HTTPS.</strong> Joining sends the bucket's keys and the
          key to app secrets, so it now needs the console's domain and HTTPS. On a private network
          you can still allow plain HTTP with <C>--allow-http</C>.
        </li>
        <li>
          <strong>Machines that joined by IP address move to the domain by themselves.</strong>{" "}
          Until they do, the Fleet page marks them <strong>Plain HTTP</strong>.
        </li>
        <li>
          <strong>Removing a machine replaces the key to app secrets</strong>, and its token stops
          working at once.
        </li>
        <li>
          <strong>Change the bucket's keys</strong> with <C>sudo dod-server bucket keys</C>, for
          example after a machine was lost or stolen.
        </li>
        <li>
          <strong>Changing your password</strong> now asks whether to end your tokens too.
        </li>
      </List>

      <H2 id="security">Security fixes</H2>
      <P>
        This release fixes 12 issues found in a security review. Details are on the{" "}
        <AdvisoriesLink>security advisories</AdvisoriesLink> page.
      </P>
      <Advisories
        items={[
          {
            id: "GHSA-8ph5-pqjh-vf8q",
            severity: "High",
            summary: (
              <>
                <C>dod</C> sent your saved token to a server named in a project's <C>.env</C>.
              </>
            ),
          },
          {
            id: "GHSA-8mcf-h5q2-grgq",
            severity: "High",
            summary:
              "Anonymous requests could make a machine's reports too big, so it showed offline until restarted.",
          },
          {
            id: "GHSA-38pw-2vcv-f8cr",
            severity: "High",
            summary:
              "An app could use up a machine's memory through its output or a slow WebSocket client.",
          },
          {
            id: "GHSA-fpg7-gv4j-px8m",
            severity: "High",
            summary: (
              <>
                <C>sslrootcert</C> in an app's database address made the machine open any file.
              </>
            ),
          },
          {
            id: "GHSA-hw5c-p4xh-gwf5",
            severity: "Medium",
            summary: "An admin's limited token could act on every team.",
          },
          {
            id: "GHSA-v29x-p9m5-q6c5",
            severity: "Medium",
            summary: "Changing or resetting a password left old sessions, tokens and links working.",
          },
          {
            id: "GHSA-fcwm-xrfm-4mrg",
            severity: "Medium",
            summary: "Parallel sign-ins got past the limit on password guesses.",
          },
          {
            id: "GHSA-f6vj-qq65-r88h",
            severity: "Medium",
            summary:
              "The console could be framed, and apps on nearby domains could set its session cookie.",
          },
          {
            id: "GHSA-m96m-4969-xg65",
            severity: "Medium",
            summary: "Joining a machine by IP address sent storage keys and tokens over plain HTTP.",
          },
          {
            id: "GHSA-c7jh-63wq-7q5m",
            severity: "Medium",
            summary: "A removed machine kept working keys to the bucket and app secrets.",
          },
          {
            id: "GHSA-h43j-7837-mvgc",
            severity: "Low",
            summary: "A token that expires could create one that never does.",
          },
          {
            id: "GHSA-6cmm-qhr3-9j5p",
            severity: "Low",
            summary: (
              <>
                The <C>x-app</C> header picked the app from outside, and error pages listed every
                app.
              </>
            ),
          },
        ]}
      />

      <Note title="If a machine joined over plain HTTP">
        What it sent and got before this release could be read on the way. On a network you don't
        trust, remove it and add it again, then change the bucket's keys.
      </Note>
    </>
  )
}
