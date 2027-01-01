import 'dart:async';

import 'package:dod_platform/dod_platform.dart';
import 'package:test/test.dart';

class Counter extends DurableObject {
  Counter(super.state);

  @override
  Future<ObjectResponse> fetch(ObjectRequest request) async {
    if (request.uri.path == '/slow') {
      // Read, yield to other requests, then write: still exact, because
      // storage never waits and the read and the write are in one turn
      // after the await.
      await Future<void>.delayed(const Duration(milliseconds: 1));
    }
    final by = int.parse(request.uri.queryParameters['by'] ?? '1');
    final n = (storage.get<int>('n') ?? 0) + by;
    storage.put('n', n);
    return ObjectResponse.json({'n': n, 'name': state.name});
  }
}

class Setup extends DurableObject {
  Setup(super.state) {
    state.blockConcurrencyWhile(() async {
      await Future<void>.delayed(const Duration(milliseconds: 20));
      storage.put('ready', true);
    });
  }

  @override
  ObjectResponse fetch(ObjectRequest request) => ObjectResponse('${storage.get<bool>('ready')}');
}

class Notes extends DurableObject {
  Notes(super.state);

  @override
  ObjectResponse fetch(ObjectRequest request) {
    switch (request.method) {
      case 'PUT':
        storage.put('note:${request.uri.path.substring(1)}', request.json);
      case 'DELETE':
        storage.delete('note:${request.uri.path.substring(1)}');
    }
    return ObjectResponse.json(storage.list(prefix: 'note:'));
  }
}

void main() {
  DurableObjects.register('COUNTERS', Counter.new);
  DurableObjects.register('SETUP', Setup.new);
  DurableObjects.register('NOTES', Notes.new);

  test('one object per name, state kept between requests', () async {
    final ns = DurableObjectNamespace('COUNTERS');
    expect((await ns.getByName('a').fetch('/')).json, {'n': 1, 'name': 'a'});
    expect((await ns.getByName('a').fetch('/?by=5')).json, {'n': 6, 'name': 'a'});
    expect((await ns.getByName('b').fetch('/')).json, {'n': 1, 'name': 'b'});
  });

  test('concurrent read-change-write is exact', () async {
    final stub = DurableObjectNamespace('COUNTERS').getByName('busy');
    await Future.wait([for (var i = 0; i < 100; i++) stub.fetch('/slow')]);
    expect((await stub.fetch('/?by=0')).json, {'n': 100, 'name': 'busy'});
  });

  test('blockConcurrencyWhile holds requests until setup is done', () async {
    final stub = DurableObjectNamespace('SETUP').getByName('x');
    final answers = await Future.wait([stub.fetch('/'), stub.fetch('/')]);
    expect(answers.map((r) => r.text), ['true', 'true']);
  });

  test('storage: put, list by prefix, delete; bodies as JSON', () async {
    final stub = DurableObjectNamespace('NOTES').getByName('n');
    await stub.fetch('/a', method: 'PUT', body: {'text': 'hi'});
    await stub.fetch('/b', method: 'PUT', body: [1, 2]);
    expect((await stub.fetch('/')).json, {'note:a': {'text': 'hi'}, 'note:b': [1, 2]});
    expect((await stub.fetch('/a', method: 'DELETE')).json, {'note:b': [1, 2]});
  });

  alarmTests();

  test('ids and errors', () async {
    final ns = DurableObjectNamespace('COUNTERS');
    final id = ns.newUniqueId();
    expect(id, matches(RegExp(r'^[0-9a-f]{64}$')));
    expect((await ns.get(id).fetch('/')).json, {'n': 1, 'name': null});
    expect(() => ns.get('nope'), throwsArgumentError);
    expect(() => ns.getByName('..'), throwsArgumentError);
    expect(DurableObjectNamespace('MISSING').getByName('x').fetch('/'), throwsA(isA<DurableObjectException>()));
  });
}

class Reminder extends DurableObject {
  Reminder(super.state);

  static final fired = <String>[];

  @override
  ObjectResponse fetch(ObjectRequest request) {
    storage.setAlarm(DateTime.now().add(const Duration(milliseconds: 30)));
    storage.put('note', request.text);
    return ObjectResponse('${storage.getAlarm() != null}');
  }

  @override
  void alarm(AlarmInfo info) {
    fired.add('${storage.get<String>('note')} ${info.retryCount}');
  }
}

/// Accepts a made-up WebSocket: only a node can open one.
class Protocols extends DurableObject {
  Protocols(super.state);

  @override
  ObjectResponse fetch(ObjectRequest request) {
    final ws = ObjectRequest('GET', Uri.parse('/'),
        headers: {'sec-websocket-protocol': 'chat.v2, chat.v1'}, isWebSocket: true);
    final picked = state.acceptWebSocket(ws, protocol: ws.webSocketProtocols.first).headers['x-dod-ws-protocol'];
    String other;
    try {
      state.acceptWebSocket(ws, protocol: 'chat.v3');
      other = 'accepted';
    } on ArgumentError {
      other = 'refused';
    }
    return ObjectResponse('${ws.webSocketProtocols.first} $picked $other');
  }
}

void alarmTests() {
  test('alarms fire once, then clear', () async {
    DurableObjects.register('REMINDERS', Reminder.new);
    final stub = DurableObjectNamespace('REMINDERS').getByName('r');
    expect((await stub.fetch('/', method: 'POST', body: 'water the plants')).text, 'true');
    await Future<void>.delayed(const Duration(milliseconds: 120));
    expect(Reminder.fired, ['water the plants 0']);
  });

  test('a WebSocket hand-off names the object', () {
    final ns = DurableObjectNamespace('ROOMS');
    expect(ns.getByName('a b').webSocketHandoff(), {'x-dod-websocket': 'ROOMS', 'x-dod-websocket-name': 'a%20b'});
    final id = ns.newUniqueId();
    expect(ns.get(id).webSocketHandoff(), {'x-dod-websocket': 'ROOMS', 'x-dod-websocket-id': id});
    expect(ns.get(id).webSocketHandoff(protocol: 'chat.v2')['sec-websocket-protocol'], 'chat.v2');
  });

  test('an object picks one of the offered subprotocols', () async {
    DurableObjects.register('PROTOCOLS', Protocols.new);
    final stub = DurableObjectNamespace('PROTOCOLS').getByName('p');
    expect((await stub.fetch('/')).text, 'chat.v2 chat.v2 refused');
  });
}
