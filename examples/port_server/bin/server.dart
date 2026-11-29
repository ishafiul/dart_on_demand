// A server that opens its own TCP port, like Serverpod, Dart Frog or any
// plain dart:io app. On the runtime it needs `listen = "port"` in its
// settings: the runtime picks the port and passes it in PORT.
import 'dart:io';

Future<void> main() async {
  final port = int.parse(Platform.environment['PORT'] ?? '8080');
  final server = await HttpServer.bind(InternetAddress.loopbackIPv4, port);
  stdout.writeln('serving on port $port');
  await for (final req in server) {
    switch (req.uri.path) {
      case '/slow':
        // For trying graceful stops: answers after ?ms= milliseconds.
        final ms = int.tryParse(req.uri.queryParameters['ms'] ?? '') ?? 1000;
        await Future<void>.delayed(Duration(milliseconds: ms));
        req.response.write('done after ${ms}ms\n');
      default:
        // APP_URL: where clients reach this app (the node's RUNTIME_PUBLIC_URL).
        final url = Platform.environment['APP_URL'];
        req.response.write('hello from a plain dart:io server on port $port, reached at $url\n');
    }
    await req.response.close();
  }
}
