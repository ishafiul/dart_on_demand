import 'package:runtime_sdk/runtime_sdk.dart';

Future<void> main() => serveApp((req) => switch (req.uri.path) {
      '/' => Response.ok('hello\n'),
      '/time' => Response.json({'now': DateTime.now().toUtc().toIso8601String()}),
      _ => Response.notFound(),
    });
