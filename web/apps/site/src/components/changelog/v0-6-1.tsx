import { Advisories, AdvisoriesLink } from "@/components/changelog/advisories"
import { H2, Note, P } from "@/components/docs/prose"

export function Release061() {
  return (
    <>
      <H2 id="security">Security fixes</H2>
      <P>
        A security release with 5 fixes, 2 of them critical: an app could get out of its sandbox
        or reach other apps' data. Details are on the{" "}
        <AdvisoriesLink>security advisories</AdvisoriesLink> page.
      </P>
      <Advisories
        items={[
          {
            id: "GHSA-9jr5-xq2m-xjrc",
            severity: "Critical",
            summary:
              "An app's settings reached the sandbox program, so its code could run outside the sandbox.",
          },
          {
            id: "GHSA-6qfc-535c-gwj5",
            severity: "Critical",
            summary: "An app could replace its socket with a link and reach other apps' storage.",
          },
          {
            id: "GHSA-x7f5-qjj2-w94w",
            severity: "High",
            summary: "A cron job that returned deeply nested JSON crashed the whole machine.",
          },
          {
            id: "GHSA-rcgq-cq5j-wv97",
            severity: "High",
            summary:
              "An app could make the machine send its internal token to an address of the app's choice.",
          },
          {
            id: "GHSA-jmqq-63r6-4wmc",
            severity: "High",
            summary: "The machine followed redirects from durable objects, past the apps firewall.",
          },
        ]}
      />
      <Note title="Update now">
        If your server runs apps from people you don't fully trust, update to this release or later
        right away.
      </Note>
    </>
  )
}
