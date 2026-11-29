// Custom entrypoint: on the runtime, serve on the app's private Unix socket
// (APP_SOCKET) instead of a TCP port on every interface. Run alone, it
// serves on PORT as usual. No runtime SDK needed.
import 'dart:io';

import 'package:dart_frog/dart_frog.dart';

Future<HttpServer> run(Handler handler, InternetAddress ip, int port) {
  final socket = Platform.environment['APP_SOCKET'];
  if (socket == null || socket.isEmpty) return serve(handler, ip, port);
  final file = File(socket);
  if (file.existsSync()) file.deleteSync();
  final address = InternetAddress(socket, type: InternetAddressType.unix);
  return serve(handler, address, 0);
}
