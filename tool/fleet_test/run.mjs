// Three nodes, the deploy service and an S3 bucket on this machine, to test
// what several machines do together. Needs Docker, Node, a Dart SDK of 3.14 or
// newer, and the release programs:
//
//   cargo build --release -p api -p runtime -p dod
//   node tool/fleet_test/run.mjs
//
// It takes about two minutes: cron jobs run once a minute. It uses its own
// bucket server, ports and folder, and removes them at the end (KEEP=1 keeps
// the folder, with the logs).
import { spawn, execFileSync } from "node:child_process"
import { randomBytes } from "node:crypto"
import { createWriteStream, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs"
import http from "node:http"
import { tmpdir } from "node:os"
import { dirname, join, resolve } from "node:path"
import { fileURLToPath } from "node:url"

const here = dirname(fileURLToPath(import.meta.url))
const root = resolve(here, "../..")
const bin = (name) => join(root, "target/release", name)
const dir = mkdtempSync(join(tmpdir(), "dod-fleet-"))
const sdk = process.env.DART_SDK ?? join(root, ".cache/dart-sdk")
const s3 = { id: "fleet", secret: randomBytes(16).toString("hex"), port: 19900 }
const container = `dod-fleet-test-${process.pid}`
const apiPort = 18100
const api = `http://127.0.0.1:${apiPort}`

const sleep = (ms) => new Promise((done) => setTimeout(done, ms))
const started = Date.now()
const say = (text) => console.log(`${((Date.now() - started) / 1000).toFixed(1).padStart(6)}s  ${text}`)

const shared = {
  PATH: process.env.PATH,
  HOME: process.env.HOME,
  TMPDIR: process.env.TMPDIR,
  RUNTIME_BUCKET: "s3://fleet-test",
  S3_ENDPOINT: `http://127.0.0.1:${s3.port}`,
  AWS_REGION: "us-east-1",
  AWS_ACCESS_KEY_ID: s3.id,
  AWS_SECRET_ACCESS_KEY: s3.secret,
}
const running = new Map()

function start(name, program, args, env) {
  // In the folder, so no .env of yours is read.
  const p = spawn(program, args, { cwd: dir, env: { ...shared, ...env }, stdio: ["ignore", "pipe", "pipe"] })
  const out = createWriteStream(join(dir, `${name}.log`), { flags: "a" })
  p.stdout.pipe(out)
  p.stderr.pipe(out)
  p.gone = new Promise((done) => p.on("exit", done))
  running.set(name, p)
  return p
}

async function stop(name, signal = "SIGTERM") {
  const p = running.get(name)
  running.delete(name)
  p?.kill(signal)
  await p?.gone
}

/** An HTTP request with any host. */
function ask(port, method, path, { host = "127.0.0.1", headers = {}, body } = {}) {
  return new Promise((done, failed) => {
    const r = http.request({ host: "127.0.0.1", port, method, path, agent: false, headers: { host, ...headers } }, (resp) => {
      let text = ""
      resp.on("data", (d) => (text += d))
      resp.on("end", () => done({ status: resp.statusCode, headers: resp.headers, text }))
      resp.on("error", failed)
    })
    r.setTimeout(30_000, () => r.destroy(new Error("no answer in 30 s")))
    r.on("error", failed)
    r.end(body)
  })
}

async function until(what, seconds, check) {
  const from = Date.now()
  let last
  while (Date.now() - from < seconds * 1000) {
    try {
      last = await check()
      if (last) return (Date.now() - from) / 1000
    } catch (e) {
      last = e.message
    }
    await sleep(100)
  }
  throw new Error(`not within ${seconds} s: ${what} (last: ${JSON.stringify(last)})`)
}

function same(got, want, what) {
  if (JSON.stringify(got) !== JSON.stringify(want))
    throw new Error(`${what}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`)
}

/** A WebSocket, by hand: Node's own can't choose the Host header. */
function socket(port, host, path) {
  return new Promise((done, failed) => {
    const r = http.request({
      host: "127.0.0.1",
      port,
      path,
      headers: {
        host,
        connection: "Upgrade",
        upgrade: "websocket",
        "sec-websocket-version": "13",
        "sec-websocket-key": randomBytes(16).toString("base64"),
      },
    })
    r.on("error", failed)
    r.on("response", (resp) => failed(new Error(`no WebSocket: ${resp.statusCode}`)))
    r.on("upgrade", (_, s, head) => {
      const got = []
      const ws = { got, open: true, close: () => s.destroy() }
      let rest = head
      const read = (d) => {
        rest = Buffer.concat([rest, d])
        while (rest.length >= 2 && rest.length >= 2 + (rest[1] & 127)) {
          const end = 2 + (rest[1] & 127)
          if ((rest[0] & 15) === 1) got.push(rest.subarray(2, end).toString())
          if ((rest[0] & 15) === 8) ws.open = false
          rest = rest.subarray(end)
        }
      }
      read(Buffer.alloc(0))
      s.on("data", read)
      s.on("close", () => (ws.open = false))
      s.on("error", () => (ws.open = false))
      ws.send = (text) => {
        const [data, mask] = [Buffer.from(text), randomBytes(4)]
        s.write(Buffer.concat([Buffer.from([0x81, 0x80 | data.length]), mask, data.map((b, i) => b ^ mask[i % 4])]))
      }
      done(ws)
    })
    r.end()
  })
}

// --- the fleet ---------------------------------------------------------------

const node = (i) => ({ name: `node-${i}`, port: 18080 + i, peer: 18090 + i })
const nodes = [node(1), node(2), node(3)]
const [main, second, third] = nodes
let admin

const call = async (method, path, body) => {
  const headers = { authorization: `Bearer ${admin}`, "content-type": "application/json" }
  const r = await ask(apiPort, method, path, { headers, body: body && JSON.stringify(body) })
  if (r.status >= 300) throw new Error(`${method} ${path}: ${r.status} ${r.text}`)
  return r.text && JSON.parse(r.text)
}

mkdirSync(join(dir, "tmp"))
const startApi = () =>
  start("api", bin("api"), ["serve"], {
    API_ADDR: `127.0.0.1:${apiPort}`,
    API_PUBLIC_URL: api,
    API_APP_URL: `http://{app}.localhost:${main.port}`,
    API_PUBLIC_IP: "127.0.0.1",
    API_UPDATE_CHECK: "off",
    API_SECRET_KEY_FILE: join(dir, "secret.key"),
    API_TMP: join(dir, "tmp"),
    DATABASE_URL: `sqlite://${join(dir, "api.db")}?mode=rwc`,
  })

const startNode = (n) => {
  // A short path: it holds the apps' sockets. On a server, systemd makes it.
  const sockets = join("/tmp", `${container}-${n.name}`)
  mkdirSync(sockets, { recursive: true })
  return start(n.name, bin("runtime"), [], {
    RUNTIME_PORT: `${n.port}`,
    RUNTIME_PEER_PORT: `${n.peer}`,
    RUNTIME_PUBLIC_URL: `http://{app}.localhost:${main.port}`,
    RUNTIME_API: api,
    RUNTIME_NODE_TOKEN: n.token,
    RUNTIME_DATA: join(dir, n.name),
    RUNTIME_CACHE: join(dir, `${n.name}-cache`),
    RUNTIME_DIRECTORY: sockets,
    RUNTIME_AOT_BIN: join(sdk, "bin/dartaotruntime"),
    RUNTIME_IDLE_TIMEOUT: "20",
    DART_SDK: sdk,
  })
}

const fleet = async () => Object.fromEntries((await call("GET", "/v1/nodes")).map((n) => [n.name, n]))
const connected = (wanted) =>
  until(`${wanted.map((n) => n.name)} reach each other`, 20, async () => {
    const all = await fleet()
    return wanted.every((n) => {
      const peers = all[n.name].live?.link?.peers ?? []
      return wanted.every((o) => o === n || peers.some((p) => p.name === o.name && p.ok))
    })
  })

async function main_() {
  say(`logs in ${dir}`)
  execFileSync("docker", ["run", "-d", "--rm", "--name", container, "-p", `127.0.0.1:${s3.port}:9000`,
    "-e", `RUSTFS_ACCESS_KEY=${s3.id}`, "-e", `RUSTFS_SECRET_KEY=${s3.secret}`, "-e", "RUSTFS_ADDRESS=:9000",
    "rustfs/rustfs:1.0.5", "/data"], { stdio: "ignore" })
  await until("the bucket server answers", 30, () => ask(s3.port, "GET", "/"))
  startApi()
  await until("the deploy service answers", 30, async () => (await ask(apiPort, "GET", "/health")).status === 200)

  const code = readFileSync(join(dir, "setup-code"), "utf8").trim()
  const first = { code, email: "admin@example.com", password: randomBytes(12).toString("hex") }
  const json = { "content-type": "application/json", "x-dod-console": "1" }
  const setup = await ask(apiPort, "POST", "/v1/setup", { headers: json, body: JSON.stringify(first) })
  const cookie = setup.headers["set-cookie"][0].split(";")[0]
  const made = await ask(apiPort, "POST", "/v1/tokens", { headers: { ...json, cookie }, body: '{"name":"test"}' })
  if (made.status >= 300) throw new Error(`POST /v1/tokens: ${made.status} ${made.text}`)
  admin = JSON.parse(made.text).token
  for (const n of nodes) n.token = (await call("POST", "/v1/nodes", { name: n.name })).token
  execFileSync(bin("api"), ["node", "main"], { cwd: dir, stdio: "ignore", env: { ...shared, RUNTIME_NODE_TOKEN: main.token,
    API_SECRET_KEY_FILE: join(dir, "secret.key"), DATABASE_URL: `sqlite://${join(dir, "api.db")}?mode=rwc` } })

  startNode(main)
  await until("the first node reports", 20, async () => (await fleet())[main.name].live?.online)
  await until("one node opens no port", 1, () => ask(main.peer, "GET", "/").then(() => false, (e) => e.code === "ECONNREFUSED"))
  say("ok  one node on its own opens no port")
  startNode(second)
  startNode(third)
  await connected(nodes)
  say("ok  three nodes reach each other, with nothing set up")

  execFileSync(bin("dod"), ["deploy", join(here, "app"), "--name", "fleet"], { stdio: ["ignore", "ignore", "inherit"],
    env: { ...process.env, DOD_API: api, DOD_TOKEN: admin, DART_SDK: sdk, XDG_CONFIG_HOME: dir } })
  const host = `${(await call("GET", "/v1/apps"))[0].name}.localhost`
  const app = (n, method, path, body) => ask(n.port, method, path, { host, body })
  const ok = async (n, method, path, body) => {
    const r = await app(n, method, path, body)
    if (r.status !== 200) throw new Error(`${n.name} ${method} ${path}: ${r.status} ${r.text}`)
    return r.text
  }
  for (const n of nodes) await until(`${n.name} has the app`, 20, async () => (await app(n, "GET", "/pid")).status === 200)

  await tests({ app, ok, host })
  say("everything passed")
}

// --- the tests ---------------------------------------------------------------

async function tests({ app, ok, host }) {
  const keys = async (n, prefix) => JSON.parse(await ok(n, "GET", `/notes/${prefix}`))
  const cronFrom = Date.now()

  // KV: one node owns the store, all of them read and write it.
  await ok(second, "PUT", "/note/a", "from the second")
  for (const n of nodes) same(await ok(n, "GET", "/note/a"), "from the second", `${n.name} reads`)
  await ok(third, "PUT", "/note/a", "from the third")
  for (const n of nodes) same(await ok(n, "GET", "/note/a"), "from the third", `${n.name} reads`)
  say("ok  KV: each node reads what another wrote")

  // Durable objects: exact counts, whichever node is asked.
  await Promise.all(Array.from({ length: 60 }, (_, i) => ok(nodes[i % 3], "POST", "/count/hits")))
  const counts = await Promise.all(nodes.map(async (n) => JSON.parse(await ok(n, "GET", "/count/hits"))))
  same(counts.map((c) => c.n), [60, 60, 60], "the count")
  same(new Set(counts.map((c) => c.pid)).size, 1, "processes that run the object")
  say("ok  durable objects: 60 calls over three nodes counted once each, in one process")

  // WebSockets: held by the object's node, from a client on another.
  await ok(main, "GET", "/count/warm")
  const sockets = []
  for (const n of nodes) sockets.push(await socket(n.port, host, "/room/lobby"))
  const talk = async (text) => {
    for (const s of sockets) s.send(text)
    await until(`every socket hears ${text}`, 10, () => sockets.every((s) => s.got.some((m) => m.startsWith(text))))
    return new Set(sockets.map((s) => s.got.at(-1))).size
  }
  same(await talk("one"), 1, "processes that hold the room")
  say("ok  WebSockets: clients of three nodes are in one object")

  // Queues: each message is handled once.
  const sent = Array.from({ length: 30 }, (_, i) => `m${i}`)
  await Promise.all(sent.map((m, i) => ok(nodes[i % 3], "POST", `/job/${m}`)))
  await until("all 30 messages are handled", 20, async () => (await keys(main, "job")).length >= 30)
  await sleep(1000)
  const handled = (await keys(main, "job")).map((k) => k.split(":")[1]).sort()
  same(handled, [...sent].sort(), "messages handled")
  say("ok  queues: 30 messages from three nodes, each handled once")

  // The deploy service is down: the nodes still know each other.
  await stop("api")
  await ok(second, "PUT", "/note/b", "without the service")
  for (const n of nodes) same(await ok(n, "GET", "/note/b"), "without the service", `${n.name} reads`)
  startApi()
  await until("the deploy service is back", 20, async () => (await ask(apiPort, "GET", "/health")).status === 200)
  await connected(nodes)
  say("ok  nodes work together while the deploy service is down")

  // A removed node: the others have its data at once, and it has none.
  await ok(third, "POST", "/count/third")
  await call("DELETE", `/v1/nodes/${third.name}`)
  const cut = await until("the removed node serves nothing", 15, async () => (await app(third, "GET", "/note/a")).status === 503)
  const took = cut + await until("another node has the removed one's object", 10, async () => {
    const r = await app(second, "POST", "/count/third")
    return r.status === 200 && JSON.parse(r.text).n === 2
  })
  say(`ok  a removed node is cut off, and its data is with the others after ${took.toFixed(1)} s`)

  // Cron, over at least two whole minutes' starts.
  await sleep(Math.max(0, (Math.floor(cronFrom / 60_000) + 2) * 60_000 + 5_000 - Date.now()))
  const ticks = (await keys(main, "tick")).map((k) => k.split(":")[1])
  if (ticks.length < 2) throw new Error(`cron ran ${ticks.length} times`)
  same(ticks.length, new Set(ticks).size, "cron runs, each time once")
  same(sockets.slice(0, 2).map((s) => s.open), [true, true], "the WebSockets of the nodes that stayed")
  say(`ok  cron: ${ticks.length} times, each on one node; WebSockets stayed open`)

  // A node that dies: its data moves once its lease has run out.
  await ok(second, "POST", "/count/second")
  await stop(second.name, "SIGKILL")
  const moved = await until("the object of the dead node runs elsewhere", 30, async () => {
    const r = await app(main, "POST", "/count/second")
    return r.status === 200 && JSON.parse(r.text).n === 2
  })
  say(`ok  a killed node's data is with the others after ${moved.toFixed(1)} s`)
}

let failed = false
try {
  await main_()
} catch (e) {
  failed = true
  say(`FAILED: ${e.message}`)
} finally {
  await Promise.all([...running.keys()].map((n) => stop(n)))
  try {
    execFileSync("docker", ["rm", "-f", container], { stdio: "ignore" })
  } catch {}
  for (const n of nodes) rmSync(join("/tmp", `${container}-${n.name}`), { recursive: true, force: true })
  if (!process.env.KEEP && !failed) rmSync(dir, { recursive: true, force: true })
}
process.exit(failed ? 1 : 0)
