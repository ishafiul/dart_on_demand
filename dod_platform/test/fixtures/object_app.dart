import 'package:dod_platform/dod_platform.dart';

var started = 0;

class Counter extends DurableObject {
  Counter(super.state) {
    started++;
  }

  @override
  Future<ObjectResponse> fetch(ObjectRequest request) async {
    switch (request.uri.path) {
      case '/cookies':
        return ObjectResponse('hi', cookies: ['a=1; Path=/', 'b=2; HttpOnly']);
      case '/other':
        final r = await DurableObjectNamespace('COUNTERS').getByName('other').fetch('/');
        return ObjectResponse.json(r.cookies);
      case '/visit':
        return DurableObjectNamespace('COUNTERS').getByName('alice').fetch(request.uri.queryParameters['path']!);
    }
    final n = (storage.get<int>('n') ?? 0) + 1;
    storage.put('n', n);
    return ObjectResponse.json({'n': n, 'started': started});
  }
}

/// An app as a node runs it: `node_test.dart` starts it and plays the node.
void main() => DurableObjects.register('COUNTERS', Counter.new);
