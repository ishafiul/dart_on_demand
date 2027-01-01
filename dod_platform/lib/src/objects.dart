import 'dart:async';
import 'dart:collection';
import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';

import 'cron.dart' show handleCron;
import 'queue.dart' show handleQueue;

/// Makes a durable object. Its constructor runs at each activation: the
/// first request after the app started, or after the object moved.
typedef DurableObjectFactory = DurableObject Function(DurableObjectState state);

/// One object: an instance of your class with its own [storage], reached
/// by name or id from anywhere in the app. One node runs it at a time.
///
/// ```dart
/// class Counter extends DurableObject {
///   Counter(super.state);
///
///   @override
///   Future<ObjectResponse> fetch(ObjectRequest request) async {
///     final n = (storage.get<int>('n') ?? 0) + 1;
///     storage.put('n', n);
///     return ObjectResponse('$n');
///   }
/// }
/// ```
///
/// Your code runs one piece at a time (Dart is single-threaded) and
/// [storage] never waits, so between two `await`s nothing else touches the
/// object: a read, change and write like the one above is safe. Requests can
/// still interleave at an `await` (a `fetch` to another service, a timer).
/// Wrap code that must not be interleaved in
/// [DurableObjectState.blockConcurrencyWhile].
///
/// Writes don't need `await`: the object's response is held until its
/// writes are saved, so nobody sees a value that could still be lost.
abstract class DurableObject {
  DurableObject(this.state);

  final DurableObjectState state;

  DurableObjectStorage get storage => state.storage;

  /// Answers one request sent with [DurableObjectStub.fetch]. For a
  /// WebSocket ([ObjectRequest.isWebSocket]), answer with
  /// [DurableObjectState.acceptWebSocket], or any response to refuse it.
  FutureOr<ObjectResponse> fetch(ObjectRequest request);

  /// A message on one of the object's WebSockets: a `String`, or a
  /// `Uint8List` for a binary one. The app may have been asleep: the node
  /// holds the sockets and wakes the object for each message.
  FutureOr<void> webSocketMessage(HibernatableWebSocket ws, Object message) {}

  /// One of the object's WebSockets closed (1006: the connection was lost).
  FutureOr<void> webSocketClose(HibernatableWebSocket ws, int code, String reason) {}

  /// The alarm set with [DurableObjectStorage.setAlarm] is due. If this
  /// throws, it runs again later (up to 6 times, waiting longer each time).
  FutureOr<void> alarm(AlarmInfo info) {}
}

/// About an alarm run.
class AlarmInfo {
  AlarmInfo(this.retryCount);

  /// 0 the first time; how many earlier runs failed.
  final int retryCount;
}

/// One of an object's WebSockets. The node holds the connection, so it
/// stays open while the app sleeps; the object is woken for each message.
class HibernatableWebSocket {
  HibernatableWebSocket._(this._state, this.id, this.tags, this._attachment, {bool confirmed = true}) : _confirmed = confirmed;

  final DurableObjectState _state;

  /// Unique among the node's sockets.
  final String id;

  /// Set when accepted; [DurableObjectState.getWebSockets] filters by them.
  final List<String> tags;

  String _attachment;

  /// False until the response accepting it has left.
  bool _confirmed;
  final List<Map<String, Object?>> _early = [];

  /// Sends a `String` (text) or bytes (binary). Like storage writes, it
  /// leaves once the object's earlier writes are saved.
  void send(Object message) {
    final Map<String, Object?> cmd = switch (message) {
      String t => {'id': id, 'text': t},
      List<int> b => {'id': id, 'binary': base64Encode(b)},
      _ => throw ArgumentError.value(message, 'message', 'send a String or bytes'),
    };
    _emit(cmd);
  }

  void close([int code = 1000, String reason = '']) {
    _emit({'id': id, 'close': code, 'reason': reason});
    _state._sockets.remove(id);
  }

  /// Keeps a small value with the socket (at most 2 KB as JSON), for when
  /// the object wakes up again: a user id, a name.
  void serializeAttachment(Object? value) {
    final text = jsonEncode(value);
    if (utf8.encode(text).length > 2048) throw ArgumentError.value(value, 'value', 'is over 2 KB as JSON');
    _attachment = text;
    _emit({'id': id, 'attachment': text});
  }

