// Benchmark fixture: a shelf_router router on the server the runtime expects
// (bindApp). Same routes and bodies as the rust_http and relic fixtures.
import 'dart:convert';

import 'package:runtime_sdk/runtime_sdk.dart' show bindApp;
import 'package:shelf/shelf.dart';
import 'package:shelf/shelf_io.dart' as shelf_io;
import 'package:shelf_router/shelf_router.dart';

Future<void> main() async {
  final router = Router()
    ..get('/plaintext', (Request r) => Response.ok('Hello, World!'))
    ..get('/json', (Request r) => Response.ok(
          jsonEncode({'message': 'Hello, World!'}),
          headers: {'content-type': 'application/json'},
        ));

  shelf_io.serveRequests(await bindApp(), router.call);
}
