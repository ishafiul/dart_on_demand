import 'dart:convert';

import 'package:runtime_sdk/runtime_sdk.dart' show bindApp;
import 'package:shelf/shelf.dart';
import 'package:shelf/shelf_io.dart' as shelf_io;
import 'package:shelf_router/shelf_router.dart';

Future<void> main() async {
  final router = Router()
    ..get('/', (Request r) => Response.ok('hello\n'))
    ..get('/users/<id>', (Request r, String id) => json({'id': id}));

  final handler = const Pipeline().addMiddleware(logRequests()).addHandler(router.call);
  // On the server it listens where the app is given its requests, and on this
  // machine at PORT or 8081.
  shelf_io.serveRequests(await bindApp(), handler);
}

Response json(Object data) => Response.ok(jsonEncode(data), headers: {'content-type': 'application/json'});
