/// Minimal SDK for apps run by the runtime.
///
/// The runtime sets APP_SOCKET to a Unix socket path. The app serves HTTP/1.1 on it.
/// Without APP_SOCKET (local debugging), it listens on PORT or 8081.
///
/// Use [serveApp] for a plain handler, or [bindApp] to get the server and
/// hand it to a framework such as Shelf.
///
/// HTTP is served by rust_http (Rust owns the sockets and parses HTTP). Snapshots
/// built with `dart compile aot-snapshot` load its native library from
/// RUST_HTTP_LIB, which run.sh sets.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:rust_http/rust_http.dart';

class Request {
  Request._(this.method, this.uri, this.headers, this._raw);

  final String method;
  final Uri uri;

  /// Lower-cased header names. Multiple values are joined with ", ".
  final Map<String, String> headers;
  final HttpRequest _raw;

  Uint8List? _body;

  /// Full request body.
  Future<Uint8List> bytes() async {
    if (_body != null) return _body!;
    final b = BytesBuilder(copy: false);
    await for (final chunk in _raw) {
      b.add(chunk);
    }
    return _body = b.takeBytes();
  }

  Future<String> text() async => utf8.decode(await bytes());
}

class Response {
  /// [cookies] are `Set-Cookie` values, like `id=7; Path=/; HttpOnly`: a
  /// header each, which [headers] can't hold.
  Response(this.status, {Object? body, Map<String, String>? headers, List<String> cookies = const []})
      : headers = {...?headers},
        cookies = [...cookies],
        body = _encode(body);

  Response.ok(Object? body, {Map<String, String>? headers, List<String> cookies = const []})
      : this(200, body: body, headers: headers, cookies: cookies);

  Response.notFound([Object? body = 'Not Found'])
      : this(404, body: body);

  factory Response.json(Object? data, {int status = 200}) => Response(status,
      body: jsonEncode(data),
      headers: {'content-type': 'application/json; charset=utf-8'});

  final int status;
  final Map<String, String> headers;
  final List<String> cookies;
  final List<int> body;

  static List<int> _encode(Object? body) => switch (body) {
        null => const [],
        List<int> b => b,
        String s => utf8.encode(s),
        _ => utf8.encode(body.toString()),
      };
}

typedef Handler = FutureOr<Response> Function(Request request);

/// Binds the app's HTTP server where the runtime expects it: the Unix socket
/// in `APP_SOCKET`, or `127.0.0.1:PORT` (default 8081) when run on its own.
///
/// The server is a `dart:io` [HttpServer] (backed by rust_http), so any
/// framework that serves a `Stream<HttpRequest>` can use it, e.g. Shelf:
///
/// ```dart
/// shelf_io.serveRequests(await bindApp(), handler);
/// ```
///
/// On SIGTERM or SIGINT (the runtime stops idle apps with SIGTERM) it stops
/// accepting, lets in-flight requests finish, and exits, unless
/// [exitOnSignal] is false.
Future<HttpServer> bindApp({bool exitOnSignal = true}) async {
  final socketPath = Platform.environment['APP_SOCKET'];
  final HttpServer server;
  if (socketPath != null && socketPath.isNotEmpty) {
    final f = File(socketPath);
    if (f.existsSync()) f.deleteSync();
    server = await RustHttpServer.bind(0,
        address: InternetAddress(socketPath, type: InternetAddressType.unix));
  } else {
    final port = int.tryParse(Platform.environment['PORT'] ?? '') ?? 8081;
    server = await RustHttpServer.bind(port, address: InternetAddress.loopbackIPv4);
    stdout.writeln('listening on http://127.0.0.1:$port');
  }

  if (exitOnSignal) {
    var closing = false;
    Future<void> shutdown(ProcessSignal sig) async {
      if (closing) return;
      closing = true;
      // The runtime waits for requests in flight before it sends SIGTERM, so
      // don't let a close that never finishes keep the process alive.
      await server.close().timeout(const Duration(seconds: 3), onTimeout: () {});
      exit(0);
    }

    ProcessSignal.sigterm.watch().listen(shutdown);
    ProcessSignal.sigint.watch().listen(shutdown);
  }
  return server;
}

/// Serves [handler] on the app's server (see [bindApp]).
Future<void> serveApp(Handler handler) async {
  await for (final raw in await bindApp()) {
    unawaited(_handle(raw, handler));
  }
}

Future<void> _handle(HttpRequest raw, Handler handler) async {
  final headers = <String, String>{};
  raw.headers.forEach((name, values) => headers[name] = values.join(', '));
  final req = Request._(raw.method, raw.uri, headers, raw);
  Response res;
  try {
    res = await handler(req);
  } catch (e, st) {
    stderr.writeln('handler error: $e\n$st');
    res = Response(500, body: 'Internal Server Error');
  }
  final out = raw.response..statusCode = res.status;
  res.headers.forEach(out.headers.set);
  for (final c in res.cookies) {
    out.headers.add('set-cookie', c);
  }
  out.contentLength = res.body.length;
  out.add(res.body);
  await out.close();
}
