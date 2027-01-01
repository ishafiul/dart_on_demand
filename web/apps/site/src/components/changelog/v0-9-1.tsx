import { H2, List, Note } from "@/components/docs/prose"

export function Release091() {
  return (
    <>
      <H2 id="bug-fixes">Bug fixes</H2>
      <List>
        <li>
          <strong>An update ends by itself.</strong> The Fleet page kept saying
          "Updating every machine", with a <strong>Stop updating</strong>{" "}
          button, after every machine had updated. Now it ends a few seconds
          after the last one is done.
        </li>
        <li>
          <strong>Offline machines:</strong> the page names the ones an update
          still waits for, instead of saying "Updating".
        </li>
        <li>
          <strong>Reload after an update:</strong> the console offers it, since
          the open page is still the old version. You see this from the next
          update on.
        </li>
      </List>
      <Note title="Updating from 0.9.0">
        If the Fleet page still says "Updating every machine to v0.9.0", press{" "}
        <strong>Stop updating</strong> first. Then press{" "}
        <strong>Check now</strong> and update to 0.9.1.
      </Note>
    </>
  )
}