  Object? deserializeAttachment() => jsonDecode(_attachment);

  void _emit(Map<String, Object?> cmd) {
    if (!_confirmed) {
      _early.add(cmd);
    } else {
      _state._send(cmd);
    }
  }
}

/// Who the object is, and its storage.
class DurableObjectState {
  DurableObjectState._(this.binding, this.id, this.name, this.storage);

  /// Its namespace: `COUNTERS`.
  final String binding;

  /// 64 hex digits.
  final String id;

  /// The name it was reached by, if it was reached by name.
  final String? name;

  final DurableObjectStorage storage;

  Future<void>? _gate;

  final Map<String, HibernatableWebSocket> _sockets = {};

  /// Sends socket commands to the node; null when run locally.
  Future<void> Function(List<Map<String, Object?>> cmds)? _sendSockets;
  List<Map<String, Object?>> _outbox = [];
  Future<void> _socketTail = Future.value();
  bool _socketsScheduled = false;

  /// Accepts the WebSocket of [request] (answer `fetch` with what this
  /// returns). [tags] let [getWebSockets] find it; [attachment] is kept
  /// with it (see [HibernatableWebSocket.serializeAttachment]). [protocol]
  /// is the subprotocol to speak, one of [ObjectRequest.webSocketProtocols];
  /// browsers that offered some close the socket if none is picked.
  ObjectResponse acceptWebSocket(ObjectRequest request,
      {List<String> tags = const [], Object? attachment, String? protocol}) {
    if (!request.isWebSocket) throw StateError('acceptWebSocket: this request is not a WebSocket');
    if (protocol != null && !request.webSocketProtocols.contains(protocol)) {
      throw ArgumentError.value(protocol, 'protocol', 'not one the client offered (${request.webSocketProtocols.join(', ')})');
    }
    if (tags.length > 10 || tags.any((t) => t.isEmpty || utf8.encode(t).length > 256)) {
      throw ArgumentError.value(tags, 'tags', 'at most 10 tags of 1 to 256 bytes');
    }
    final r = Random.secure();
    final id = List.generate(16, (_) => r.nextInt(256).toRadixString(16).padLeft(2, '0')).join();
    final text = jsonEncode(attachment);
    _sockets[id] = HibernatableWebSocket._(this, id, List.unmodifiable(tags), text, confirmed: false);
    return ObjectResponse(null, headers: {
      'x-dod-ws-accept': '1',
      'x-dod-ws-id': id,
      'x-dod-ws-tags': base64Encode(utf8.encode(jsonEncode(tags))),
      'x-dod-ws-attachment': base64Encode(utf8.encode(text)),
      if (protocol != null) 'x-dod-ws-protocol': protocol,
    });
  }

  /// The object's open WebSockets, or those with [tag].
  List<HibernatableWebSocket> getWebSockets({String? tag}) =>
      [for (final w in _sockets.values) if (tag == null || w.tags.contains(tag)) w];

  void _send(Map<String, Object?> cmd) {
    _outbox.add(cmd);
    if (_socketsScheduled) return;
    _socketsScheduled = true;
    scheduleMicrotask(() {
      _socketsScheduled = false;
      _socketTail = _socketTail.then((_) => _flushSockets()).catchError((Object _) {});
    });
  }

  /// Sends what is queued, once the writes before it are saved (the output
  /// gate applies to messages too).
  Future<void> _flushSockets() async {
    if (_outbox.isEmpty) return;
    await storage.sync();
    final cmds = _outbox;
    _outbox = [];
    final send = _sendSockets;
    if (send != null) await send(cmds);
  }

  /// Waits until every message queued so far has left.
  Future<void> _drainSockets() async {
    _socketsScheduled = false;
    _socketTail = _socketTail.then((_) => _flushSockets());
    await _socketTail;
  }

  /// Runs [fn] with no other request delivered to this object until it
  /// finishes, even across `await`s. Called from the constructor, it makes
  /// requests wait for the object to set itself up.
  Future<T> blockConcurrencyWhile<T>(Future<T> Function() fn) {
    final before = _gate;
    final done = Completer<void>();
    _gate = done.future;
    Future<T> run() async {
      if (before != null) await before;
      try {
        return await fn();
      } finally {
        done.complete();
        if (identical(_gate, done.future)) _gate = null;
      }
    }

    return run();
  }

