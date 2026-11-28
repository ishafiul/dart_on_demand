import 'dart:io';
import 'package:runtime_sdk/runtime_sdk.dart';

/// GET /?ms=500        burn CPU for ~500 ms
/// GET /?mb=50         allocate and hold 50 MB (to see memory change)
final _held = <List<int>>[];

Future<void> main() => serveApp((req) {
      final ms = int.tryParse(req.uri.queryParameters['ms'] ?? '') ?? 0;
      final mb = int.tryParse(req.uri.queryParameters['mb'] ?? '') ?? 0;
      final sw = Stopwatch()..start();
      var x = 0;
      while (sw.elapsedMilliseconds < ms) {
        x = (x * 31 + 7) & 0xffffff;
      }
      if (mb > 0) _held.add(List<int>.filled(mb * 1024 * 1024 ~/ 8, 1));
      return Response.ok(
          'busy pid $pid: spun ${sw.elapsedMilliseconds} ms, holding ${_held.length} blocks ($x)\n');
    });
