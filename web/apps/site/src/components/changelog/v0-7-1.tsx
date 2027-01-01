import { Advisories, AdvisoriesLink } from "@/components/changelog/advisories"
import { C, H2, List, Note, P } from "@/components/docs/prose"

export function Release071() {
  return (
    <>
      <H2 id="security-fixes">Security fixes</H2>
      <P>
        This release fixes 4 issues. Details are on the{" "}
        <AdvisoriesLink>security advisories</AdvisoriesLink> page.
      </P>
      <Advisories
        items={[
          {
            id: "GHSA-f4xx-r7xw-r3w3",
            severity: "Medium",
            summary:
              "A bad answer from the main server could run commands as root on a machine that joins.",
          },
          {
            id: "GHSA-3xx8-r42f-x7vc",
            severity: "Medium",
            summary:
              "Sign-in attempts with very long emails could fill the main server's memory.",
          },
          {
            id: "GHSA-wjhg-f8wv-cgh3",
            severity: "Medium",
            summary:
              "Half-sent requests could hold a machine's connections open without end. They are now closed after 130 seconds.",
          },
          {
            id: "GHSA-35v3-vhfv-v62r",
            severity: "Low",
            summary:
              "A link to the sign-in page could send people on to another site.",
          },
        ]}
      />
      <H2 id="bug-fixes">Bug fixes</H2>
      <List>
        <li>
          <strong>Paused machines:</strong> a durable object on a paused machine
          moves to another one when it's next needed, instead of answering 503.
          Its WebSockets close and can reconnect there.
        </li>
        <li>
          <strong>Alarms and cron jobs:</strong> retries no longer pile up while
          a machine can't be reached, and a failed alarm waits its full time
          before the next try.
        </li>
        <li>
          <strong>Secrets:</strong> a rollback or deploy at the same moment as{" "}
          <C>dod env set</C> no longer puts the older secrets back, and two
          changes at once both take effect.
        </li>
      </List>
      <Note title="Update now">
        Update every server and machine. There is nothing to change before you
        do, and <C>dod</C> on developers' machines can stay as it is.
      </Note>
    </>
  )
}