  /// Waits until no [blockConcurrencyWhile] holds the object.
  Future<void> _open() async {
    while (_gate != null) {
      await _gate;
    }
  }
}

/// An object's storage: values are anything `jsonEncode` accepts. Reads and
/// writes are immediate (the object's data is in memory while it runs);
/// writes are saved in the background, each turn's writes together, and
/// the object's response waits for them.
class DurableObjectStorage {
  DurableObjectStorage._(Map<String, String> data, this._save) : _data = SplayTreeMap.of(data);

  /// Key -> JSON text.
  final SplayTreeMap<String, String> _data;

  /// Sends one batch of ops; null when nothing persists (in memory).
  final Future<void> Function(List<List<String>> ops)? _save;

  List<List<String>> _pending = [];
  bool _scheduled = false;

  /// The alarm, ms since the epoch.
  int? _alarm;

  /// Told when an alarm is set (local runs keep their own timers).
  void Function(int at)? _onAlarm;
  Object? _failed;

  /// Writes queued and saved so far (counts), to know when one is saved.
  int _queued = 0;
  int _saved = 0;

  /// The save on its way; writes made meanwhile go in the next one.
  Future<void>? _inflight;
  Completer<void> _progress = Completer();

  static const maxKeyBytes = 512;
  static const maxValueBytes = 1 << 20;

  T? get<T>(String key) {
    final text = _data[key];
    return text == null ? null : jsonDecode(text) as T;
  }

  bool containsKey(String key) => _data.containsKey(key);

  void put(String key, Object? value) {
    _checkKey(key);
    final text = jsonEncode(value);
    if (utf8.encode(text).length > maxValueBytes) {
      throw ArgumentError.value(key, 'value', 'is over $maxValueBytes bytes as JSON');
    }
    _data[key] = text;
    _queue(['put', key, text]);
  }

  /// Removes [key]; true if it was there.
  bool delete(String key) {
    _checkKey(key);
    final had = _data.remove(key) != null;
    if (had) _queue(['delete', key]);
    return had;
  }

  /// Entries whose keys start with [prefix], in key order.
  Map<String, Object?> list({String prefix = '', int? limit}) {
    final out = <String, Object?>{};
    for (final e in _data.entries) {
      if (!e.key.startsWith(prefix)) continue;
      if (limit != null && out.length >= limit) break;
      out[e.key] = jsonDecode(e.value);
    }
    return out;
  }

  /// Wakes the object at [at]: its [DurableObject.alarm] runs then, even if
  /// the app sleeps, the object moves or its node stops. One alarm per
  /// object; setting it again replaces it.
  void setAlarm(DateTime at) {
    final ms = at.millisecondsSinceEpoch;
    _alarm = ms;
    _queue(['alarm', '$ms']);
    _onAlarm?.call(ms);
  }

  DateTime? getAlarm() => _alarm == null ? null : DateTime.fromMillisecondsSinceEpoch(_alarm!, isUtc: true);

  void deleteAlarm() {
    if (_alarm == null) return;
    _alarm = null;
    _queue(['alarm', '0']);
  }

  /// Removes every key.
  void deleteAll() {
    for (final k in _data.keys.toList()) {
      delete(k);
    }
  }

  /// Waits until every write so far is saved. You rarely need it: the
  /// object's response waits anyway.
  Future<void> sync() async {
    final target = _queued;
    _flush();
    while (_saved < target) {
      final failed = _failed;
      if (failed != null) throw failed;
      await _progress.future;
    }
    final failed = _failed;
    if (failed != null) throw failed;
  }

  static void _checkKey(String key) {
    final n = utf8.encode(key).length;
    if (n == 0 || n > maxKeyBytes) {
      throw ArgumentError.value(key, 'key', 'must be 1 to $maxKeyBytes bytes');
    }
  }

  void _queue(List<String> op) {
    if (_failed != null) throw StateError('this object lost its storage: $_failed');
    _pending.add(op);
    _queued++;
    if (!_scheduled) {
      _scheduled = true;
      scheduleMicrotask(_flush);
    }
  }

