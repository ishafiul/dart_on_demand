import { C, Code, H2, List, Note, P } from "@/components/docs/prose"

export function Release090() {
  return (
    <>
      <H2 id="requests-shared-between-machines">
        Requests shared between machines
      </H2>
      <P>
        Visitors still reach your main server, and it picks the best machine for
        each request. Turn on <strong>Share requests between machines</strong>{" "}
        on the console's <strong>Fleet</strong> page. HTTPS and your domains
        stay as they are.
      </P>
      <List>
        <li>
          <strong>An app that is running</strong> gets its requests where it
          runs. One that isn't is started by the least busy machine.
        </li>
        <li>
          <strong>A machine that is full, paused, updating or down</strong> gets
          no new requests: the others do. A request your app may have seen is
          never sent twice.
        </li>
        <li>
          <strong>WebSockets</strong> stay on the machine they were opened on.
        </li>
        <li>
          <strong>With one machine</strong> nothing changes, and there is
          nothing to set up.
        </li>
      </List>
      <H2 id="one-busy-app-on-several-machines">
        One busy app on several machines
      </H2>
      <P>
        An app runs on one machine at a time. When that one is full, the app can
        get more, if you allow it in <C>app.toml</C>:
      </P>
      <Code>{`
max_nodes = 3   # machines it may run on at once (default 1)
`}</Code>
      <P>
        Use it only for apps that keep nothing in memory, since machines share
        none. Keep shared data in KV or durable objects.{" "}
        <a
          href="https://github.com/ishafiul/dart_on_demand/blob/main/docs/isolation.md#more-machines-for-one-app"
          className="underline underline-offset-4"
        >
          The guide
        </a>{" "}
        says what each limit counts.
      </P>
      <H2 id="machines-that-connect-by-themselves">
        Machines that connect by themselves
      </H2>
      <List>
        <li>
          <strong>KV, queues and durable objects</strong> work from every
          machine, also when another one owns the data. Until now that needed
          settings made by hand.
        </li>
        <li>
          <strong>Encrypted, with a key for each machine</strong>, so they can
          be at different providers. A removed machine is cut off at once.
        </li>
        <li>
          <strong>The Fleet page</strong> shows whether your machines reach each
          other, and what to do if not.
        </li>
        <li>
          <strong>Updates</strong> go through the machines that joined one at a
          time, the main server last. This starts with the update after this
          one.
        </li>
      </List>
      <H2 id="good-to-know">Good to know</H2>
      <List>
        <li>
          All traffic still comes in through the main server. When that one is
          down, apps can't be reached through it.
        </li>
        <li>
          It was tested with three machines simulated on one computer, not yet
          across several providers. Try it with an app that isn't critical
          first.
        </li>
      </List>
      <Note title="Before you update">
        With one machine there is nothing to do. With several, allow TCP port
        8091 in your cloud provider's firewall on every machine. Update{" "}
        <C>dod</C> too before you use <C>max_nodes</C>.
      </Note>
    </>
  )
}
