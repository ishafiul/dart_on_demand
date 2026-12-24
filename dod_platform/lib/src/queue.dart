import 'dart:async';
import 'dart:collection';
import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'objects.dart' show askNode, onNode, serveNodeEvents;

/// Handles one message. Done when the returned future completes; if it
/// throws, the message is tried again.
typedef MessageHandler = FutureOr<void> Function(QueueMessage message);

/// Handles a batch at once. Messages it neither marks nor throws for are done.
typedef BatchHandler = FutureOr<void> Function(QueueBatch batch);

/// The node refused messages: 403 for a queue the settings don't declare, 413
/// for too large, 429 when the app used up its messages for the month, 503
/// when the queue can't be reached now. After a 503 the messages may have been
/// saved: sending them again can deliver them twice.
class QueueException implements Exception {
  QueueException(this.status, this.message);

  final int status;
  final String message;

  @override
  String toString() => 'QueueException($status): $message';
}

/// A `[[queue]]` of the app, to send to:
///
/// ```toml
/// [[queue]]
/// name = "emails"
/// ```
///
/// ```dart
/// await Queue('emails').send({'to': 'ada@example.com'});
/// ```
///
/// A message is saved once [send] returns, and handled by the app's
/// [Queues.on] handler, which DOD starts the app for if it sleeps.
///
/// Run anywhere else (`dart run`, tests), messages are kept in memory and
/// handled in this process.
class Queue {
  const Queue(this.name);

  final String name;

  /// Sends [body], anything `jsonEncode` takes, up to 128 KB as JSON. With a
  /// [delay] (up to 7 days), it is handled no sooner than that. Returns the
  /// message's id.
  Future<String> send(Object? body, {Duration delay = Duration.zero}) async => (await sendAll([body], delay: delay)).single;

  /// Sends up to 100 messages (1 MB together), all or none.
  Future<List<String>> sendAll(List<Object?> bodies, {Duration delay = Duration.zero}) async {
    if (bodies.isEmpty) return const [];
    final encoded = [for (final b in bodies) jsonEncode(b)];
    if (!onNode) return _Local.of(name).add(encoded, delay);
    final seconds = delay.inMilliseconds / 1000;
    final request = jsonEncode({
      'messages': [
        for (final b in encoded) {'body': b, 'delay': seconds}
      ]
    });
    final (int, String) answer;
    try {
      answer = await askNode('POST', '/queue/${Uri.encodeComponent(name)}', body: utf8.encode(request), idempotent: false);
    } on IOException catch (e) {
      throw QueueException(503, 'the node didn\'t answer: $e');
    }
    final (status, text) = answer;
    if (status == 200) return List<String>.from((jsonDecode(text) as Map)['ids'] as List);
    var message = text;
    try {
      message = (jsonDecode(text) as Map)['error'] as String;
    } catch (_) {}
    throw QueueException(status, message);
  }
}

/// Where a message in a dead-letter queue comes from.
class DeadLetter {
  DeadLetter._(this.queue, this.id, this.error);

  /// The queue it failed in.
  final String queue;

  /// Its id there.
  final String id;

  /// Why its last attempt failed.
  final String error;
}

/// A message to handle.
class QueueMessage {
  QueueMessage._(this.queue, this.id, this.sentAt, this.attempt, this._json, this.deadLetter);

  /// The queue's name.
  final String queue;

  /// The same on every attempt. A message can, rarely, be handled twice (its
  /// server died just as it was done), and work that must not repeat can check
  /// for it.
  final String id;

  final DateTime sentAt;

  /// 1, or more when earlier attempts failed.
  final int attempt;

  /// Set in a dead-letter queue: where the message failed.
  final DeadLetter? deadLetter;

  final String _json;

  /// What was sent, decoded.
  late final Object? body = jsonDecode(_json);

  bool _done = false;
  ({Duration? delay})? _retry;
  String? _error;

  /// This message is handled, also if the handler fails after this.
  void ack() {
    if (_retry == null) _done = true;
  }

  /// Try this message again, after [delay] or else the queue's
  /// `retry_delay`. It counts as a failed attempt.
  void retry({Duration? delay}) {
    if (!_done) _retry = (delay: delay);
  }
}

/// Messages to handle together.
class QueueBatch {
  QueueBatch._(this.queue, List<QueueMessage> messages) : messages = UnmodifiableListView(messages);

  /// The queue's name.
  final String queue;

  final List<QueueMessage> messages;
}

/// Handles the app's queues. Call it when the app starts, before serving, once
/// per queue:
///
/// ```dart
/// Future<void> main() async {
///   Queues.on('emails', (message) async {
///     await sendEmail(message.body as Map);
///   });
///   // ...then start your server as usual
/// }
/// ```
abstract final class Queues {
  static final Map<String, BatchHandler> _handlers = {};

  /// How long a batch waits for its handler: an app may still be setting up
  /// when its first request arrives.
  static const _handlerWait = Duration(seconds: 10);

  /// Runs [handler] for each message of the queue called [name], one after
  /// another. If it throws, only that message is tried again.
  static void on(String name, MessageHandler handler) => onBatch(name, (batch) async {
        for (final m in batch.messages) {
          try {
            await _guarded(() => handler(m), 'queue $name');
            m.ack();
          } catch (e, s) {
            stderr.writeln('queue $name: message ${m.id} failed: $e\n$s');
            m
              ..retry()
              .._error = '$e';
          }
        }
      });

  /// Runs [handler] for each batch of the queue called [name], up to its
  /// `max_batch` messages: for work that is cheaper together, such as one
  /// insert of many rows. If it throws, every message it didn't
  /// [QueueMessage.ack] is tried again.
  static void onBatch(String name, BatchHandler handler) {
    _handlers[name] = handler;
    if (!serveNodeEvents()) _Local.of(name).look();
  }

