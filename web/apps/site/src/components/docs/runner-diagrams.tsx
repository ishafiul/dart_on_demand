/** Pictures for the "How the runner works" docs page. */
import {
  Diagram,
  DiagramArrow as Arrow,
  DiagramBox as Box,
  DiagramDot as Dot,
  DiagramStep as Step,
  DiagramText as Text,
} from "@workspace/ui/components/diagram"

/** Visitors, the runner and its apps, the bucket, and deploys. */
export function RunnerOverviewDiagram() {
  return (
    <Diagram
      width={700}
      height={400}
      label="Visitors send requests to the runner. Its front door picks the app from the address, and the manager starts the app if it is asleep. Builds come from an S3 bucket. dod deploy goes through the deploy service into the bucket."
      caption="Green: an app that is running right now. Blue: the S3 bucket where your builds are kept."
    >
      <Box x={10} y={40} w={130} h={56} title="Visitors" lines={["shop.example.com/cart"]} />

      <Box x={170} y={10} w={360} h={290} tone="dashed" title="Runner (one server)" />
      <Box x={186} y={40} w={328} h={46} title="Front door" lines={["which app? \"shop\", from the address"]} />
      <Box x={186} y={104} w={328} h={46} title="Manager" lines={["starts, watches and stops the apps"]} />
      <Box x={186} y={196} w={100} h={84} tone="owner" title="shop" lines={["running", "41 MB"]} />
      <Box x={300} y={196} w={100} h={84} title="blog" lines={["asleep", "0 MB"]} />
      <Box x={414} y={196} w={100} h={84} title="api" lines={["asleep", "0 MB"]} />

      <Arrow d="M140,66 L184,64" />
      <Arrow d="M186,72 C174,72 176,96 176,150 C176,220 176,238 184,238" tone="owner" />
      <Text x={82} y={180} tone="owner">
        private socket
      </Text>
      <Arrow d="M350,150 L350,176" />
      <Text x={358} y={170}>
        wakes apps up
      </Text>

      <Box x={560} y={40} w={130} h={110} tone="store" title="S3 bucket" lines={["builds", "versions", "which one is live"]} />
      <Arrow d="M558,120 L516,124" tone="store" />
      <Text x={545} y={170} tone="store">
        downloads the build
      </Text>

      <Box x={10} y={330} w={170} h={56} title="You" lines={["dod deploy"]} />
      <Box x={250} y={330} w={200} h={56} title="Deploy service" lines={["checks who you are"]} />
      <Arrow d="M180,358 L248,358" />
      <Arrow d="M450,350 C560,340 620,250 625,152" tone="store" />
      <Text x={575} y={300} tone="store">
        uploads
      </Text>
      <Arrow d="M350,328 L350,302" dashed />
      <Text x={358} y={320}>
        "shop has a new version"
      </Text>
    </Diagram>
  )
}

/** One app over time: asleep, a fast start, awake, asleep again. */
export function LifeDiagram() {
  return (
    <Diagram
      width={700}
      height={136}
      caption="Starting is this fast because your app is compiled ahead of time to machine code. There's nothing to warm up, so apps can sleep without making visitors wait."
      label="An app is asleep and uses no memory. The first request starts it in about 30 milliseconds. While requests come it stays awake and each takes a few milliseconds. After 20 quiet seconds it stops."
    >
      <Text x={10} y={20}>
        time →
      </Text>
      <Text x={88} y={44} tone="strong">
        first request
      </Text>
      <Arrow d="M130,50 L130,74" />
      {[230, 280, 330, 380, 430].map((x) => (
        <Arrow key={x} d={`M${x},50 L${x},74`} />
      ))}
      <Text x={260} y={44} tone="strong">
        more requests
      </Text>

      <Box x={10} y={76} w={110} h={46} lines={["asleep", "0 MB"]} />
      <Box x={122} y={76} w={76} h={46} tone="store" lines={["starting", "~30 ms"]} />
      <Box x={200} y={76} w={260} h={46} tone="owner" lines={["awake", "each request takes a few ms"]} />
      <Box x={462} y={76} w={120} h={46} tone="dashed" lines={["quiet", "20 s"]} />
      <Box x={584} y={76} w={106} h={46} lines={["asleep", "0 MB again"]} />

    </Diagram>
  )
}

