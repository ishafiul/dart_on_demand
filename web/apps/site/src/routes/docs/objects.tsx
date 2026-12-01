import { Link, createFileRoute } from "@tanstack/react-router"

import { ObjectRouteDiagram, TurnDiagram } from "@/components/docs/objects-diagrams"
import { C, Code, Glossary, H2, H3, List, Note, P, PageTitle } from "@/components/docs/prose"

export const Route = createFileRoute("/docs/objects")({
  head: () => ({ meta: [{ title: "Durable objects · Docs · Dart on Demand" }] }),
  component: ObjectDocs,
})

function ObjectDocs() {
  return (
    <>
      <PageTitle lead="A durable object is a small piece of your app with its own data, like one chat room, one game, one shopping cart or one counter. It runs in exactly one place at a time, so it can do things a plain key-value store can't, like count exactly.">
        Durable objects
      </PageTitle>

      <H2 id="why">Why you need them</H2>
      <P>
        With{" "}
        <Link to="/docs/kv" className="underline underline-offset-4">
          KV storage
        </Link>
        , two requests that read a number, add one and write it back at the same moment can lose one
        of the additions. They both read 41 and both write 42.
      </P>
      <P>
        A durable object fixes that. Each object (say, the counter for <C>room-1</C>) runs in one
        place only, and its data is right next to its code. Every request for <C>room-1</C> goes to
        that one place, one after the other. So counts are exact, and you don't need locks.
      </P>

      <H2 id="use">How to use them</H2>
      <P>Name the kind of object in your app's settings:</P>
      <Code>{`
[[durable_objects]]
binding = "COUNTERS"
`}</Code>
      <P>Write the class, and register it when your app starts:</P>
      <Code>{`
import 'package:dod_platform/dod_platform.dart';

class Counter extends DurableObject {
  Counter(super.state);

  @override
  ObjectResponse fetch(ObjectRequest request) {
    final n = (storage.get<int>('n') ?? 0) + 1;   // no await: the data is in memory
    storage.put('n', n);                          // saved before the answer goes out
    return ObjectResponse.json({'count': n});
  }
}

void main() async {
  DurableObjects.register('COUNTERS', Counter.new);
  // ...then start your server as usual (shelf, Relic, Dart Frog, ...)
}
`}</Code>
      <P>Then talk to any object by its name, from anywhere in your app:</P>
      <Code>{`
final counters = DurableObjectNamespace('COUNTERS');
final res = await counters.getByName('room-1').fetch('/inc', method: 'POST');
print(res.json); // {count: 42}
`}</Code>
      <List>
        <li>
          The same name always reaches the same object, from every server, today and next year.{" "}
          <C>newUniqueId()</C> makes a random one instead, and <C>get(id)</C> reaches it.
        </li>
        <li>
          <C>storage</C> holds any value <C>jsonEncode</C> accepts. Its <C>get</C>, <C>put</C>,{" "}
          <C>delete</C> and <C>list</C> return at once.
        </li>
        <li>
          When you run your app on your own computer (<C>dart run</C>), the objects run inside it with
          their data in memory, so you can develop without any setup.
        </li>
        <li>
          A save or a delete counts toward the app's{" "}
          <Link to="/docs/kv" hash="limit" className="underline underline-offset-4">
            monthly write limit
          </Link>
          , the same as KV.
        </li>
      </List>

      <H2 id="idea">The big idea</H2>
      <P>Durable objects are built from the same parts as KV storage, plus one more rule:</P>
      <List ordered>
        <li>
          <strong>Every object has one boss server</strong>, exactly like a KV store. Its data is a
          file on that server, and every change is also saved to the bucket.
        </li>
        <li>
          <strong>The object's code runs on its boss.</strong> With KV, only storage calls travel to
          the boss. With objects, the whole request does: the boss starts your app if it's asleep and
          runs the request in the object there.
        </li>
      </List>
      <ObjectRouteDiagram />

      <H3>Words used on this page</H3>
      <Glossary
        items={[
          ["Object", "One instance of your class, with its own data: the counter for room-1.", "durable object, cell"],
          ["Namespace", "All objects of one kind, named in the settings: COUNTERS.", "binding"],
          ["Boss", "The one server that runs an object right now.", "owner"],
          ["Turn", "One stretch of your code between two awaits.", "turn"],
          ["Activation", "One run of an object on a server, from its first request until it moves or the app sleeps.", "epoch"],
        ]}
      />

      <H2 id="exact">Why counting is exact</H2>
      <TurnDiagram />
      <P>Three things work together:</P>
      <List ordered>
        <li>
          <strong>One piece of code at a time.</strong> Dart runs one turn at a time. Requests can
          take turns only where your code waits (<C>await</C>).
        </li>
        <li>
          <strong>Storage never waits.</strong> When an object starts, its data is loaded into memory,
          so <C>get</C> and <C>put</C> don't need <C>await</C>. A read and the write after it are in
          one turn, and no other request can get in between.
        </li>
        <li>
          <strong>The answer waits for the save.</strong> Each turn's changes are saved together, all
          or nothing. Your object's response is held until they're saved, so nobody is told about a
          change that a crash could still undo.
        </li>
      </List>
      <Note title="Something that must not be interrupted, even across an await?">
        Wrap it in <C>state.blockConcurrencyWhile(() async {"{ ... }"})</C>. No other request
        reaches the object until it finishes. Called in the constructor, it makes the first requests
        wait until the object has set itself up.
      </Note>

      <H2 id="moves">When an object moves</H2>
      <P>Objects move between servers the same way KV stores do:</P>
      <List>
        <li>
          <strong>Unused for 5 minutes:</strong> its boss lets it go, and the next request starts it
          wherever it lands.
        </li>
        <li>
          <strong>Server crash:</strong> after about 10 seconds another server takes it over and
          rebuilds its data from the bucket. Every change your object answered for is there.
        </li>
        <li>
          <strong>App asleep:</strong> the object's memory is gone, its data isn't. The next request
          starts the app and the object again, which takes a fraction of a second.
        </li>
      </List>
      <P>
        Each start is a new <strong>activation</strong>, and your constructor runs again. Keep
        anything that must last in <C>storage</C>, not in fields. If an old activation tries to save
        after the object moved, the save is refused and that copy is thrown away, so two copies can
        never both write.
      </P>

      <H2 id="alarms">Alarms: waking an object later</H2>
      <P>
        An object can ask to be woken at a set time, for a reminder, a cleanup or a game timer. It
        doesn't matter if the app is asleep by then, or the object has moved to another server.
      </P>
      <Code>{`
@override
ObjectResponse fetch(ObjectRequest request) {
  storage.setAlarm(DateTime.now().add(const Duration(minutes: 10)));
  return ObjectResponse('reminder set');
}

@override
void alarm(AlarmInfo info) {
  // Runs once at that time. If it throws, it runs again later (up to 6 times).
}
`}</Code>
      <List>
        <li>Each object has one alarm. Setting it again replaces it, <C>deleteAlarm()</C> removes it.</li>
        <li>
          The alarm is saved with the object's data. Before <C>setAlarm</C> counts as done, a small
          "wake me" file is also put in the bucket, so if the server dies, another one finds the file
          and fires the alarm.
        </li>
      </List>

      <H2 id="websockets">WebSockets that let your app sleep</H2>
      <P>
        A WebSocket is a connection that stays open, like a chat window. Normally your app must stay
        awake as long as the connection is open, even when nobody types. With durable objects, the
        server holds the connection for you, and your app sleeps until a message arrives.
      </P>
      <P>In your app, hand the connection to an object:</P>
      <Code>{`
router.get('/chat/<room>', (Request r, String room) =>
    Response(200, headers: rooms.getByName(room).webSocketHandoff()));
`}</Code>
      <P>In the object, accept it and answer messages:</P>
      <Code>{`
class Room extends DurableObject {
  Room(super.state);

  @override
  ObjectResponse fetch(ObjectRequest request) =>
      state.acceptWebSocket(request, attachment: {'user': 'ada'});

  @override
  void webSocketMessage(HibernatableWebSocket ws, Object message) {
    for (final other in state.getWebSockets()) {
      other.send('$message');   // to everyone in the room
    }
  }
}
`}</Code>
      <List>
        <li>
          <strong>While nobody writes,</strong> the app is asleep and uses no memory. The server keeps
          the connections open and answers the browsers' "are you there?" pings itself. In our test,
          1,000 open connections cost the server about 18 MB.
        </li>
        <li>
          <strong>When a message arrives,</strong> the server starts the app (about 30 ms) and calls{" "}
          <C>webSocketMessage</C>. In our test, one message reached all 1,000 people in 38 ms,
          including waking the app.
        </li>
        <li>
          <C>getWebSockets()</C> still lists every connection after waking up, with the small
          attachment you stored for each (who it is).
        </li>
        <li>
          If the object moves to another server, its connections close with code 1012 and the
          browsers reconnect, to wherever the object runs now.
        </li>
      </List>

      <H2 id="faq">Questions</H2>
      <H3>Is it fast?</H3>
      <P>
        A request to an object that's running takes a few milliseconds, most of it saving the change
        to the bucket. Many requests to one busy object share their saves: in our test, one counter
        took about 4,300 increments a second, and every one was counted.
      </P>
      <H3>What if a request fails halfway?</H3>
      <P>
        If your code throws, or its saving fails, that copy of the object is thrown away and the next
        request starts it fresh from its saved data. If a request was passed to another server that
        then stopped answering, you get a 503 that says it may or may not have run, and it is never
        sent twice.
      </P>
      <H3>How big can an object be?</H3>
      <P>
        An object's whole data is loaded into memory when it starts, so keep each object small: one
        room, one cart, one user. Make many objects rather than one big one. Each value is up to 1 MB.
      </P>
      <H3>Can an object hold millions of sockets?</H3>
      <P>
        No. All of one object's sockets are on one server, so for very big rooms, split them into
        several objects. A server holds up to 100,000 object sockets in all.
      </P>
    </>
  )
}
