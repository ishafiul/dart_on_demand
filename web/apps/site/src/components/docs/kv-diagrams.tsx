/** Pictures for the "How KV storage works" docs page. */
import {
  Diagram,
  DiagramArrow as Arrow,
  DiagramBox as Box,
  DiagramDot as Dot,
  DiagramStep as Step,
  DiagramText as Text,
} from "@workspace/ui/components/diagram"

/** Two servers and one bucket. Each store has one boss. */
export function OverviewDiagram() {
  return (
    <Diagram
      width={700}
      height={420}
      label="Two servers share one S3 bucket. Server A is the boss of the NOTES store, and server B passes NOTES requests to A."
      caption="Green: the boss of a store. Blue: the S3 bucket, the one place every server trusts."
    >
      <Box x={10} y={10} w={320} h={230} tone="dashed" title="Server A" />
      <Box x={26} y={44} w={150} h={46} title="Your app" lines={["notes.put('a', 'hi')"]} />
      <Arrow d="M100,90 L100,116" />
      <Box x={26} y={118} w={288} h={40} lines={["Who is the boss of NOTES?  →  me"]} />
      <Arrow d="M100,158 L100,182" tone="owner" />
      <Box
        x={26}
        y={184}
        w={288}
        h={48}
        tone="owner"
        title="NOTES  (a file on this disk)"
        lines={["fast reads come from here"]}
      />

      <Box x={370} y={10} w={320} h={230} tone="dashed" title="Server B" />
      <Box x={386} y={44} w={150} h={46} title="Your app" lines={["notes.get('a')"]} />
      <Arrow d="M460,90 L460,116" />
      <Box x={386} y={118} w={288} h={40} lines={["Who is the boss of NOTES?  →  A"]} />
      <Box x={386} y={184} w={288} h={44} tone="owner" title="CACHE  (B is its boss)" />
      <Arrow d="M386,138 L318,138" tone="owner" />
      <Text x={326} y={112} tone="owner">
        ask A
      </Text>

      <Box
        x={10}
        y={286}
        w={680}
        h={126}
        tone="store"
        title="S3 bucket"
        mono
        lines={[
          'servers/A.json        "A is alive until 12:00:10"',
          'NOTES/boss.json       "the boss is A"',
          "NOTES/changes/...     every change, in order",
          "NOTES/copies/...      a full copy, made now and then",
        ]}
      />
      <Arrow d="M170,232 L170,284" tone="store" />
      <Text x={178} y={262}>
        A saves every change here
      </Text>
      <Arrow d="M682,284 L682,138 L676,138" tone="store" />
      <Text x={540} y={262}>
        B reads who the boss is
      </Text>
    </Diagram>
  )
}

/** One write, step by step. */
export function WriteDiagram() {
  return (
    <Diagram
      width={700}
      height={230}
      label="A write is saved on the server's disk, uploaded to the bucket, and only then does the app hear it is saved."
    >
      <Box x={10} y={24} w={120} h={50} title="Your app" lines={["put('a', 'hi')"]} />
      <Box x={180} y={110} w={170} h={66} tone="owner" title="Server's disk" lines={["a = hi", "to upload: change #42"]} />
      <Box x={410} y={110} w={130} h={66} title="Uploader" lines={["changes 42–45", "as one file"]} />
      <Box x={580} y={110} w={110} h={66} tone="store" title="S3 bucket" lines={["changes/42-45"]} />
      <Arrow d="M130,58 C170,70 210,80 240,108" />
      <Arrow d="M350,143 L408,143" />
      <Arrow d="M540,143 L578,143" tone="store" />
      <Arrow d="M635,110 C635,30 420,18 132,40" tone="owner" />
      <Text x={380} y={56} tone="owner">
        "saved" (only now)
      </Text>
      <Step x={150} y={92} n={1} />
      <Step x={378} y={126} n={2} />
      <Step x={559} y={126} n={3} />
      <Step x={338} y={28} n={4} />
      <Text x={10} y={214}>
        While one upload is on its way, new changes wait and go together in the next one, so many
        writes at once are still fast.
      </Text>
    </Diagram>
  )
}