  /// Sends what is waiting as one batch (all or nothing). While a batch is
  /// on its way, writes from other turns wait and go together in the next:
  /// a busy object makes one save per round trip, however many requests.
  void _flush() {
    _scheduled = false;
    if (_inflight != null || _pending.isEmpty) return;
    final save = _save;
    if (save == null) {
      _pending = [];
      _saved = _queued;
      return;
    }
    final ops = _pending;
    final upTo = _queued;
    _pending = [];
    _inflight = save(ops).then((_) {
      _saved = upTo;
    }, onError: (Object e) {
      _failed ??= e;
    }).whenComplete(() {
      _inflight = null;
      final p = _progress;
      _progress = Completer();
      p.complete();
      if (_failed == null) _flush();
    });
  }
}

/// A request to an object.
class ObjectRequest {
  ObjectRequest(this.method, this.uri, {Map<String, String>? headers, List<int>? body, this.isWebSocket = false})
      : headers = headers ?? const {},
        body = Uint8List.fromList(body ?? const []);

  /// A WebSocket handed to this object: accept it with
  /// [DurableObjectState.acceptWebSocket], or answer anything else to refuse.
  final bool isWebSocket;

  /// The subprotocols the client offered for its WebSocket
  /// (`Sec-WebSocket-Protocol`), the one it likes best first.
  List<String> get webSocketProtocols => [
        for (final p in (headers['sec-websocket-protocol'] ?? '').split(','))
          if (p.trim().isNotEmpty) p.trim()
      ];

  final String method;

  /// Path and query: `/inc?by=2`.
  final Uri uri;
  final Map<String, String> headers;
  final Uint8List body;

  String get text => utf8.decode(body);
  Object? get json => body.isEmpty ? null : jsonDecode(text);
}

/// An object's answer.
class ObjectResponse {
  /// [body] is a String (sent as UTF-8), bytes, or null. [cookies] are
  /// `Set-Cookie` values, like `id=7; Path=/; HttpOnly`: a header each, which
  /// [headers] can't hold.
  ObjectResponse(Object? body, {this.status = 200, Map<String, String>? headers, List<String> cookies = const []})
      : headers = {...?headers},
        cookies = [...cookies],
        bytes = switch (body) {
          null => Uint8List(0),
          String s => Uint8List.fromList(utf8.encode(s)),
          List<int> b => Uint8List.fromList(b),
          _ => throw ArgumentError.value(body, 'body', 'use a String, bytes or ObjectResponse.json'),
        };

  ObjectResponse.json(Object? value, {int status = 200, Map<String, String>? headers, List<String> cookies = const []})
      : this(jsonEncode(value), status: status, headers: {'content-type': 'application/json', ...?headers}, cookies: cookies);

  final int status;
  final Map<String, String> headers;
  final List<String> cookies;
  final Uint8List bytes;

  String get text => utf8.decode(bytes);
  Object? get json => bytes.isEmpty ? null : jsonDecode(text);
}

/// The object could not be reached or failed. [status] is like HTTP's: 403
/// a binding the settings don't declare, 413 a body over 10 MB, 429 the
/// app's writes for the month are used up, 503 try again (for a request
/// that may have run already, the message says so).
class DurableObjectException implements Exception {
  DurableObjectException(this.status, this.message);
  final int status;
  final String message;

  @override
  String toString() => 'DurableObjectException($status): $message';
}

/// The objects declared in the app's settings:
///
/// ```toml
/// [[durable_objects]]
/// binding = "COUNTERS"
/// ```
///
/// ```dart
/// final counters = DurableObjectNamespace('COUNTERS');
/// final res = await counters.getByName('room-1').fetch('/inc', method: 'POST');
/// ```
class DurableObjectNamespace {
  DurableObjectNamespace(this.binding);

  final String binding;

  /// The object with this name: the same name reaches the same object from
  /// every node, now and later.
  DurableObjectStub getByName(String name) {
    if (name.isEmpty || utf8.encode(name).length > 1024) {
      throw ArgumentError.value(name, 'name', 'must be 1 to 1024 bytes');
    }
    // In a URL these mean "this folder" and "the one above".
    if (name == '.' || name == '..') throw ArgumentError.value(name, 'name', 'can\'t be "." or ".."');
    return DurableObjectStub._(binding, name: name);
  }

  /// The object with this id (from [newUniqueId]).
  DurableObjectStub get(String id) {
    if (!RegExp(r'^[0-9a-f]{64}$').hasMatch(id)) {
      throw ArgumentError.value(id, 'id', 'must be 64 lower-case hex digits');
    }
    return DurableObjectStub._(binding, id: id);
  }

