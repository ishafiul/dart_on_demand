// A shelf app with a Postgres database. The node pools the connections: DB
// is a local URL (a Unix socket in the app's own folder), and opening it
// takes about a millisecond even right after the app wakes up, because the
// node keeps the real, logged-in connection warm.
//
// GET /        counts a visit and returns the total
// GET /time    how long opening the database and one query took
import 'dart:convert';
import 'dart:io';

import 'package:postgres/postgres.dart';
import 'package:shelf/shelf.dart';
import 'package:shelf/shelf_io.dart' as shelf_io;

Future<void> main() async {
  final opened = Stopwatch()..start();
  // Connections to the node are cheap: keep a few in the app as well.
  final db = Pool.withUrl(Platform.environment['DB']!);
  await db.execute('create table if not exists visits (at timestamptz not null default now())');
  final openMs = opened.elapsedMicroseconds / 1000;

  Future<Response> handle(Request r) async {
    switch (r.url.path) {
      case '':
        await db.execute('insert into visits default values');
        final n = (await db.execute('select count(*) from visits')).first.first;
        return Response.ok('visits: $n\n');
      case 'time':
        final t = Stopwatch()..start();
        await db.execute('select 1');
        return Response.ok(jsonEncode({
          'open_and_create_table_ms': openMs,
          'query_ms': t.elapsedMicroseconds / 1000,
          'copy': Platform.environment['APP_COPY'],
        }), headers: {'content-type': 'application/json'});
      default:
        return Response.notFound('not found\n');
    }
  }

  final port = int.parse(Platform.environment['PORT'] ?? '8080');
  await shelf_io.serve(handle, InternetAddress.loopbackIPv4, port);
}
