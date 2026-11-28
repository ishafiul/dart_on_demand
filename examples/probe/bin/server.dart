// Tries things a sandboxed app should not be able to do, and reports each as
// "ok" or "blocked". For testing the runtime's isolation:
//
//   /?read=/path      read a file
//   /?list=/dir       list a directory
//   /?write=/path     create a file
//   /?exec=/bin/echo  run a program
//   /?net=host:port   open a TCP connection
//   /?sock=/path      connect to a Unix socket (e.g. another app)
//   /?env=NAME        read an environment variable
//   /?mb=N            allocate and hold N MB
//   /whoami           pid, cwd, HOME, TMPDIR, environment variable names
import 'dart:io';
import 'dart:typed_data';

import 'package:runtime_sdk/runtime_sdk.dart';

final _held = <Uint8List>[];

Future<String> _try(String what, Future<String> Function() f) async {
  try {
    return 'ok       $what: ${await f()}';
  } catch (e) {
    final msg = e.toString().split('\n').first;
    return 'blocked  $what: ${msg.length > 120 ? msg.substring(0, 120) : msg}';
  }
}

Future<void> main() => serveApp((req) async {
      final q = req.uri.queryParameters;
      if (req.uri.path == '/whoami') {
        final env = Platform.environment.keys.toList()..sort();
        return Response.ok('pid ${pid}\ncwd ${Directory.current.path}\n'
            'HOME ${Platform.environment['HOME']}\nTMPDIR ${Platform.environment['TMPDIR']}\n'
            'env ${env.join(' ')}\n');
      }
      final out = <String>[];
      if (q['read'] case final p?) {
        out.add(await _try('read $p', () async => '${(await File(p).readAsBytes()).length} bytes'));
      }
      if (q['list'] case final p?) {
        out.add(await _try('list $p', () async => '${(await Directory(p).list().toList()).length} entries'));
      }
      if (q['write'] case final p?) {
        out.add(await _try('write $p', () async {
          await File(p).writeAsString('probe was here\n');
          return 'written';
        }));
      }
      if (q['exec'] case final p?) {
        out.add(await _try('exec $p', () async => (await Process.run(p, ['hi'])).stdout.toString().trim()));
      }
      if (q['net'] case final hp?) {
        final [host, port] = hp.split(':');
        out.add(await _try('connect $hp', () async {
          final s = await Socket.connect(host, int.parse(port), timeout: const Duration(seconds: 3));
          s.destroy();
          return 'connected';
        }));
      }
      if (q['sock'] case final p?) {
        out.add(await _try('unix socket $p', () async {
          final s = await Socket.connect(InternetAddress(p, type: InternetAddressType.unix), 0);
          s.destroy();
          return 'connected';
        }));
      }
      if (q['env'] case final n?) {
        final v = Platform.environment[n];
        out.add(v == null ? 'blocked  env $n: not set' : 'ok       env $n: set (${v.length} chars)');
      }
      if (q['mb'] case final n?) {
        final mb = int.parse(n);
        for (var i = 0; i < mb; i++) {
          final b = Uint8List(1 << 20);
          for (var j = 0; j < b.length; j += 4096) {
            b[j] = 1; // touch every page so it counts as resident
          }
          _held.add(b);
        }
        out.add('ok       holding ${_held.length} MB');
      }
      return Response.ok('${out.join('\n')}\n');
    });