/** Two servers try to become the boss at the same time. */
export function ClaimDiagram() {
  return (
    <Diagram
      width={700}
      height={210}
      label="Two servers write boss.json at the same moment, each only if it is still version 7. S3 accepts one and refuses the other."
    >
      <Box x={10} y={20} w={200} h={54} title="Server A" lines={["write boss.json = A", "only if it's still version 7"]} />
      <Box x={10} y={120} w={200} h={54} title="Server B" lines={["write boss.json = B", "only if it's still version 7"]} />
      <Box x={330} y={60} w={160} h={70} tone="store" title="S3 bucket" lines={["boss.json", "version 7 → 8"]} />
      <Arrow d="M210,47 L328,80" tone="owner" />
      <Arrow d="M210,147 L328,110" tone="bad" dashed />
      <Box x={530} y={20} w={160} h={54} tone="owner" title="A: accepted" lines={["A is the boss now"]} />
      <Box x={530} y={120} w={160} h={54} tone="bad" title="B: refused" lines={["reads again: boss is A"]} />
      <Arrow d="M490,80 L528,55" tone="owner" />
      <Arrow d="M490,110 L528,140" tone="bad" dashed />
      <Text x={10} y={202}>
        The bucket does the deciding, so the servers never have to talk to each other to agree.
      </Text>
    </Diagram>
  )
}

/** A server dies, and another takes over once its lease runs out. */
export function TakeoverDiagram() {
  return (
    <Diagram
      width={700}
      height={230}
      label="Server A says it is alive every 2 seconds, then crashes. It would stop itself after 7 seconds without renewing. After 10 seconds its lease runs out and server B takes over."
    >
      <Text x={10} y={20}>
        time →
      </Text>
      <Text x={10} y={56} tone="strong">
        Server A
      </Text>
      <Arrow d="M80,52 L690,52" tone="faint" />
      <Dot x={100} y={52} />
      <Dot x={150} y={52} />
      <Text x={78} y={74}>
        "alive"
      </Text>
      <Text x={130} y={74}>
        "alive"
      </Text>
      <Arrow d="M200,30 L200,190" tone="bad" dashed head={false} />
      <Text x={206} y={40} tone="bad">
        crash
      </Text>
      <Box x={380} y={36} w={130} h={32} tone="bad" lines={["7 s: stops itself"]} />
      <Arrow d="M150,96 L570,96" tone="store" dashed head={false} />
      <Text x={230} y={112} tone="store">
        the bucket says "A is alive" until 10 s after its last "alive"
      </Text>
      <Arrow d="M570,24 L570,200" tone="faint" dashed head={false} />

      <Text x={10} y={160} tone="strong">
        Server B
      </Text>
      <Arrow d="M80,156 L578,156" tone="faint" />
      <Box x={230} y={140} w={320} h={32} lines={['asks for NOTES → "try again in a few seconds"']} />
      <Box x={580} y={128} w={110} h={64} tone="owner" lines={["rebuilds NOTES", "from the bucket,", "becomes boss ✓"]} />
      <Text x={10} y={222}>
        A stops itself before B is allowed to start, so there is never a moment with two bosses.
      </Text>
    </Diagram>
  )
}

/** Turn numbers make late uploads from an old boss harmless. */
export function TurnsDiagram() {
  return (
    <Diagram
      width={700}
      height={210}
      label="boss.json says turn 1 wrote changes 1 to 5 and turn 2 writes from change 6. A late file from turn 1 with changes 6 to 8 is ignored."
    >
      <Text x={10} y={20} tone="code">
        boss.json: turn 1 (server A) wrote changes 1–5 · turn 2 (server B) writes from 6
      </Text>
      <Arrow d="M40,74 L690,74" tone="faint" />
      {[1, 2, 3, 4, 5, 6, 7, 8].map((n, i) => (
        <Text key={n} x={46 + i * 80} y={94}>
          {n}
        </Text>
      ))}
      <Box x={40} y={40} w={360} h={26} tone="owner" lines={["turn 1: changes 1–5"]} />
      <Box x={430} y={40} w={260} h={26} tone="store" lines={["turn 2: changes 6 and on"]} />
      <Box x={40} y={110} w={360} h={28} tone="owner" mono lines={["changes 1–5, turn 1   ✓ used"]} />
      <Box x={430} y={110} w={180} h={28} tone="store" mono lines={["changes 6–7, turn 2 ✓"]} />
      <Box x={430} y={146} w={260} h={28} tone="bad" mono lines={["changes 6–8, turn 1   ✗ ignored"]} />
      <Text x={10} y={200}>
        Server A uploaded the late file after B took over. It is from the wrong turn, so every server
        skips it.
      </Text>
    </Diagram>
  )
}