  /// A new random id, for an object nobody else can guess. Keep it to reach
  /// the object again.
  String newUniqueId() {
    final r = Random.secure();
    return List.generate(32, (_) => r.nextInt(256).toRadixString(16).padLeft(2, '0')).join();
  }
}

/// A handle to one object.
class DurableObjectStub {
  DurableObjectStub._(this.binding, {this.name, this.id});

  final String binding;
  final String? name;
  final String? id;

  /// Hands the WebSocket being opened on the current request to this
  /// object: answer that request with these headers (any status, e.g.
  /// `Response(200, headers: stub.webSocketHandoff())`). The node then asks
  /// the object, which accepts it with [DurableObjectState.acceptWebSocket]
  /// and holds it from then on, even while the app sleeps. Needs DOD: run
  /// locally, there's no node to hold the socket. [protocol]: the
  /// subprotocol to speak, one the client offered, unless the object picks
  /// one itself.
  Map<String, String> webSocketHandoff({String? protocol}) => {
        'x-dod-websocket': binding,
        if (name != null) 'x-dod-websocket-name': Uri.encodeComponent(name!) else 'x-dod-websocket-id': id!,
        if (protocol != null) 'sec-websocket-protocol': protocol,
      };

  /// Sends a request to the object, wherever it runs. [body] is a String,
  /// a `Uint8List` (raw bytes), or anything `jsonEncode` accepts, lists
  /// included (sent as JSON). `..` in [path] stays within the object.
  Future<ObjectResponse> fetch(String path, {String method = 'GET', Map<String, String>? headers, Object? body}) {
    // Resolved on its own first: a `..` from a visitor must not climb out of
    // this object's address into another's.
    final at = Uri.parse('http://object${path.startsWith('/') ? '' : '/'}$path');
    path = at.hasQuery ? '${at.path}?${at.query}' : at.path;
    final (bytes, type) = switch (body) {
      null => (const <int>[], null),
      String s => (utf8.encode(s), 'text/plain; charset=utf-8'),
      Uint8List b => (b, 'application/octet-stream'),
      _ => (utf8.encode(jsonEncode(body)), 'application/json'),
    };
    final h = {if (type != null) 'content-type': type, ...?headers};
    return _Runtime.current.call(this, method, path, h, bytes);
  }
}

/// Registers the classes the app's objects run. Call it when the app starts,
/// before serving, once per binding in the app's settings.
///
/// ```dart
/// void main() async {
///   DurableObjects.register('COUNTERS', Counter.new);
///   // ...then start your server as usual
/// }
/// ```
abstract final class DurableObjects {
  static final Map<String, DurableObjectFactory> _classes = {};

  static void register(String binding, DurableObjectFactory create) {
    _classes[binding] = create;
    _Runtime.current.registered();
  }
}

/// Starts listening for what the node sends (cron runs, queue messages), if a node runs this
/// app; false if none does.
bool serveNodeEvents() {
  if (!_onNode) return false;
  _Runtime.current.registered();
  return true;
}

/// Asks the node something on the app's platform socket: its status and
/// body. Only when a node runs this app.
Future<(int, String)> askNode(String method, String path, {List<int> body = const [], bool idempotent = true}) async {
  final (status, _, answer) =
      await (_Runtime.current as _NodeRuntime)._send(method, Uri.parse('http://localhost$path'), const {}, body, idempotent: idempotent);
  return (status, utf8.decode(answer, allowMalformed: true));
}

/// Whether a node runs this app.
bool get onNode => _onNode;

bool get _onNode =>
    (Platform.environment['DOD_PLATFORM_SOCKET'] ?? '').isNotEmpty && (Platform.environment['DOD_OBJECT_SOCKET'] ?? '').isNotEmpty;

/// Where objects run: the node (on DOD), or this process (`dart run`, tests).
abstract class _Runtime {
  static final _Runtime current = () {
    if (_onNode) {
      return _NodeRuntime(Platform.environment['DOD_PLATFORM_SOCKET']!, Platform.environment['DOD_OBJECT_SOCKET']!);
    }
    stderr.writeln('dod_platform: not run by DOD, so durable objects run in this process with '
        'storage in memory (fine for local development)');
    return _LocalRuntime();
  }();

