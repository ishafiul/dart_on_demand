import 'package:dart_frog/dart_frog.dart';

/// Adds a header to every response.
Handler middleware(Handler handler) {
  return (context) async {
    final response = await handler(context);
    return response.copyWith(
      headers: {...response.headers, 'x-powered-by': 'dart_frog'},
    );
  };
}
