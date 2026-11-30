import 'package:dart_frog/dart_frog.dart';
import 'package:dod_platform/dod_platform.dart';

/// GET: the greeting; PUT: change it. Kept in the node's key-value store, so
/// it survives the app stopping when idle.
Future<Response> onRequest(RequestContext context) async {
  final kv = context.read<Kv>();
  switch (context.request.method) {
    case HttpMethod.get:
      return Response(body: '${await kv.get('greeting') ?? 'hello'}\n');
    case HttpMethod.put:
      await kv.put('greeting', await context.request.body());
      return Response(statusCode: 204);
    // ignore: no_default_cases
    default:
      return Response(statusCode: 405);
  }
}
