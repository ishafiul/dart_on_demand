// A Shelf app on the runtime. Only the last line differs from a plain Shelf
// app: instead of shelf_io.serve(handler, address, port), it serves on the
// server the runtime expects (bindApp).
import 'dart:convert';

import 'package:runtime_sdk/runtime_sdk.dart' show bindApp;
import 'package:shelf/shelf.dart';
import 'package:shelf/shelf_io.dart' as shelf_io;
import 'package:shelf_router/shelf_router.dart';

Middleware poweredBy() => (inner) => (request) async {
      final response = await inner(request);
      return response.change(headers: {'x-powered-by': 'shelf'});
    };

Future<void> main() async {
  final router = Router()
    ..get('/', (Request r) => Response.ok('hello from shelf\n'))
    ..get('/users/<id>', (Request r, String id) => Response.ok(
          jsonEncode({'id': id, 'query': r.url.queryParameters}),
          headers: {'content-type': 'application/json'},
        ))
    ..post('/echo', (Request r) async => Response.ok(await r.readAsString()))
    ..get('/stream', (Request r) => Response.ok(
          Stream.fromIterable([for (var i = 1; i <= 3; i++) utf8.encode('chunk $i\n')]),
        ));

  final handler = const Pipeline().addMiddleware(poweredBy()).addHandler(router.call);
  shelf_io.serveRequests(await bindApp(), handler);
}