  void registered();

  Future<ObjectResponse> call(DurableObjectStub stub, String method, String path, Map<String, String> headers, List<int> body);
}

/// One activation of one object.
class _Live {
  _Live(this.epoch, this.object);
  final String epoch;
  final DurableObject object;
}

Future<ObjectResponse> _run(_Live live, ObjectRequest request) async {
  final state = live.object.state;
  await state._open();
  var response = await live.object.fetch(request);
  // The output gate: nothing leaves before the writes it may reveal are saved.
  await live.object.storage.sync();
  await state._drainSockets();
  final accepted = response.headers['x-dod-ws-accept'] == '1' ? state._sockets[response.headers['x-dod-ws-id']] : null;
  if (accepted != null) {
    // What it sent the new socket travels with the acceptance.
    response = ObjectResponse(jsonEncode(accepted._early), headers: response.headers, cookies: response.cookies);
    accepted._early.clear();
    accepted._confirmed = true;
  }
  return response;
}

/// Runs an event handler (a socket message or close, an alarm) like a
/// request: after the input gate, answered once its writes and messages
/// are out.
Future<void> _event(_Live live, FutureOr<void> Function(DurableObject o) handler) async {
  await live.object.state._open();
  await handler(live.object);
  await live.object.storage.sync();
  await live.object.state._drainSockets();
}

/// Delivers a node event to the object.
Future<void> _dispatch(_Live live, String event, Map<String, String> h, Uint8List body) async {
  final state = live.object.state;
  HibernatableWebSocket socket(String id) =>
      state._sockets[id] ?? (state._sockets[id] = HibernatableWebSocket._(state, id, const [], 'null'));
  switch (event) {
    case 'ws-message':
      final ws = socket(h['x-dod-ws-id'] ?? '');
      final Object message = h['x-dod-ws-binary'] == '1' ? body : utf8.decode(body, allowMalformed: true);
      await _event(live, (o) => o.webSocketMessage(ws, message));
    case 'ws-close':
      final id = h['x-dod-ws-id'] ?? '';
      final ws = socket(id);
      state._sockets.remove(id);
      final code = int.tryParse(h['x-dod-ws-code'] ?? '') ?? 1005;
      await _event(live, (o) => o.webSocketClose(ws, code, utf8.decode(body, allowMalformed: true)));
    case 'alarm':
      final at = state.storage._alarm;
      await _event(live, (o) => o.alarm(AlarmInfo(int.tryParse(h['x-dod-alarm-retry'] ?? '') ?? 0)));
      // The node clears it unless the handler set another; mirror that.
      if (state.storage._alarm == at) state.storage._alarm = null;
    default:
      throw DurableObjectException(400, 'unknown event $event');
  }
}

/// In this process: for local runs and tests.
class _LocalRuntime extends _Runtime {
  final Map<String, Future<_Live>> _live = {};

  @override
  void registered() {}

  @override
  Future<ObjectResponse> call(DurableObjectStub stub, String method, String path, Map<String, String> headers, List<int> body) async {
    final create = DurableObjects._classes[stub.binding];
    if (create == null) {
      throw DurableObjectException(403, 'no class registered for ${stub.binding}: call DurableObjects.register');
    }
    final id = stub.id ?? _localId(stub.binding, stub.name!);
    final live = await (_live['${stub.binding}/$id'] ??= Future(() {
      final storage = DurableObjectStorage._({}, null);
      final state = DurableObjectState._(stub.binding, id, stub.name, storage);
      final live = _Live('local', create(state));
      Timer? timer;
      // Alarms in this process: a timer.
      storage._onAlarm = (at) {
        timer?.cancel();
        timer = Timer(Duration(milliseconds: max(0, at - DateTime.now().millisecondsSinceEpoch)), () async {
          if (storage._alarm != at) return;
          try {
            await _dispatch(live, 'alarm', const {}, Uint8List(0));
          } catch (e) {
            stderr.writeln('dod_platform: alarm of ${stub.binding} $id failed: $e');
          }
        });
      };
      return live;
    }));
    return _run(live, ObjectRequest(method, Uri.parse(path), headers: headers, body: body));
  }

