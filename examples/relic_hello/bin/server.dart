// A Relic app on the runtime. Only the last line differs from a plain Relic
// app: instead of app.serve(), which opens a TCP port, it runs on the server
// the runtime expects (bindApp), the app's private Unix socket.
//
// Relic is the web server inside Serverpod. Serverpod calls serve() itself,
// so a Serverpod app needs `listen = "port"` instead (see serverpod_hello).
import 'dart:convert';

import 'package:relic/relic.dart';
import 'package:runtime_sdk/runtime_sdk.dart' show bindApp;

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

Future<void> main() async {
  final app = RelicApp()
    ..use('/', poweredBy())
    ..get('/', (req) => Response.ok(body: Body.fromString('hello from relic\n')))
    ..get('/users/:id', (req) => json({
          'id': req.rawPathParameters[#id],
          'query': req.url.queryParameters,
        }))
    ..post('/echo', (req) async => Response.ok(body: Body.fromString(await req.readAsString())));

  await app.run(() async => IOAdapter(await bindApp()));
}
