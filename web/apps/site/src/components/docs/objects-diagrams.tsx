/** Pictures for the "Durable objects" docs page. */
import {
  Diagram,
  DiagramArrow as Arrow,
  DiagramBox as Box,
  DiagramText as Text,
} from "@workspace/ui/components/diagram"

/** A request finds its object, wherever it runs. */
export function ObjectRouteDiagram() {
  return (
    <Diagram
      width={700}
      height={330}
      label="Your app on server B asks for the counter room-1. B finds that server A is room-1's boss and passes the request on. A starts the app if it is asleep and runs the request in the room-1 object, which keeps its data in memory and saves every change to the bucket."
      caption="Green: the one place room-1 runs. Blue: where its data is kept safe."
    >
      <Box x={10} y={10} w={250} h={200} tone="dashed" title="Server B" />
      <Box x={26} y={44} w={218} h={56} title="Your app" lines={["counters.getByName('room-1')", "  .fetch('/inc')"]} />
      <Arrow d="M135,100 L135,132" />
      <Box x={26} y={134} w={218} h={56} lines={["Who runs room-1?", "→ server A"]} />

      <Box x={330} y={10} w={360} h={200} tone="dashed" title="Server A (room-1's boss)" />
      <Box x={346} y={44} w={150} h={56} lines={["starts the app", "if it's asleep"]} />
      <Box x={516} y={44} w={160} h={146} tone="owner" title="room-1" lines={["the object", "n = 41 → 42", "", "its data, in", "memory"]} />
      <Arrow d="M244,162 C290,162 300,72 344,72" tone="owner" />
      <Text x={262} y={112} tone="owner">
        passed on
      </Text>
      <Arrow d="M496,72 L514,72" />

      <Box
        x={10}
        y={250}
        w={680}
        h={70}
        tone="store"
        title="S3 bucket"
        mono
        lines={["kv/cells/<app>/COUNTERS.<id of room-1>/   boss, changes and full copies, like a KV store"]}
      />
      <Arrow d="M596,190 L596,248" tone="store" />
      <Text x={466} y={230} tone="store">
        every change is saved
      </Text>
    </Diagram>
  )
}

/** Why a read-change-write is safe, and when the answer goes out. */
export function TurnDiagram() {
  return (
    <Diagram
      width={700}
      height={210}
      label="Two requests arrive at the same object. The first reads n, adds one and writes it in one go; nothing else can run in between because the data is in memory. The second runs after. Each answer is held until its change is saved."
    >
      <Text x={10} y={20}>
        time →
      </Text>
      <Text x={10} y={64} tone="strong">
        request 1
      </Text>
      <Box x={100} y={44} w={230} h={32} tone="owner" lines={["read n = 41, write n = 42"]} />
      <Box x={340} y={44} w={150} h={32} tone="store" lines={["saving…"]} />
      <Box x={500} y={44} w={190} h={32} lines={["answer: 42"]} />
      <Arrow d="M330,60 L338,60" />
      <Arrow d="M490,60 L498,60" />

      <Text x={10} y={124} tone="strong">
        request 2
      </Text>
      <Box x={100} y={104} w={110} h={32} lines={["waits a turn"]} />
      <Box x={340} y={104} w={230} h={32} tone="owner" lines={["read n = 42, write n = 43"]} />
      <Arrow d="M210,120 L338,120" tone="faint" />
      <Text x={10} y={170}>
        One piece of code runs at a time, and the data is in memory, so a read and its write can't be
        split by
      </Text>
      <Text x={10} y={188}>
        another request. The answer waits until the change is saved, so nobody sees a value that
        could still be lost.
      </Text>
    </Diagram>
  )
}
