import 'package:dart_frog/dart_frog.dart';
import 'package:dod_platform/dod_platform.dart';

/// The node's key-value store (`[[kv]] binding = "GREETINGS"` in app.toml).
final _greetings = Kv('GREETINGS');

/// Adds a header to every response, and gives routes the store:
/// `context.read<Kv>()`.
Handler middleware(Handler handler) {
  return handler.use(provider<Kv>((_) => _greetings)).use((inner) {
    return (context) async {
      final response = await inner(context);
      return response.copyWith(
        headers: {...response.headers, 'x-powered-by': 'dart_frog'},
      );
    };
  });
}
