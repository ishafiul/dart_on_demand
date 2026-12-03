// Benchmark fixture: a Relic 2 router on the server the runtime expects
// (bindApp). Same routes and bodies as the rust_http and shelf fixtures.
import 'dart:convert';

import 'package:relic/relic.dart';
import 'package:runtime_sdk/runtime_sdk.dart' show bindApp;

Future<void> main() async {
  final app = RelicApp()
    ..get('/plaintext', (req) => Response.ok(body: Body.fromString('Hello, World!')))
    ..get('/json', (req) => Response.ok(
          body: Body.fromString(jsonEncode({'message': 'Hello, World!'}), mimeType: MimeType.json),
        ));

  await app.run(() async => IOAdapter(await bindApp()));
}
