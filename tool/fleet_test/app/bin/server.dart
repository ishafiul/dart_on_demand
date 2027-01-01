import 'dart:convert';
import 'dart:io';

import 'package:dod_platform/dod_platform.dart';

final notes = Kv('NOTES');
const jobs = Queue('jobs');
final counters = DurableObjectNamespace('COUNTERS');
final rooms = DurableObjectNamespace('ROOMS');

class Counter extends DurableObject {
  Counter(super.state);

  @override
  ObjectResponse fetch(ObjectRequest request) {
    final n = (storage.get<int>('n') ?? 0) + (request.method == 'POST' ? 1 : 0);
    storage.put('n', n);
    return ObjectResponse.json({'n': n, 'pid': pid});
  }
}

class Room extends DurableObject {
  Room(super.state);

  @override
  ObjectResponse fetch(ObjectRequest request) => state.acceptWebSocket(request);

  @override
  void webSocketMessage(HibernatableWebSocket ws, Object message) => ws.send('$message from $pid');
}

/// Counts under `<prefix>:<name>:<pid>-<time>`, so that one that ran twice has
/// two keys.
Future<void> mark(String prefix, String name) =>
    notes.put('$prefix:$name:$pid-${DateTime.now().microsecondsSinceEpoch}', '1');

Future<void> main() async {
  DurableObjects.register('COUNTERS', Counter.new);
  DurableObjects.register('ROOMS', Room.new);
  Queues.on('jobs', (message) => mark('job', '${message.body}'));
  CronJobs.on('tick', (run) => mark('tick', '${run.scheduledTime.millisecondsSinceEpoch}'));

  final server = await HttpServer.bind(InternetAddress.loopbackIPv4, int.parse(Platform.environment['PORT'] ?? '8080'));
  await for (final r in server) {
    answer(r);
  }
}

Future<void> answer(HttpRequest r) async {
  final to = r.response;
  try {
    final [kind, ...rest] = r.uri.pathSegments;
    final name = rest.join('/');
    switch ((r.method, kind)) {
      case ('GET', 'wait'):
        await Future<void>.delayed(Duration(milliseconds: int.parse(name)));
        to.write(pid);
      case ('GET', 'headers'):
        r.headers.forEach((k, v) => to.writeln('$k: ${v.join(', ')}'));
      case ('GET', 'refuse'):
        // Only nodes may say this. From an app it means nothing.
        to.headers.set('x-dod-refused', 'full');
        await mark('refused', name);
        to.statusCode = 503;
      case ('POST', 'once'):
        await mark('once', name);
        await Future<void>.delayed(const Duration(seconds: 3));
        to.write(pid);
      case ('POST', 'size'):
        var n = 0;
        await for (final part in r) {
          n += part.length;
        }
        to.write('$n $pid');
      case ('GET', 'echo'):
        final ws = await WebSocketTransformer.upgrade(r);
        ws.listen((m) => ws.add('$m from $pid'));
        return;
      case ('GET', 'pid'):
        to.write(pid);
      case ('GET', 'note'):
        to.write(await notes.get(name) ?? '');
      case ('PUT', 'note'):
        await notes.put(name, await utf8.decodeStream(r));
      case ('GET', 'notes'):
        to.write(jsonEncode([for (final k in (await notes.list(prefix: '$name:')).keys) k.name]));
      case ('POST', 'job'):
        await jobs.send(name);
      case (_, 'count'):
        final c = await counters.getByName(name).fetch('/', method: r.method);
        to.statusCode = c.status;
        to.add(c.bytes);
      case ('GET', 'room'):
        rooms.getByName(name).webSocketHandoff().forEach(to.headers.set);
      default:
        to.statusCode = 404;
    }
  } on KvException catch (e) {
    to.statusCode = e.status;
    to.write(e.message);
  } on DurableObjectException catch (e) {
    to.statusCode = e.status;
    to.write(e.message);
  }
  await to.close();
}
