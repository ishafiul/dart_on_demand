import { Advisories, AdvisoriesLink } from "@/components/changelog/advisories"
import { C, H2, List, P } from "@/components/docs/prose"

export function Release062() {
  return (
    <>
      <H2 id="new">What's new</H2>
      <List>
        <li>
          <strong>Team invitations need your yes.</strong> Someone a team owner adds is in the team
          only once they accept, on their Teams page or with <C>dod team accept</C>. Until then
          nothing they deploy can go to it.
        </li>
        <li>
          <strong>Commands say what they affect:</strong> <C>dod</C> shows the team a command acts
          on, and the tokens that would end with it.
        </li>
        <li>
          <strong>Replace a machine's token</strong> from the Fleet page, and see which tokens end
          together.
        </li>
        <li>
          <strong>A new permission, </strong>
          <C>data:read</C>, to see stored data, queue messages and request logs. Seeing apps
          (<C>apps:read</C>) no longer includes them.
        </li>
        <li>Secrets in logged web addresses are hidden.</li>
      </List>

      <H2 id="security">Security fixes</H2>
      <P>
        This release fixes 9 issues. Details are on the{" "}
        <AdvisoriesLink>security advisories</AdvisoriesLink> page.
      </P>
      <Advisories
        items={[
          {
            id: "GHSA-mfcr-fhrq-f73f",
            severity: "High",
            summary: "Header and redirect rules could use up a machine's memory or CPU.",
          },
          {
            id: "GHSA-xqfx-434c-8mj4",
            severity: "Medium",
            summary: "A removed admin's machine tokens and password links kept working.",
          },
          {
            id: "GHSA-447r-gmpv-v25h",
            severity: "Medium",
            summary: "Revoking a token left the tokens it created working.",
          },
          {
            id: "GHSA-65g3-7759-6x3q",
            severity: "Medium",
            summary: "An admin's limited token could become a full session through a password link.",
          },
          {
            id: "GHSA-mrh2-ggwf-m6rv",
            severity: "Medium",
            summary: "A login that asked for no permissions got a token with all of them.",
          },
          {
            id: "GHSA-qwg4-j3r7-m4r7",
            severity: "Medium",
            summary:
              "Adding someone to a team without their consent could capture their deploys and secrets.",
          },
          {
            id: "GHSA-g8fm-2vr4-446h",
            severity: "Medium",
            summary: (
              <>
                The <C>apps:read</C> permission also gave access to stored data and request logs.
              </>
            ),
          },
          {
            id: "GHSA-x57j-4jc2-wc84",
            severity: "Medium",
            summary: (
              <>
                <C>channel_binding=require</C> didn't stop a fake database server.
              </>
            ),
          },
          {
            id: "GHSA-f653-82w8-xx2g",
            severity: "Medium",
            summary: "An app's stored data could use up a machine's memory and disk.",
          },
        ]}
      />
    </>
  )
}