/** The counter at the door: an app only stops with nobody inside. */
export function DoorDiagram() {
  return (
    <Diagram
      width={700}
      height={200}
      label="Each app has a counter of requests inside it. A request adds one when it enters and removes one when it leaves. The manager may stop the app only when the counter is zero."
    >
      <Box x={10} y={30} w={140} h={46} title="Request comes in" lines={["counter + 1"]} />
      <Box x={10} y={110} w={140} h={46} title="Request done" lines={["counter − 1"]} />
      <Arrow d="M150,53 L238,80" />
      <Arrow d="M240,112 L152,133" />
      <Box x={240} y={60} w={180} h={66} tone="owner" title="shop's door" lines={["requests inside: 2", "open"]} />

      <Box x={490} y={20} w={200} h={56} tone="bad" title="Inside: 2" lines={["not now, keep running"]} />
      <Box x={490} y={110} w={200} h={56} tone="owner" title="Inside: 0, quiet 20 s" lines={["close the door, stop the app"]} />
      <Arrow d="M420,80 L488,50" tone="bad" dashed />
      <Arrow d="M420,106 L488,136" tone="owner" />
      <Text x={10} y={190}>
        Checking and closing is one step, so a request can never slip in while the app is being
        stopped.
      </Text>
    </Diagram>
  )
}

/** A new version takes over without failing any request. */
export function DeployDiagram() {
  return (
    <Diagram
      width={700}
      height={230}
      label="dod deploy uploads the build and switches the live version in the bucket. The runner notices, lets version 1 finish the requests it already has, and starts version 2 for the next ones."
    >
      <Box x={10} y={20} w={150} h={56} title="dod deploy" lines={["uploads build v2"]} />
      <Box x={200} y={20} w={200} h={56} tone="store" title="S3 bucket" lines={["live version: v1 → v2"]} />
      <Box x={440} y={20} w={250} h={56} title="Runner notices" lines={["shop should now run v2"]} />
      <Arrow d="M160,48 L198,48" />
      <Arrow d="M400,48 L438,48" tone="store" />
      <Step x={180} y={30} n={1} />
      <Step x={420} y={30} n={2} />

      <Text x={10} y={122} tone="strong">
        shop
      </Text>
      <Box x={60} y={100} w={330} h={40} tone="owner" lines={["v1 answers requests"]} />
      <Box x={392} y={100} w={110} h={40} tone="dashed" lines={["v1 finishes", "what it started"]} />
      <Box x={504} y={100} w={186} h={40} tone="owner" lines={["v2 answers new requests"]} />
      <Step x={447} y={92} n={3} />
      <Step x={597} y={92} n={4} />
      <Arrow d="M447,78 L447,98" dashed head={false} />
      {[110, 170, 230, 290, 350].map((x) => (
        <Dot key={x} x={x} y={156} />
      ))}
      {[540, 590, 640].map((x) => (
        <Dot key={x} x={x} y={156} />
      ))}
      <Text x={60} y={180}>
        requests
      </Text>
      <Text x={10} y={214}>
        Requests that arrive during step 3 wait a moment, then go to v2. None of them fail.
      </Text>
    </Diagram>
  )
}

/** What an app may and may not touch. */
export function FenceDiagram() {
  return (
    <Diagram
      width={700}
      height={230}
      label="Each app runs inside a fence. Inside: its own folder, its own socket, its own settings and secrets. Outside and blocked: other apps' files, the server's files, starting other programs, and memory over its limit."
    >
      <Box x={10} y={10} w={330} h={210} tone="dashed" title="shop's fence" />
      <Box x={26} y={44} w={140} h={66} tone="owner" title="shop" lines={["your code"]} />
      <Box x={180} y={44} w={146} h={66} title="Own folder" lines={["home and temp files,", "deleted when it stops"]} />
      <Box x={26} y={126} w={140} h={78} title="Own socket" lines={["only the runner", "talks to it"]} />
      <Box x={180} y={126} w={146} h={78} title="Own settings" lines={["its env and secrets,", "nothing of the", "runner's"]} />

      <Box x={420} y={10} w={270} h={40} tone="bad" lines={["✗  other apps' files and sockets"]} />
      <Box x={420} y={62} w={270} h={40} tone="bad" lines={["✗  the server's own files"]} />
      <Box x={420} y={114} w={270} h={40} tone="bad" lines={["✗  starting other programs (unless allowed)"]} />
      <Box x={420} y={166} w={270} h={40} tone="bad" lines={["✗  more memory than its limit"]} />
      {[30, 82, 134, 186].map((y) => (
        <Arrow key={y} d={`M340,${y > 100 ? 160 : 70} L418,${y}`} tone="bad" dashed />
      ))}
    </Diagram>
  )
}
