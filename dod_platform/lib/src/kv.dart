import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

/// A key-value store declared in the app's settings:
///
/// ```toml
/// [[kv]]
/// binding = "CACHE"
/// ```
///
/// Keys are strings of 1 to 512 bytes (UTF-8); values are up to 1 MB.
/// Writes are durable once the future completes: stored in the bucket, not
/// only on one machine. Values can expire ([ttl], at least 1 second). Each
/// app sees only its own data.
///
/// One node answers for each store, so a read sees every earlier write,
/// whichever node the app runs on. Two requests that read, change and write
/// the same key can overwrite each other: use it for caches, sessions and
/// settings, not for counters that must be exact.
class Kv {
  /// The store named [binding] in the app's settings.
  factory Kv(String binding) => Kv._(binding, _Backend.current);

  /// A store kept in this process's memory, whatever the environment: for
  /// tests.
  factory Kv.inMemory(String binding) => Kv._(binding, _MemoryBackend());

  Kv._(this.binding, this._backend);

  /// Its name in the app's settings.
  final String binding;
  final _Backend _backend;

  /// The value of [key] as text (UTF-8), or null if there is none.
  Future<String?> get(String key) async {
    final bytes = await getBytes(key);
    return bytes == null ? null : utf8.decode(bytes);
  }

  /// The value of [key] as bytes, or null if there is none.
  Future<Uint8List?> getBytes(String key) => _backend.get(binding, _check(key));

  /// The value of [key] decoded from JSON, or null if there is none.
  Future<Object?> getJson(String key) async {
    final text = await get(key);
    return text == null ? null : jsonDecode(text);
  }

  /// Sets [key] to [value] (UTF-8). With [ttl], it expires after that long.
  Future<void> put(String key, String value, {Duration? ttl}) =>
      putBytes(key, utf8.encode(value), ttl: ttl);

  /// Sets [key] to [value]. With [ttl], it expires after that long.
  Future<void> putBytes(String key, List<int> value, {Duration? ttl}) {
    if (value.length > maxValueBytes) {
      throw KvException(413, 'value is ${value.length} bytes, over the $maxValueBytes byte limit');
    }
    if (ttl != null && ttl <= Duration.zero) {
      throw ArgumentError.value(ttl, 'ttl', 'must be positive');
    }
    return _backend.put(binding, _check(key), value, ttl);
  }

  /// Sets [key] to [value] encoded as JSON.
  Future<void> putJson(String key, Object? value, {Duration? ttl}) =>
      put(key, jsonEncode(value), ttl: ttl);

  /// Removes [key]. Removing a key that isn't there is fine.
  Future<void> delete(String key) => _backend.delete(binding, _check(key));

  /// Keys starting with [prefix], in order, up to [limit] (at most 1000) at a
  /// time. Pass the page's [KvPage.cursor] to get the next one.
  Future<KvPage> list({String prefix = '', String? cursor, int? limit}) =>
      _backend.list(binding, prefix, cursor, limit);

  /// Every key starting with [prefix], page by page.
  Stream<KvKey> keys({String prefix = ''}) async* {
    String? cursor;
    do {
      final page = await list(prefix: prefix, cursor: cursor);
      yield* Stream.fromIterable(page.keys);
      cursor = page.cursor;
    } while (cursor != null);
  }

  static const maxKeyBytes = 512;
  static const maxValueBytes = 1 << 20;

  static String _check(String key) {
    final n = utf8.encode(key).length;
    if (n == 0) throw ArgumentError.value(key, 'key', 'must not be empty');
    // In a URL these mean "this folder" and "the one above".
    if (key == '.' || key == '..') throw ArgumentError.value(key, 'key', 'can\'t be "." or ".."');
    if (n > maxKeyBytes) {
      throw ArgumentError.value(key, 'key', 'is $n bytes, over the $maxKeyBytes byte limit');
    }
    return key;
  }
}

/// One key in a list.
class KvKey {
  KvKey(this.name, this.expiresAt);
  final String name;

  /// When it expires; null if it doesn't.
  final DateTime? expiresAt;

  @override
  String toString() => expiresAt == null ? name : '$name (expires $expiresAt)';
}

/// A page of keys.
class KvPage {
  KvPage(this.keys, this.cursor);
  final List<KvKey> keys;

  /// Where the next page starts; null on the last page.
  final String? cursor;
}

/// The store refused a request. [status] is its HTTP status: 400 a bad key or
/// value, 403 a binding the app's settings don't declare, 413 a value over
/// the limit, 429 the app used its writes for the month (30,000 by default;
/// reads still work), 503 the store can't be reached right now (its node is
/// being replaced, or the bucket is down): try again. For a write, 503 can
/// also mean it reached a node that stopped answering, so it may or may not
/// have been saved.
class KvException implements Exception {
  KvException(this.status, this.message);
  final int status;
  final String message;

  @override
  String toString() => 'KvException($status): $message';
}