  /// Not the node's id (that needs SHA-256), but stable within the process.
  static String _localId(String binding, String name) =>
      utf8.encode('$binding\u0000$name').fold(17, (h, b) => (h * 31 + b) & 0x7fffffff).toRadixString(16).padLeft(64, '0');
}

/// On a node: requests travel through it, objects run on the app's object
/// socket, storage is the node's.
class _NodeRuntime extends _Runtime {
  _NodeRuntime(String platform, this._objectSocket) {
    final address = InternetAddress(platform, type: InternetAddressType.unix);
    _client
      ..idleTimeout = const Duration(seconds: 15)
      ..connectionFactory = (uri, proxyHost, proxyPort) => Socket.startConnect(address, 0);
  }

  final String _objectSocket;
  final HttpClient _client = HttpClient();
  final Map<String, Future<_Live>> _live = {};
  bool _serving = false;

  /// [idempotent]: retried once if the connection broke (a kept connection
  /// the node had already closed). Fine for loads and saves (a save sets
  /// values, so twice is the same as once); a socket message could, rarely,
  /// go out twice. Object calls are never retried: they could run twice.
  Future<(int, Map<String, String>, Uint8List)> _send(String method, Uri uri, Map<String, String> headers, List<int> body,
      {bool idempotent = false}) async {
    try {
      return await _sendOnce(method, uri, headers, body);
    } on IOException {
      if (!idempotent) rethrow;
      return _sendOnce(method, uri, headers, body);
    }
  }

  /// The answer's `Set-Cookie` headers go to [cookies] if it's given.
  Future<(int, Map<String, String>, Uint8List)> _sendOnce(String method, Uri uri, Map<String, String> headers, List<int> body,
      {List<String>? cookies}) async {
    final req = await _client.openUrl(method, uri);
    headers.forEach(req.headers.set);
    req.contentLength = body.length;
    req.add(body);
    final res = await req.close();
    final out = BytesBuilder(copy: false);
    await for (final chunk in res) {
      out.add(chunk);
    }
    final h = <String, String>{};
    res.headers.forEach((k, v) {
      if (k == 'set-cookie' && cookies != null) {
        cookies.addAll(v);
      } else {
        h[k] = v.join(', ');
      }
    });
    return (res.statusCode, h, out.takeBytes());
  }

  static DurableObjectException _error(int status, Uint8List body) {
    var message = utf8.decode(body, allowMalformed: true);
    try {
      message = (jsonDecode(message) as Map)['error'] as String;
    } catch (_) {}
    return DurableObjectException(status, message);
  }

  @override
  Future<ObjectResponse> call(DurableObjectStub stub, String method, String path, Map<String, String> headers, List<int> body) async {
    final who = stub.name != null ? 'name/${Uri.encodeComponent(stub.name!)}' : 'id/${stub.id}';
    final uri = Uri.parse('http://localhost/do/${stub.binding}/$who$path');
    final cookies = <String>[];
    final (status, h, bytes) = await _sendOnce(method, uri, headers, body, cookies: cookies);
    if (h.containsKey('x-dod-error')) throw _error(status, bytes);
    return ObjectResponse(bytes, status: status, headers: h, cookies: cookies);
  }

  @override
  void registered() {
    if (_serving) return;
    _serving = true;
    unawaited(_serve());
  }

  Future<void> _serve() async {
    final file = File(_objectSocket);
    if (file.existsSync()) file.deleteSync();
    final server = await HttpServer.bind(InternetAddress(_objectSocket, type: InternetAddressType.unix), 0);
    await for (final r in server) {
      unawaited(_handle(r));
    }
  }

  Uri _storage(String binding, String id, String epoch) =>
      Uri.parse('http://localhost/objects/$binding/$id/storage?epoch=$epoch');

