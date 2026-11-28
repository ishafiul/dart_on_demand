/// Minimal SDK for apps run by the runtime.
///
/// The runtime sets APP_SOCKET to a Unix socket path. The app serves HTTP/1.1 on it.
/// Without APP_SOCKET (local debugging), it listens on PORT or 8081.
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
  Response(this.status, {Object? body, Map<String, String>? headers})
      : headers = {...?headers},
        body = _encode(body);

  Response.ok(Object? body, {Map<String, String>? headers})
      : this(200, body: body, headers: headers);

  Response.notFound([Object? body = 'Not Found'])
      : this(404, body: body);

  factory Response.json(Object? data, {int status = 200}) => Response(status,
      body: jsonEncode(data),
      headers: {'content-type': 'application/json; charset=utf-8'});

  final int status;
  final Map<String, String> headers;
  final List<int> body;

  static List<int> _encode(Object? body) => switch (body) {
        null => const [],
        List<int> b => b,
        String s => utf8.encode(s),
        _ => utf8.encode(body.toString()),
      };
}

typedef Handler = FutureOr<Response> Function(Request request);

Future<void> serveApp(Handler handler) async {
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

  var closing = false;
  Future<void> shutdown(ProcessSignal sig) async {
    if (closing) return;
    closing = true;
    // Finish in-flight requests, refuse new ones.
    await server.close();
    exit(0);
  }

  ProcessSignal.sigterm.watch().listen(shutdown);
  ProcessSignal.sigint.watch().listen(shutdown);

  await for (final raw in server) {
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
  out.contentLength = res.body.length;
  out.add(res.body);
  await out.close();
}
