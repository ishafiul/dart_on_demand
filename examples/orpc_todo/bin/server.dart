// A dart_orpc app on the runtime. One contract (lib/todo) gives RPC on
// POST /rpc, REST on /todos, OpenAPI on /openapi.json, Scalar docs on /docs
// and a typed Dart client.
//
// dart_orpc serves HTTP with rust_http, like the runtime SDK, and can listen
// on a Unix socket, so it serves the app's private socket (APP_SOCKET) itself.
// No runtime SDK needed. Run alone, it serves on PORT (default 8081).
import 'dart:io';

import 'package:dart_orpc/dart_orpc.dart';
import 'package:orpc_todo/orpc_todo.dart';

Future<void> main() async {
  final app = const AppModule().buildRpcApp(
    openApi: const OpenApiDocumentOptions(
      title: 'Todo API',
      description: 'A dart_orpc app on Dart on Demand.',
    ),
  );

  final socket = Platform.environment['APP_SOCKET'];
  final RpcHttpServer server;
  if (socket != null && socket.isNotEmpty) {
    // listenUnix needs the path free; a crashed run can leave it behind.
    final file = File(socket);
    if (file.existsSync()) file.deleteSync();
    server = await app.listenUnix(socket);
  } else {
    final port = int.tryParse(Platform.environment['PORT'] ?? '') ?? 8081;
    server = await app.listen(port, hostname: '127.0.0.1');
    stdout.writeln('listening on http://127.0.0.1:$port (docs at /docs)');
  }

  // The runtime stops an idle app with SIGTERM, after its requests finish.
  var stopping = false;
  Future<void> stop(ProcessSignal _) async {
    if (stopping) return;
    stopping = true;
    await server.close(gracePeriod: const Duration(seconds: 3));
    exit(0);
  }

  ProcessSignal.sigterm.watch().listen(stop);
  ProcessSignal.sigint.watch().listen(stop);
}