  Future<_Live> _activate(String binding, String id, String? name, String epoch) async {
    final create = DurableObjects._classes[binding];
    if (create == null) {
      throw DurableObjectException(501, 'no class registered for $binding: call DurableObjects.register(\'$binding\', ...)');
    }
    final (status, _, bytes) = await _send('GET', _storage(binding, id, epoch), const {}, const [], idempotent: true);
    if (status != 200) throw _error(status, bytes);
    final loaded = jsonDecode(utf8.decode(bytes)) as Map;
    final entries = loaded['entries'] as List;
    final data = {for (final e in entries) (e as List)[0] as String: e[1] as String};
    Future<void> save(List<List<String>> ops) async {
      final body = utf8.encode(jsonEncode({'ops': ops}));
      final (status, _, bytes) =
          await _send('POST', _storage(binding, id, epoch), {'content-type': 'application/json'}, body, idempotent: true);
      if (status != 204) throw _error(status, bytes);
    }

    final storage = DurableObjectStorage._(data, save).._alarm = loaded['alarm'] as int?;
    final state = DurableObjectState._(binding, id, name, storage);
    for (final s in (loaded['sockets'] as List? ?? const [])) {
      final m = s as Map;
      state._sockets[m['id'] as String] =
          HibernatableWebSocket._(state, m['id'] as String, List<String>.from(m['tags'] as List), m['attachment'] as String);
    }
    state._sendSockets = (cmds) async {
      final uri = Uri.parse('http://localhost/objects/$binding/$id/sockets?epoch=$epoch');
      final (status, _, bytes) =
          await _send('POST', uri, {'content-type': 'application/json'}, utf8.encode(jsonEncode(cmds)), idempotent: true);
      if (status != 204) throw _error(status, bytes);
    };
    return _Live(epoch, create(state));
  }

  Future<void> _handle(HttpRequest r) async {
    final res = r.response;
    void fail(int status, String message) {
      res
        ..statusCode = status
        ..headers.set('content-type', 'application/json')
        ..headers.set('x-dod-error', '1')
        ..write(jsonEncode({'error': message}));
    }

    try {
      if (r.headers.value('x-dod-event') == 'cron') return await handleCron(r);
      if (r.headers.value('x-dod-event') == 'queue') return await handleQueue(r);
      final binding = r.headers.value('x-dod-object-binding') ?? '';
      final id = r.headers.value('x-dod-object-id') ?? '';
      final epoch = r.headers.value('x-dod-object-epoch') ?? '';
      final rawName = r.headers.value('x-dod-object-name');
      final name = rawName == null ? null : Uri.decodeComponent(rawName);
      final key = '$binding/$id';

      // A new activation (the object moved, or this is its first request
      // here) replaces the old instance and its in-memory state.
      // Requests that waited for the same one look again after it: only the
      // first starts the next, or the object would run twice.
      var pending = _live[key];
      while (pending != null) {
        final live = await pending.then<_Live?>((l) => l, onError: (_) => null);
        if (live != null && live.epoch == epoch) break;
        if (identical(_live[key], pending)) {
          pending = null;
        } else {
          pending = _live[key];
        }
      }
      pending ??= _live[key] = _activate(binding, id, name, epoch);
      final _Live live;
      try {
        live = await pending;
      } catch (e) {
        if (identical(_live[key], pending)) _live.remove(key);
        rethrow;
      }

      final body = BytesBuilder(copy: false);
      await for (final chunk in r) {
        body.add(chunk);
      }
      final headers = <String, String>{};
      final node = <String, String>{};
      r.headers.forEach((k, v) {
        (k.startsWith('x-dod-') ? node : headers)[k] = v.join(', ');
      });
      final event = node['x-dod-event'];
      final ObjectResponse out;
      try {
        if (event != null) {
          await _dispatch(live, event, node, body.takeBytes());
          out = ObjectResponse(null, status: 200);
        } else {
          final ws = node['x-dod-ws-request'] == '1';
          out = await _run(live, ObjectRequest(r.method, r.uri, headers: headers, body: body.takeBytes(), isWebSocket: ws));
        }
      } catch (e) {
        // A failed request, or storage that failed (moved, limit, bucket):
        // its memory may hold writes that weren't saved, so this instance
        // is done; the next request starts it again from its storage.
        if (identical(_live[key], pending)) _live.remove(key);
        if (e is DurableObjectException) {
          fail(e.status == 409 ? 503 : e.status, e.status == 409 ? 'the object moved; try again' : e.message);
        } else {
          fail(500, 'the object failed: $e');
        }
        return;
      }
      res.statusCode = out.status;
      out.headers.forEach(res.headers.set);
      for (final c in out.cookies) {
        res.headers.add('set-cookie', c);
      }
      res.add(out.bytes);
    } on DurableObjectException catch (e) {
      fail(e.status, e.message);
    } catch (e) {
      fail(500, 'the object failed: $e');
    } finally {
      await res.close();
    }
  }
}
