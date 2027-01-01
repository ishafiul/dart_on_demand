import { C, H2, List } from "@/components/docs/prose"

export function Release081() {
  return (
    <>
      <H2 id="bug-fixes">Bug fixes</H2>
      <List>
        <li>
          <strong>Requests and cold starts</strong> no longer begin at 0 when a
          server updates or restarts. They count all machines together, also
          ones that are offline or were removed.
        </li>
        <li>
          <strong>Last request</strong> shows the real last request after a
          restart, not the time since the server started.
        </li>
        <li>
          <strong>Analytics and logs:</strong> a machine sends what it has left
          before it stops, so the last minute isn't missing any more.
        </li>
      </List>
      <H2 id="good-to-know">Good to know</H2>
      <List>
        <li>
          After this update, the counts begin with the requests of the last 7
          days. Older ones weren't kept.
        </li>
        <li>
          In the API, <C>requests</C>, <C>starts</C>, <C>crashes</C> and{" "}
          <C>early_stops</C> of an app are now totals. The ones under{" "}
          <C>nodes</C>, and the metrics at <C>/metrics</C>, still count since
          the machine started.
        </li>
      </List>
    </>
  )
}