  /// Completes once nothing is left to handle in the queue called [name]
  /// except delayed messages, in this process: for tests and local runs, where
  /// messages are kept in memory.
  static Future<void> idle(String name) => _Local.of(name).idle();
}

/// In a zone of its own, so an error in work nobody awaits fails the handler
/// instead of stopping the whole app.
Future<void> _guarded(FutureOr<void> Function() work, String label) async {
  final done = Completer<void>();
  (Object, StackTrace)? stray;
  runZonedGuarded(() async {
    try {
      await work();
      done.complete();
    } catch (e, s) {
      done.completeError(e, s);
    }
  }, (e, s) {
    if (done.isCompleted) {
      stderr.writeln('$label: an error after its handler ended: $e\n$s');
    } else {
      stray ??= (e, s);
    }
  });
  await done.future;
  if (stray case (final e, final s)) Error.throwWithStackTrace(e, s);
}

/// Messages the node sent on the app's object socket. Answers which are done
/// and which to try again.
Future<void> handleQueue(HttpRequest r) async {
  final name = r.headers.value('x-dod-queue') ?? '';
  final sent = jsonDecode(await utf8.decoder.bind(r).join()) as Map;
  final messages = [
    for (final m in (sent['messages'] as List).cast<Map>())
      QueueMessage._(
        name,
        m['id'] as String,
        DateTime.fromMillisecondsSinceEpoch(m['sent'] as int, isUtc: true),
        m['attempt'] as int,
        m['body'] as String,
        switch (m['from']) {
          {'queue': final String queue, 'id': final String id, 'error': final String error} => DeadLetter._(queue, id, error),
          _ => null,
        },
      )
  ];

  final waited = Stopwatch()..start();
  while (!Queues._handlers.containsKey(name) && waited.elapsed < Queues._handlerWait) {
    await Future<void>.delayed(const Duration(milliseconds: 50));
  }
  final handler = Queues._handlers[name];
  if (handler == null) {
    r.response
      ..statusCode = 503
      ..headers.set('x-dod-queue-not-taken', '1')
      ..write('the app has no handler for it: call Queues.on(\'$name\', ...) when it starts');
    return;
  }
  String? error;
  try {
    await _guarded(() => handler(QueueBatch._(name, messages)), 'queue $name');
  } catch (e, s) {
    stderr.writeln('queue $name: a batch of ${messages.length} failed: $e\n$s');
    error = '$e';
  }
  r.response
    ..statusCode = error == null ? 200 : 500
    ..headers.contentType = ContentType.json
    ..write(jsonEncode({
      if (error != null) 'error': error,
      'done': [
        for (final m in messages)
          if (m._done) m.id
      ],
      'retry': [
        for (final m in messages)
          if (m._retry case (:final delay))
            {
              'id': m.id,
              if (delay != null) 'delay': delay.inMilliseconds / 1000,
              if (m._error != null) 'error': m._error,
            }
      ],
    }));
}

/// A queue in this process, for local runs and tests: batches of 10, and 3
/// retries a moment apart, whatever the settings say.
class _Local {
  _Local(this.name);

  static final Map<String, _Local> _all = {};
  static _Local of(String name) => _all[name] ??= _Local(name);
  static int _next = 0;

  final String name;
  final List<(DateTime, QueueMessage)> _waiting = [];
  final List<Completer<void>> _idle = [];
  bool _busy = false;

  List<String> add(List<String> bodies, Duration delay) {
    if (_next == 0) stderr.writeln('dod_platform: not run by DOD, so queues are in memory and handled in this process (fine for local development)');
    final now = DateTime.now().toUtc();
    final added = [for (final b in bodies) QueueMessage._(name, 'local-${_next++}', now, 1, b, null)];
    _put(added, delay);
    return [for (final m in added) m.id];
  }

  void _put(List<QueueMessage> messages, Duration delay) {
    final at = DateTime.now().add(delay);
    _waiting.addAll([for (final m in messages) (at, m)]);
    delay == Duration.zero ? scheduleMicrotask(look) : Timer(delay, look);
  }

  Future<void> idle() {
    final c = Completer<void>();
    _idle.add(c);
    scheduleMicrotask(look);
    return c.future;
  }

  Future<void> look() async {
    final handler = Queues._handlers[name];
    if (_busy) return;
    final now = DateTime.now();
    final due = [
      for (final w in _waiting)
        if (!w.$1.isAfter(now)) w
    ];
    if (due.isEmpty || handler == null) {
      if (due.isEmpty) {
        for (final c in _idle) {
          c.complete();
        }
        _idle.clear();
      }
      return;
    }
    _busy = true;
    final batch = due.sublist(0, min(10, due.length));
    batch.forEach(_waiting.remove);
    var failed = false;
    try {
      await _guarded(() => handler(QueueBatch._(name, [for (final (_, m) in batch) m])), 'queue $name');
    } catch (e, s) {
      failed = true;
      stderr.writeln('queue $name: a batch of ${batch.length} failed: $e\n$s');
    }
    for (final (_, m) in batch) {
      if (m._done || (!failed && m._retry == null)) continue;
      if (m.attempt > 3) {
        stderr.writeln('queue $name: message ${m.id} failed ${m.attempt} times, dropped');
        continue;
      }
      _put([QueueMessage._(name, m.id, m.sentAt, m.attempt + 1, m._json, null)], m._retry?.delay ?? Duration.zero);
    }
    _busy = false;
    scheduleMicrotask(look);
  }
}
