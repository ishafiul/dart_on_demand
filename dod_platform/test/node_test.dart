import 'dart:convert';
import 'dart:io';

import 'package:test/test.dart';

/// Runs `fixtures/object_app.dart` and plays its node: answers on its
/// platform socket, and sends its objects requests.
void main() {
  late Directory dir;
  late HttpServer node;
  late Process app;
  late HttpClient client;
  final saved = <String, String>{};
  final asked = <String>[];
  var failNextLoad = false;

  InternetAddress socket(String name) => InternetAddress('${dir.path}/$name', type: InternetAddressType.unix);

  setUp(() async {
    saved.clear();
    asked.clear();
    // Short: a Unix socket's path has at most about 100 bytes.
    dir = Directory('/tmp').createTempSync('dod');
    node = await HttpServer.bind(socket('p'), 0);
    node.listen((r) async {
      final body = await utf8.decoder.bind(r).join();
      final res = r.response;
      if (r.uri.path.startsWith('/do/')) {
        asked.add('${r.uri}');
        res.headers
          ..add('set-cookie', 'x=1')
          ..add('set-cookie', 'y=2, 3');
      } else if (r.method == 'POST') {
        for (final op in (jsonDecode(body) as Map)['ops'] as List) {
          saved[(op as List)[1] as String] = op[2] as String;
        }
        res.statusCode = 204;
      } else if (failNextLoad) {
        failNextLoad = false;
        await Future<void>.delayed(const Duration(milliseconds: 200));
        res
          ..statusCode = 503
          ..write('{"error": "the bucket is away"}');
      } else {
        res.write(jsonEncode({'entries': [for (final e in saved.entries) [e.key, e.value]]}));
      }
      await res.close();
    });
    app = await Process.start(Platform.resolvedExecutable, ['run', 'test/fixtures/object_app.dart'],
        environment: {'DOD_PLATFORM_SOCKET': '${dir.path}/p', 'DOD_OBJECT_SOCKET': '${dir.path}/o'});
    app.stderr.transform(utf8.decoder).listen(stderr.write);
    final until = DateTime.now().add(const Duration(seconds: 20));
    while (!File('${dir.path}/o').existsSync() &&
        FileSystemEntity.typeSync('${dir.path}/o') == FileSystemEntityType.notFound) {
      if (DateTime.now().isAfter(until)) fail('the app opened no object socket');
      await Future<void>.delayed(const Duration(milliseconds: 20));
    }
    client = HttpClient()..connectionFactory = (uri, proxyHost, proxyPort) => Socket.startConnect(socket('o'), 0);
  });

  tearDown(() async {
    client.close(force: true);
    app.kill();
    await app.exitCode;
    await node.close(force: true);
    dir.deleteSync(recursive: true);
  });

  Future<(HttpClientResponse, String)> ask(String path, {int epoch = 1}) async {
    final req = await client.getUrl(Uri.parse('http://localhost$path'));
    req.headers
      ..set('x-dod-object-binding', 'COUNTERS')
      ..set('x-dod-object-id', 'a' * 64)
      ..set('x-dod-object-epoch', '$epoch');
    final res = await req.close();
    return (res, await utf8.decoder.bind(res).join());
  }

  test('an object runs once, also after a failed load with requests waiting', () async {
    failNextLoad = true;
    final answers = await Future.wait([for (var i = 0; i < 6; i++) ask('/')]);
    final ok = [for (final (r, body) in answers) if (r.statusCode == 200) jsonDecode(body) as Map];
    expect(ok, hasLength(5), reason: 'only the one that asked for the load fails');
    expect(ok.map((r) => r['started']).toSet(), {1});
    expect(ok.map((r) => r['n']).toSet(), {1, 2, 3, 4, 5});
    expect(saved, {'n': '5'});
  });

  test('an object that moved here starts once for requests at the same time', () async {
    await ask('/');
    final answers = await Future.wait([for (var i = 0; i < 5; i++) ask('/', epoch: 3)]);
    expect([for (final (_, body) in answers) (jsonDecode(body) as Map)['started']].toSet(), {2});
    expect(saved, {'n': '6'});
  });

  test('each cookie is a header of its own', () async {
    final (res, _) = await ask('/cookies');
    expect(res.headers['set-cookie'], ['a=1; Path=/', 'b=2; HttpOnly']);
    final (_, got) = await ask('/other');
    expect(jsonDecode(got), ['x=1', 'y=2, 3']);
  });

  test('a path stays within its object', () async {
    for (final p in ['/../bob/secret', '/%2e%2e/bob/secret', 'a/./b/../c?next=/../d', '/a%2Fb?q=1%262', '/%252e%252e/x']) {
      await ask('/visit?path=${Uri.encodeQueryComponent(p)}');
    }
    expect(asked, [
      '/do/COUNTERS/name/alice/bob/secret',
      '/do/COUNTERS/name/alice/bob/secret',
      '/do/COUNTERS/name/alice/a/c?next=/../d',
      '/do/COUNTERS/name/alice/a%2Fb?q=1%262',
      '/do/COUNTERS/name/alice/%252e%252e/x',
    ]);
  });
}
