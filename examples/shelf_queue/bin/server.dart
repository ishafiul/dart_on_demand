// A shelf app that takes orders at once and handles them later (see app.toml).
// The node starts the app for waiting messages if it sleeps, and keeps it up
// until they are handled.
import 'dart:convert';
import 'dart:io';

import 'package:dod_platform/dod_platform.dart';
import 'package:shelf/shelf.dart';
import 'package:shelf/shelf_io.dart' as shelf_io;
import 'package:shelf_router/shelf_router.dart';

const orders = Queue('orders');
final status = Kv('ORDERS');

Future<void> main() async {
  Queues.on('orders', (message) async {
    final order = message.body as Map;
    await Future<void>.delayed(const Duration(seconds: 1)); // the slow part
    if (order['item'] == 'unicorn') throw StateError('out of unicorns');
    await status.put(message.id, 'shipped ${order['item']} (attempt ${message.attempt})');
  });

  // Orders that failed every attempt.
  Queues.on('failed', (message) async {
    final from = message.deadLetter!;
    await status.put(from.id, 'failed: ${from.error}');
  });

  final router = Router()
    ..post('/orders', (Request r) async {
      final body = jsonDecode(await r.readAsString());
      if (body is! Map || body['item'] is! String) return Response.badRequest(body: 'want {"item": "..."}\n');
      final id = await orders.send(body);
      return Response(202, body: '$id\n'); // saved: it will be handled
    })
    ..get('/orders/<id>', (Request r, String id) async => Response.ok('${await status.get(id) ?? 'waiting'}\n'));

  final port = int.parse(Platform.environment['PORT'] ?? '8080');
  final server = await shelf_io.serve(router.call, InternetAddress.loopbackIPv4, port);
  print('serving on ${server.address.address}:${server.port}');
}
