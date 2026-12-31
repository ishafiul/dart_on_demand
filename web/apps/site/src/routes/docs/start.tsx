import { Link, createFileRoute } from "@tanstack/react-router"

import { C, Code, H2, List, Note, P, PageTitle } from "@/components/docs/prose"

export const Route = createFileRoute("/docs/start")({
  head: () => ({ meta: [{ title: "Get started · Docs · Dart on Demand" }] }),
  component: GetStarted,
})

const repo = "https://github.com/ishafiul/dart_on_demand.git"

function GetStarted() {
  return (
    <>
      <PageTitle lead="From nothing to a Dart server on the internet in a few minutes. This is a test version of the platform: expect rough edges, and tell us what breaks.">
        Get started
      </PageTitle>

      <H2 id="access">1. Get an account</H2>
      <P>
        The platform is invite-only for now.{" "}
        <Link to="/request-invite" className="underline underline-offset-4">
          Request an invite
        </Link>
        . When you're let in, you get an email with a link to set your password.
      </P>

      <H2 id="tools">2. Install the tools</H2>
      <List>
        <li>
          <strong>Dart 3.14.1</strong>, the version the platform runs. A build only runs on the
          Dart version it was made with.
        </li>
        <li>
          <strong>The <C>dod</C> CLI</strong>, built with Rust (
          <a href="https://rustup.rs" className="underline underline-offset-4">
            rustup.rs
          </a>
          ):
        </li>
      </List>
      <Code>{`cargo install --git ${repo} dod`}</Code>

      <H2 id="ai">Let an AI assistant do the rest</H2>
      <P>
        Optional. An assistant can sign you in, make an app or convert the one you have, and deploy
        it. Give it the MCP server (<C>dod</C> as tools) and the skill (how to use them). For Claude
        Code:
      </P>
      <Code>{`
claude mcp add --scope user dod -- dod mcp
npx skills add ishafiul/dart_on_demand -g
`}</Code>
      <P>Restart it, then ask, in your project's folder:</P>
      <Code>{`Set up dod for https://deploy.craftiq.studio, then convert this project and deploy it.`}</Code>
      <P>
        Your browser opens for you to sign in; the assistant never sees your password. For Codex,
        Cursor, VS Code and others, and what an assistant may do, see{" "}
        <a
          href="https://github.com/ishafiul/dart_on_demand/blob/main/docs/ai.md"
          className="underline underline-offset-4"
        >
          AI assistants
        </a>
        . To do it by hand, go on here.
      </P>

      <H2 id="login">3. Sign in</H2>
      <Code>{`dod login --api https://deploy.craftiq.studio`}</Code>
      <P>
        It opens your browser: sign in and click <strong>Allow</strong>. Running it on a machine
        without a browser? Open the link on your laptop, and after <strong>Allow</strong> paste
        the address the browser ends on into the terminal.
      </P>

      <H2 id="app">4. Make an app</H2>
      <P>
        An app is a Dart package with a <C>bin/server.dart</C>. Make a folder for it, with this{" "}
        <C>pubspec.yaml</C>. Its <C>name</C> becomes your app's address, so keep it to letters and
        digits:
      </P>
      <Code>{`
name: demo
publish_to: none
environment:
  sdk: ^3.14.0
dependencies:
  runtime_sdk:
    git: { url: ${repo}, path: sdk }
`}</Code>
      <P>
        and <C>bin/server.dart</C>:
      </P>
      <Code>{`
import 'package:runtime_sdk/runtime_sdk.dart';

Future<void> main() => serveApp((req) => Response.ok('hello from Dart on Demand\\n'));
`}</Code>
      <P>
        <C>req</C> has <C>method</C>, <C>uri</C>, <C>headers</C> and <C>await req.text()</C>.
        Answer with <C>Response.ok(...)</C>, <C>Response.json(...)</C>,{" "}
        <C>Response.notFound()</C> or <C>Response(status, body: ...)</C>.
      </P>

      <H2 id="deploy">5. Deploy</H2>
      <Code>{`
cd demo
dod deploy
`}</Code>
      <P>
        It builds your app for the server, uploads it and prints its address:{" "}
        <C>https://demo.craftiq.studio</C>. Your app starts on
        the first request and stops when it's quiet.
      </P>
      <P>
        Deploy again to update it. Made a mistake? <C>dod rollback demo</C> brings back the
        version before.
      </P>

      <H2 id="kv">6. Keep data with KV</H2>
      <P>
        Your app's memory is gone when it stops, so keep data in a key-value store. Add the
        storage package next to <C>runtime_sdk</C>:
      </P>
      <Code>{`
  dod_platform:
    git: { url: ${repo}, path: dod_platform }
`}</Code>
      <P>
        Name a store in <C>app.toml</C>, next to <C>pubspec.yaml</C>:
      </P>
      <Code>{`
[[kv]]
binding = "NOTES"
`}</Code>
      <P>and use it:</P>
      <Code>{`
import 'package:dod_platform/dod_platform.dart';

final notes = Kv('NOTES');

await notes.put('shopping', 'milk, eggs');   // save
await notes.get('shopping');                  // 'milk, eggs', or null
await notes.delete('shopping');               // remove
`}</Code>
      <P>
        Values are up to 1 MB, and each app may write 30,000 times a month.{" "}
        <Link to="/docs/kv" className="underline underline-offset-4">
          More about KV
        </Link>
        .
      </P>

      <H2 id="objects">7. Count exactly with a durable object</H2>
      <P>
        A durable object is a small piece of your app with its own storage, like one counter or
        one chat room. Requests to one object run one at a time, so counting is exact. Add it to{" "}
        <C>app.toml</C>:
      </P>
      <Code>{`
[[durable_objects]]
binding = "COUNTERS"
`}</Code>
      <P>Then a whole app with a counter per name, and the notes from above:</P>
      <Code>{`
import 'package:dod_platform/dod_platform.dart';
import 'package:runtime_sdk/runtime_sdk.dart';

final notes = Kv('NOTES');
final counters = DurableObjectNamespace('COUNTERS');

class Counter extends DurableObject {
  Counter(super.state);

  @override
  ObjectResponse fetch(ObjectRequest request) {
    final n = (storage.get<int>('n') ?? 0) + 1;
    storage.put('n', n);
    return ObjectResponse.json({'name': state.name, 'count': n});
  }
}

Future<void> main() async {
  DurableObjects.register('COUNTERS', Counter.new);

  await serveApp((req) async {
    final path = req.uri.path;
    if (path.startsWith('/notes/')) {
      final key = path.substring('/notes/'.length);
      if (req.method == 'PUT') {
        await notes.put(key, await req.text());
        return Response(204);
      }
      final text = await notes.get(key);
      return text == null ? Response.notFound() : Response.ok(text);
    }
    if (path.startsWith('/count/')) {
      final name = path.substring('/count/'.length);
      final r = await counters.getByName(name).fetch('/', method: 'POST');
      return Response(r.status, body: r.bytes, headers: r.headers);
    }
    return Response.ok('hello from Dart on Demand\\n');
  });
}
`}</Code>
      <P>Deploy it and try it:</P>
      <Code>{`
curl -X PUT --data 'milk, eggs' https://demo.craftiq.studio/notes/shopping
curl https://demo.craftiq.studio/notes/shopping      # milk, eggs
curl -X POST https://demo.craftiq.studio/count/visits  # {"name":"visits","count":1}
`}</Code>
      <P>
        Objects can also wake themselves later (alarms) and hold WebSockets while your app
        sleeps.{" "}
        <Link to="/docs/objects" className="underline underline-offset-4">
          More about durable objects
        </Link>
        .
      </P>

      <H2 id="static">8. Add static files</H2>
      <P>
        Pages, a favicon, images or CSS go in a folder named in <C>app.toml</C>:
      </P>
      <Code>{`assets = "public"`}</Code>
      <P>
        <C>dod deploy</C> uploads the folder with your app. The server sends{" "}
        <C>public/favicon.ico</C> for <C>/favicon.ico</C> and <C>public/index.html</C> for{" "}
        <C>/</C> without waking your app. Other requests, and paths with no file, still go to
        your app.
      </P>

      <Note title="Already have a Shelf, Relic, Dart Frog, Dox or Serverpod app?">
        It runs too, usually with one line changed. KV and durable objects work the same in any
        framework. See the{" "}
        <a
          href="https://github.com/ishafiul/dart_on_demand/tree/main/examples"
          className="underline underline-offset-4"
        >
          examples
        </a>
        .
      </Note>
    </>
  )
}
