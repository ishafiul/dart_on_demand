// A shelf app with cron jobs (see app.toml). The app sleeps between runs: the
// node starts it for each one, and keeps it up until the run is done.
import 'dart:convert';
import 'dart:io';

import 'package:dod_platform/dod_platform.dart';
import 'package:shelf/shelf.dart';
import 'package:shelf/shelf_io.dart' as shelf_io;
import 'package:shelf_router/shelf_router.dart';

final runs = Kv('RUNS');

/// Remembers a job's last run.
Future<void> record(String job, DateTime due, int attempt) => runs.put(
      job,
      jsonEncode({
        'due': due.toIso8601String(),
        'ran': DateTime.now().toUtc().toIso8601String(),
        'attempt': attempt,
      }),
    );

Future<void> main() async {
  CronJobs.on('heartbeat', (run) => record(run.name, run.scheduledTime, run.attempt));

  final router = Router()
    ..get('/', (Request r) async => Response.ok(
          jsonEncode({
            for (final job in ['heartbeat', 'daily']) job: jsonDecode(await runs.get(job) ?? 'null'),
          }),
          headers: {'content-type': 'application/json'},
        ))
    // The job with a path. Anyone can call this address, but only the node
    // can send x-dod-cron: it removes the header from requests that come in.
    ..post('/jobs/daily', (Request r) async {
      if (r.headers['x-dod-cron'] != 'daily') return Response.forbidden('only for cron\n');
      final run = jsonDecode(await r.readAsString()) as Map;
      final due = DateTime.fromMillisecondsSinceEpoch(run['scheduledTime'] as int, isUtc: true);
      await record('daily', due, run['attempt'] as int);
      return Response(204);
    });

  final port = int.parse(Platform.environment['PORT'] ?? '8080');
  final server = await shelf_io.serve(router.call, InternetAddress.loopbackIPv4, port);
  print('serving on ${server.address.address}:${server.port}');
}