abstract class _Backend {
  /// The node's socket when run by DOD, else memory.
  static final _Backend current = () {
    final socket = Platform.environment['DOD_PLATFORM_SOCKET'];
    if (socket != null && socket.isNotEmpty) return _SocketBackend(socket);
    stderr.writeln('dod_platform: DOD_PLATFORM_SOCKET is not set, so Kv keeps data '
        'in memory (fine for local development; on DOD it is stored by the node)');
    return _MemoryBackend();
  }();

  Future<Uint8List?> get(String binding, String key);
  Future<void> put(String binding, String key, List<int> value, Duration? ttl);
  Future<void> delete(String binding, String key);
  Future<KvPage> list(String binding, String prefix, String? cursor, int? limit);
}

/// HTTP on the node's Unix socket.
class _SocketBackend extends _Backend {
  _SocketBackend(String path) {
    final address = InternetAddress(path, type: InternetAddressType.unix);
    _client
      ..idleTimeout = const Duration(seconds: 15)
      ..connectionFactory = (uri, proxyHost, proxyPort) => Socket.startConnect(address, 0);
  }

  final HttpClient _client = HttpClient();

  Uri _key(String binding, String key) =>
      Uri.parse('http://localhost/kv/${Uri.encodeComponent(binding)}/${Uri.encodeComponent(key)}');

  Future<(int, Uint8List)> _send(String method, Uri uri, [List<int>? body]) async {
    final req = await _client.openUrl(method, uri);
    if (body != null) {
      req.contentLength = body.length;
      req.add(body);
    }
    final res = await req.close();
    final builder = BytesBuilder(copy: false);
    await for (final chunk in res) {
      builder.add(chunk);
    }
    final bytes = builder.takeBytes();
    if (res.statusCode >= 400 && res.statusCode != 404) {
      var message = utf8.decode(bytes, allowMalformed: true);
      try {
        message = (jsonDecode(message) as Map)['error'] as String;
      } catch (_) {}
      throw KvException(res.statusCode, message);
    }
    return (res.statusCode, bytes);
  }

  @override
  Future<Uint8List?> get(String binding, String key) async {
    final (status, bytes) = await _send('GET', _key(binding, key));
    return status == 404 ? null : bytes;
  }

  @override
  Future<void> put(String binding, String key, List<int> value, Duration? ttl) async {
    var uri = _key(binding, key);
    if (ttl != null) uri = uri.replace(queryParameters: {'ttl': '${ttl.inMilliseconds / 1000}'});
    await _send('PUT', uri, value);
  }

  @override
  Future<void> delete(String binding, String key) => _send('DELETE', _key(binding, key));

  @override
  Future<KvPage> list(String binding, String prefix, String? cursor, int? limit) async {
    final uri = Uri(scheme: 'http', host: 'localhost', path: '/kv/$binding', queryParameters: {
      if (prefix.isNotEmpty) 'prefix': prefix,
      if (cursor != null) 'cursor': cursor,
      if (limit != null) 'limit': '$limit',
    });
    final (_, bytes) = await _send('GET', uri);
    final json = jsonDecode(utf8.decode(bytes)) as Map<String, Object?>;
    return KvPage([
      for (final k in json['keys'] as List)
        KvKey(
          (k as Map)['name'] as String,
          k['expires_at'] == null ? null : DateTime.fromMillisecondsSinceEpoch(k['expires_at'] as int),
        ),
    ], json['cursor'] as String?);
  }
}

/// This process's memory: local development and tests.
class _MemoryBackend extends _Backend {
  final _data = <String, Map<String, (Uint8List, DateTime?)>>{};

  Map<String, (Uint8List, DateTime?)> _of(String binding) => _data.putIfAbsent(binding, () => {});

  (Uint8List, DateTime?)? _live(String binding, String key) {
    final e = _of(binding)[key];
    if (e == null) return null;
    if (e.$2 != null && !e.$2!.isAfter(DateTime.now())) {
      _of(binding).remove(key);
      return null;
    }
    return e;
  }

  @override
  Future<Uint8List?> get(String binding, String key) async => _live(binding, key)?.$1;

  @override
  Future<void> put(String binding, String key, List<int> value, Duration? ttl) async {
    if (ttl != null && ttl < const Duration(seconds: 1)) ttl = const Duration(seconds: 1);
    _of(binding)[key] = (Uint8List.fromList(value), ttl == null ? null : DateTime.now().add(ttl));
  }

  @override
  Future<void> delete(String binding, String key) async => _of(binding).remove(key);

  @override
  Future<KvPage> list(String binding, String prefix, String? cursor, int? limit) async {
    final max = (limit ?? 1000).clamp(1, 1000);
    final names = _of(binding).keys.where((k) => k.startsWith(prefix)).toList()..sort();
    final keys = <KvKey>[];
    for (final name in names) {
      if (cursor != null && name.compareTo(cursor) <= 0) continue;
      final e = _live(binding, name);
      if (e == null) continue;
      if (keys.length == max) return KvPage(keys, keys.last.name);
      keys.add(KvKey(name, e.$2));
    }
    return KvPage(keys, null);
  }
}
