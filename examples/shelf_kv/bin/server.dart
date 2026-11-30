// A shelf app that keeps state in the node's key-value store, so nothing is
// lost when the app stops after going idle. Run alone (`dart run`), the
// store lives in memory instead.
import 'dart:convert';
import 'dart:io';

import 'package:dod_platform/dod_platform.dart';
import 'package:shelf/shelf.dart';
import 'package:shelf/shelf_io.dart' as shelf_io;
import 'package:shelf_router/shelf_router.dart';

final notes = Kv('NOTES');
final cache = Kv('CACHE');

/// shelf_router passes path parameters still percent-encoded.
String _name(String raw) => Uri.decodeComponent(raw);

Response json(Object? body, {int status = 200}) =>
    Response(status, body: jsonEncode(body), headers: {'content-type': 'application/json'});

/// Something slow, cached for 10 seconds.
Future<Response> report(Request r) async {
  final hit = await cache.getJson('report');
  if (hit != null) return json({'cached': true, ...hit as Map<String, Object?>});
  await Future<void>.delayed(const Duration(milliseconds: 200)); // the slow part
  final fresh = {'made_at': DateTime.now().toUtc().toIso8601String()};
  await cache.putJson('report', fresh, ttl: const Duration(seconds: 10));
  return json({'cached': false, ...fresh});
}

/// The store's refusals (a value over 1 MB, the month's writes used up)
/// reach the client with their status instead of as a 500.
Middleware kvErrors() => (inner) => (request) async {
      try {
        return await inner(request);
      } on KvException catch (e) {
        return json({'error': e.message}, status: e.status);
      }
    };

Future<void> main() async {
  final router = Router()
    ..get('/', (Request r) => Response.ok('notes on the node\'s kv store: try /notes, /report\n'))
    ..get('/notes', (Request r) async {
      final page = await notes.list(prefix: r.url.queryParameters['prefix'] ?? '');
      return json([for (final k in page.keys) k.name]);
    })
    ..get('/notes/<name>', (Request r, String name) async {
      final text = await notes.get(_name(name));
      return text == null ? Response.notFound('no note ${_name(name)}\n') : Response.ok(text);
    })
    ..put('/notes/<name>', (Request r, String name) async {
      await notes.put(_name(name), await r.readAsString());
      return Response(204);
    })
    ..delete('/notes/<name>', (Request r, String name) async {
      await notes.delete(_name(name));
      return Response(204);
    })
    ..get('/report', report);

  final port = int.parse(Platform.environment['PORT'] ?? '8080');
  final handler = const Pipeline().addMiddleware(kvErrors()).addHandler(router.call);
  final server = await shelf_io.serve(handler, InternetAddress.loopbackIPv4, port);
  print('serving on ${server.address.address}:${server.port}');
}
