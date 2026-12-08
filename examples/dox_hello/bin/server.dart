// A Dox app on the runtime. Dox opens its server through a binder we give
// it, so on the runtime it serves on the app's private Unix socket
// (APP_SOCKET) with dart:io. Run alone, it serves on PORT (default 3000).
// No runtime SDK needed. The node serves / and the icon from public/ (see
// app.toml) without starting it.
import 'dart:io';

import 'package:dod_platform/dod_platform.dart';
import 'package:dox_core/dox_core.dart';

final notes = Kv('NOTES');

class WebRouter extends Router {
  @override
  void register() {
    // JSON from a map, and a path parameter.
    Route.get('/hello/{name}', (DoxRequest req) {
      return <String, String>{'hello': req.param['name'] ?? 'world'};
    });

    // Notes in the node's key-value store: they outlive the app stopping
    // when it's idle. Run alone, dod_platform keeps them in memory.
    Route.get('/notes/{name}', (DoxRequest req) async {
      final String name = req.param['name']!;
      final String? text = await notes.get(name);
      if (text == null) throw NotFoundHttpException(message: 'no note $name');
      return text;
    });
    Route.put('/notes/{name}', (DoxRequest req) async {
      final String name = req.param['name']!;
      final String? text = req.input('text');
      if (text == null) throw BadRequestException(message: 'send {"text": "..."}');
      await notes.put(name, text);
      return <String, String>{'saved': name};
    });
  }
}

/// The runtime's socket, else a TCP port for running alone.
Future<HttpServer> bind(int port, Object? address) async {
  final String? socket = Platform.environment['APP_SOCKET'];
  if (socket == null || socket.isEmpty) {
    return HttpServer.bind(InternetAddress.loopbackIPv4, port, shared: true);
  }
  final File file = File(socket);
  if (file.existsSync()) file.deleteSync();
  return HttpServer.bind(InternetAddress(socket, type: InternetAddressType.unix), 0);
}

Future<void> main() async {
  final Map<String, String> env = Platform.environment;
  Dox().initialize(AppConfig(
    // 32 characters, signs cookies and tokens: `dod env set APP_KEY`.
    appKey: env['APP_KEY'] ?? '',
    serverPort: int.tryParse(env['PORT'] ?? '') ?? 3000,
    // One isolate: a Unix socket path can't be bound by more than one.
    totalIsolate: 1,
    routers: <Router>[WebRouter()],
  ));
  await Dox().startServer(server: CustomServer(bind));
}
