// A shelf app whose state lives in durable objects: a counter and a
// guestbook per name. Each object runs on one node at a time and keeps its
// own storage, so counts are exact however many requests arrive at once.
// Run alone (`dart run`), the objects run in this process, in memory.
import 'dart:convert';
import 'dart:io';

import 'package:dod_platform/dod_platform.dart';
import 'package:shelf/shelf.dart';
import 'package:shelf/shelf_io.dart' as shelf_io;
import 'package:shelf_router/shelf_router.dart';

/// Counts. A read and a write in one turn can't be interleaved, so this is
/// exact without locks.
class Counter extends DurableObject {
  Counter(super.state);

  @override
  ObjectResponse fetch(ObjectRequest request) {
    var n = storage.get<int>('n') ?? 0;
    if (request.method == 'POST') {
      n += int.tryParse(request.uri.queryParameters['by'] ?? '') ?? 1;
      storage.put('n', n);
    }
    return ObjectResponse.json({'name': state.name, 'count': n});
  }
}

/// Keeps entries in order: each gets the next number.
class Guestbook extends DurableObject {
  Guestbook(super.state);

  @override
  ObjectResponse fetch(ObjectRequest request) {
    if (request.method == 'POST') {
      final next = (storage.get<int>('next') ?? 0) + 1;
      storage.put('next', next);
      storage.put('entry:${next.toString().padLeft(8, '0')}', {
        'text': request.text,
        'at': DateTime.now().toUtc().toIso8601String(),
      });
    }
    return ObjectResponse.json(storage.list(prefix: 'entry:').values.toList());
  }
}

/// A chat room: its WebSockets are held by the node, so the app can sleep
/// while people stay connected; each message wakes it to broadcast.
class Room extends DurableObject {
  Room(super.state);

  @override
  ObjectResponse fetch(ObjectRequest request) {
    if (request.isWebSocket) {
      final user = request.uri.queryParameters['user'] ?? 'guest';
      final response = state.acceptWebSocket(request, tags: ['user:$user'], attachment: {'user': user});
      final ws = state.getWebSockets(tag: 'user:$user').last;
      ws.send(jsonEncode({'hello': user, 'online': state.getWebSockets().length, 'history': _history()}));
      return response;
    }
    return ObjectResponse.json({'online': state.getWebSockets().length, 'history': _history()});
  }

  @override
  void webSocketMessage(HibernatableWebSocket ws, Object message) {
    final user = (ws.deserializeAttachment() as Map)['user'];
    final line = {'user': user, 'text': '$message', 'at': DateTime.now().toUtc().toIso8601String()};
    final history = [..._history(), line];
    storage.put('history', history.length > 20 ? history.sublist(history.length - 20) : history);
    for (final other in state.getWebSockets()) {
      other.send(jsonEncode(line));
    }
  }

  @override
  void webSocketClose(HibernatableWebSocket ws, int code, String reason) {
    final user = (ws.deserializeAttachment() as Map)['user'];
    for (final other in state.getWebSockets()) {
      other.send(jsonEncode({'left': user}));
    }
  }

  List<Object?> _history() => storage.get<List<Object?>>('history') ?? [];
}

/// Reminders: an alarm wakes the object at the time, even if the app sleeps.
class Reminder extends DurableObject {
  Reminder(super.state);

  @override
  ObjectResponse fetch(ObjectRequest request) {
    if (request.method == 'POST') {
      final secs = int.tryParse(request.uri.queryParameters['in'] ?? '') ?? 5;
      storage.put('text', request.text);
      storage.setAlarm(DateTime.now().add(Duration(seconds: secs)));
    }
    return ObjectResponse.json({'pending': storage.getAlarm()?.toIso8601String(), 'fired': storage.get('fired') ?? []});
  }

  @override
  void alarm(AlarmInfo info) {
    final fired = storage.get<List<Object?>>('fired') ?? [];
    storage.put('fired', [...fired, {'text': storage.get('text'), 'at': DateTime.now().toUtc().toIso8601String()}]);
  }
}

final counters = DurableObjectNamespace('COUNTERS');
final rooms = DurableObjectNamespace('ROOMS');
final reminders = DurableObjectNamespace('REMINDERS');
final guestbooks = DurableObjectNamespace('GUESTBOOKS');

/// shelf_router passes path parameters still percent-encoded.
String _name(String raw) => Uri.decodeComponent(raw);

Response _relay(ObjectResponse r) => Response(r.status, body: r.bytes, headers: r.headers);

/// A failed object call (limit reached, node replaced) reaches the client
/// with its status instead of as a 500.
Middleware objectErrors() => (inner) => (request) async {
      try {
        return await inner(request);
      } on DurableObjectException catch (e) {
        return Response(e.status, body: jsonEncode({'error': e.message}), headers: {'content-type': 'application/json'});
      }
    };

Future<void> main() async {
  DurableObjects.register('COUNTERS', Counter.new);
  DurableObjects.register('GUESTBOOKS', Guestbook.new);
  DurableObjects.register('ROOMS', Room.new);
  DurableObjects.register('REMINDERS', Reminder.new);

  final router = Router()
    ..get('/', (Request r) => Response.ok(
        'durable objects: POST /counter/<name>, POST /guestbook/<name>, POST /remind/<name>?in=5, WebSocket /chat/<room>?user=<you>\n'))
    ..get('/counter/<name>', (Request r, String name) async => _relay(await counters.getByName(_name(name)).fetch('/')))
    ..post('/counter/<name>', (Request r, String name) async {
      final by = r.url.queryParameters['by'];
      return _relay(await counters.getByName(_name(name)).fetch(by == null ? '/' : '/?by=$by', method: 'POST'));
    })
    // A WebSocket to /chat/<room>?user=ada is handed to the room's object.
    ..get('/chat/<room>', (Request r, String room) async {
      final stub = rooms.getByName(_name(room));
      if (r.headers['upgrade']?.toLowerCase() == 'websocket') {
        return Response(200, headers: stub.webSocketHandoff());
      }
      return _relay(await stub.fetch('/'));
    })
    ..post('/remind/<name>', (Request r, String name) async {
      final secs = r.url.queryParameters['in'] ?? '5';
      return _relay(await reminders.getByName(_name(name)).fetch('/?in=$secs', method: 'POST', body: await r.readAsString()));
    })
    ..get('/remind/<name>', (Request r, String name) async => _relay(await reminders.getByName(_name(name)).fetch('/')))
    ..get('/guestbook/<name>', (Request r, String name) async => _relay(await guestbooks.getByName(_name(name)).fetch('/')))
    ..post('/guestbook/<name>', (Request r, String name) async =>
        _relay(await guestbooks.getByName(_name(name)).fetch('/', method: 'POST', body: await r.readAsString())));

  final handler = const Pipeline().addMiddleware(objectErrors()).addHandler(router.call);
  final port = int.parse(Platform.environment['PORT'] ?? '8080');
  final server = await shelf_io.serve(handler, InternetAddress.loopbackIPv4, port);
  print('serving on ${server.address.address}:${server.port}');
}
