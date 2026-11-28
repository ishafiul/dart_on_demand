import 'package:runtime_sdk/runtime_sdk.dart';

Future<void> main() => serveApp((req) => Response.ok('hello world\n'));
