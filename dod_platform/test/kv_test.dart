import 'package:dod_platform/dod_platform.dart';
import 'package:test/test.dart';

void main() {
  group('in memory', () {
    late Kv kv;
    setUp(() => kv = Kv.inMemory('CACHE'));

    test('put, get and delete', () async {
      expect(await kv.get('a'), isNull);
      await kv.put('a', 'hello');
      expect(await kv.get('a'), 'hello');
      await kv.putJson('j', {'n': 1});
      expect(await kv.getJson('j'), {'n': 1});
      await kv.delete('a');
      await kv.delete('a');
      expect(await kv.get('a'), isNull);
    });

    test('expires', () async {
      await kv.put('t', 'x', ttl: const Duration(milliseconds: 1)); // raised to 1 s
      expect(await kv.get('t'), 'x');
      final keys = await kv.keys().toList();
      expect(keys.single.expiresAt, isNotNull);
    });

    test('lists by prefix, page by page', () async {
      for (final k in ['user:1', 'user:2', 'user:3', 'order:1']) {
        await kv.put(k, '');
      }
      final first = await kv.list(prefix: 'user:', limit: 2);
      expect(first.keys.map((k) => k.name), ['user:1', 'user:2']);
      final next = await kv.list(prefix: 'user:', cursor: first.cursor, limit: 2);
      expect(next.keys.map((k) => k.name), ['user:3']);
      expect(next.cursor, isNull);
      expect(await kv.keys().length, 4);
    });

    test('checks keys and values', () async {
      expect(() => kv.put('', 'x'), throwsArgumentError);
      expect(() => kv.get('.'), throwsArgumentError);
      expect(() => kv.delete('..'), throwsArgumentError);
      expect(() => kv.put('k' * 513, 'x'), throwsArgumentError);
      expect(() => kv.putBytes('k', List.filled(Kv.maxValueBytes + 1, 0)), throwsA(isA<KvException>()));
    });
  });
}
