import 'package:dod_platform/dod_platform.dart';
import 'package:test/test.dart';

void main() {
  test('each message is handled, and only a failed one is tried again', () async {
    final seen = <(Object?, int)>[];
    Queues.on('jobs', (m) {
      seen.add((m.body, m.attempt));
      if ((m.body as Map)['n'] == 2 && m.attempt < 3) throw StateError('not yet');
    });
    final ids = await Queue('jobs').sendAll([
      for (var n = 1; n <= 3; n++) {'n': n}
    ]);
    expect(ids.toSet(), hasLength(3));
    await Queues.idle('jobs');
    expect([for (final (b, a) in seen) ((b as Map)['n'], a)], [(1, 1), (2, 1), (3, 1), (2, 2), (2, 3)]);
  });

  test('a batch fails together, except what was marked', () async {
    final seen = <List<String>>[];
    Queues.onBatch('rows', (batch) {
      seen.add([for (final m in batch.messages) '${m.body}${m.attempt}']);
      if (seen.length == 1) {
        batch.messages.first.ack();
        throw StateError('boom');
      }
      if (seen.length == 2) batch.messages.last.retry(delay: const Duration(milliseconds: 20));
    });
    await Queue('rows').sendAll(['a', 'b', 'c']);
    await Queues.idle('rows');
    await Future<void>.delayed(const Duration(milliseconds: 60));
    expect(seen, [
      ['a1', 'b1', 'c1'],
      ['b2', 'c2'],
      ['c3'],
    ]);
  });

  test('gives up after the retries, and messages wait for a handler and a delay', () async {
    await Queue('early').send(null);
    await Queue('early').send('later', delay: const Duration(milliseconds: 30));
    var tries = 0;
    final bodies = <Object?>[];
    Queues.on('early', (m) {
      bodies.add(m.body);
      if (m.body == null) {
        tries++;
        throw StateError('never');
      }
    });
    await Queues.idle('early');
    expect(tries, 4);
    expect(bodies, isNot(contains('later')));
    await Future<void>.delayed(const Duration(milliseconds: 60));
    expect(bodies.last, 'later');
  });
}
