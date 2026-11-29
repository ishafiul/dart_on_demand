// A Relic app on the runtime with no runtime SDK: plain dart:io serves the
// runtime's private Unix socket (APP_SOCKET). Run alone, it listens on PORT.
// No settings file needed. (See relic_hello for the same app on the SDK.)
import 'dart:convert';
import 'dart:io';

import 'package:relic/relic.dart';

/// Adds a header to every response.
Middleware poweredBy() => (next) => (req) async {
      final result = await next(req);
      if (result is! Response) return result;
      return result.copyWith(
        headers: result.headers.transform((h) => h['x-powered-by'] = ['relic']),
      );
    };

Response json(Object value) =>
    Response.ok(body: Body.fromString(jsonEncode(value), mimeType: MimeType.json));

/// The runtime's socket, or 127.0.0.1:$PORT when run alone.
Future<HttpServer> bind() async {
  final socket = Platform.environment['APP_SOCKET'];
  if (socket != null && socket.isNotEmpty) {
    final f = File(socket);
    if (f.existsSync()) f.deleteSync();
    return HttpServer.bind(InternetAddress(socket, type: InternetAddressType.unix), 0);
  }
  final port = int.tryParse(Platform.environment['PORT'] ?? '') ?? 8080;
  stdout.writeln('listening on http://127.0.0.1:$port');
  return HttpServer.bind(InternetAddress.loopbackIPv4, port);
}

Future<void> main() async {
  final app = RelicApp()
    ..use('/', poweredBy())
    ..get('/', (req) => Response.ok(body: Body.fromString('hello from relic, no SDK\n')))
    ..get('/users/:id', (req) => json({
          'id': req.rawPathParameters[#id],
          'query': req.url.queryParameters,
        }))
    ..post('/echo', (req) async => Response.ok(body: Body.fromString(await req.readAsString())))
    ..get('/slow', (req) async {
      // For trying clean stops: answers after ?ms= milliseconds.
      final ms = int.tryParse(req.url.queryParameters['ms'] ?? '') ?? 1000;
      await Future<void>.delayed(Duration(milliseconds: ms));
      return Response.ok(body: Body.fromString('done after ${ms}ms\n'));
    });

  final server = await bind();
  await app.run(() => IOAdapter(server));

  // The runtime stops idle apps with SIGTERM: finish requests in flight, exit.
  for (final signal in [ProcessSignal.sigterm, ProcessSignal.sigint]) {
    signal.watch().first.then((_) async {
      await app.close();
      exit(0);
    });
  }
}
