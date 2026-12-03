// Benchmark fixture: a plain handler on the SDK's rust_http server, no
// framework. Same routes and bodies as the relic and shelf fixtures.
import 'package:runtime_sdk/runtime_sdk.dart';

Future<void> main() => serveApp((req) => switch (req.uri.path) {
      '/plaintext' => Response.ok('Hello, World!',
          headers: {'content-type': 'text/plain; charset=utf-8'}),
      '/json' => Response.json({'message': 'Hello, World!'}),
      _ => Response.notFound(),
    });
